//! `liftgate install-plugin`: installs the Liftgate Studio plugin into
//! Antigravity. Release binaries carry the plugin via `include_dir!`, read
//! straight from `plugin/` at build time, so the embedded copy can never be
//! stale (the old Go build embedded a separately synced `dist/` copy).

use anyhow::{Context, Result, bail};
use include_dir::{Dir, include_dir};
use serde_json::Value;
use std::path::{Path, PathBuf};

static PLUGIN: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/plugin");

pub(crate) fn plugin_install_dir(home: &Path) -> PathBuf {
    home.join(".gemini").join("config").join("plugins").join("liftgate")
}

pub(crate) fn cmd_install_plugin(source: Option<PathBuf>) -> Result<()> {
    let home = crate::fsutil::home_dir().context("could not determine home directory")?;
    let dst = plugin_install_dir(&home);
    if crate::antigravity::plugin::cancel_removal(&home) {
        println!("✓ Cancelled the pending plugin removal");
    }
    let src = match source {
        Some(s) => {
            if !s.join("plugin.json").is_file() {
                bail!("plugin.json not found in {}", s.display());
            }
            Some(s)
        }
        // A repository checkout's ./plugin wins over the embedded copy.
        None => Some(PathBuf::from("plugin")).filter(|p| p.join("plugin.json").is_file()),
    };
    match src {
        Some(src) => {
            let (abs_src, abs_dst) = (std::path::absolute(&src)?, std::path::absolute(&dst)?);
            if abs_src == abs_dst {
                println!("✓ Antigravity plugin already in place at:\n  {}", abs_dst.display());
                return Ok(());
            }
            replace_dir(&dst, |stage| copy_dir(&src, stage))?;
        }
        None => replace_dir(&dst, extract_embedded)?,
    }
    // Plugin <= 1.0.0 shipped a SessionStart hooks.json whose injectSteps
    // payload crashes the Antigravity IDE language server (2.5.x).
    let stale = dst.join("hooks.json");
    if stale.is_file() && std::fs::remove_file(&stale).is_ok() {
        println!("✓ Removed legacy SessionStart hook (crashes Antigravity IDE LS 2.5.x); status now lives in the Studio UI + MCP tools");
    }
    // The plugin was called "moonagy" before the rename to Liftgate; two
    // copies would show two Studio panels and two MCP servers.
    let legacy = dst.with_file_name("moonagy");
    if legacy.is_dir() {
        match remove_dir_if_exists(&legacy) {
            Ok(()) => println!("✓ Removed the old MoonAGY plugin: {}", legacy.display()),
            Err(e) => eprintln!("! {e:#}"),
        }
    }
    patch_mcp_command(&dst, &home);
    println!("✓ Installed Antigravity plugin (Sidecar UI, MCP, Rules, Skill) to:\n  {}", dst.display());
    Ok(())
}

pub(crate) fn cmd_uninstall_plugin() -> Result<()> {
    let home = crate::fsutil::home_dir().context("could not determine home directory")?;
    report_removal(&crate::antigravity::plugin::request_removal(&home)?);
    Ok(())
}

pub(crate) fn report_removal(r: &crate::antigravity::plugin::PluginRemoval) {
    if r.pending {
        println!("! Antigravity is using the plugin folder. Close Antigravity: the running gateway then finishes the removal (or run `liftgate uninstall-plugin` again).");
    } else if r.removed.is_empty() && r.config_entries == 0 {
        println!("✓ The Liftgate Studio plugin is not installed");
    } else {
        println!(
            "✓ Removed the Liftgate Studio plugin ({} folder(s), {} Antigravity entr{}); restart Antigravity",
            r.removed.len(),
            r.config_entries + r.project_files,
            if r.config_entries + r.project_files == 1 { "y" } else { "ies" }
        );
    }
}

/// Builds the new plugin in a staging folder, then swaps it in with two
/// renames. Antigravity keeps files of a running plugin open; a rename then
/// fails as a whole, so the installed plugin is never left half-deleted.
/// Staging lives outside the plugins folder so Antigravity never loads it.
pub(crate) fn replace_dir(dst: &Path, fill: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let parent = dst.parent().and_then(Path::parent).context("plugin directory has no parent")?;
    let stage = parent.join(".liftgate-plugin.installing");
    let previous = parent.join(format!(".liftgate-plugin.previous-{}", std::process::id()));
    remove_dir_if_exists(&stage)?;
    if let Err(e) = fill(&stage) {
        let _ = remove_dir_if_exists(&stage);
        return Err(e);
    }
    if dst.exists()
        && let Err(e) = std::fs::rename(dst, &previous)
    {
        // A running Antigravity holds the folder (its Studio sidecar runs from
        // it), but the files themselves can still be overwritten.
        let res = update_in_place(&stage, dst).with_context(|| format!("replace {} ({e}; close Antigravity if it is running, then retry)", dst.display()));
        let _ = remove_dir_if_exists(&stage);
        res?;
        println!("✓ Antigravity is running, so the plugin files were updated in place; restart Antigravity to load them");
        return Ok(());
    }
    if let Some(dir) = dst.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::rename(&stage, dst).with_context(|| format!("move the new plugin into {}", dst.display()))?;
    // Best effort, including leftovers of earlier runs.
    if let Ok(entries) = std::fs::read_dir(parent) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with(".liftgate-plugin.previous-") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    Ok(())
}

/// Copies every file of `src` over `dst`, then removes what `src` no longer
/// has (best effort: a file still open is left for the next install).
pub(crate) fn update_in_place(src: &Path, dst: &Path) -> Result<()> {
    copy_dir(src, dst)?;
    prune_extra(src, dst);
    Ok(())
}

fn prune_extra(src: &Path, dst: &Path) {
    let Ok(entries) = std::fs::read_dir(dst) else { return };
    for e in entries.flatten() {
        let (theirs, ours) = (src.join(e.file_name()), e.path());
        match e.file_type() {
            Ok(t) if t.is_dir() && theirs.is_dir() => prune_extra(&theirs, &ours),
            Ok(t) if t.is_dir() => {
                let _ = std::fs::remove_dir_all(&ours);
            }
            Ok(_) if !theirs.exists() => {
                let _ = std::fs::remove_file(&ours);
            }
            _ => {}
        }
    }
}

fn remove_dir_if_exists(p: &Path) -> Result<()> {
    match std::fs::remove_dir_all(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).with_context(|| format!("remove {} (close Antigravity if it is running, then retry)", p.display())),
        _ => Ok(()),
    }
}

fn copy_dir(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if ty.is_symlink() {
            continue; // never follow links out of the plugin tree
        } else if ty.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target).with_context(|| format!("copy {}", entry.path().display()))?;
        }
    }
    Ok(())
}

pub(crate) fn extract_embedded(dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    PLUGIN.extract(dst).with_context(|| format!("extract embedded plugin to {}", dst.display()))
}

/// The installed binary Antigravity should launch for the MCP server.
fn resolve_installed_binary(home: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "liftgate.exe" } else { "liftgate" };
    let mut candidates = vec![];
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(local).join("liftgate").join("bin").join(exe));
    }
    candidates.push(home.join(".local").join("bin").join(exe));
    candidates.push(home.join(".cargo").join("bin").join(exe));
    if let Ok(cur) = std::env::current_exe() {
        candidates.push(cur);
    }
    candidates.into_iter().find(|c| c.is_file())
}

/// Points mcp_config.json at an absolute binary path: Antigravity does not
/// always inherit the user's PATH.
fn patch_mcp_command(dst: &Path, home: &Path) {
    let Some(bin) = resolve_installed_binary(home) else { return };
    let path = dst.join("mcp_config.json");
    let Ok(raw) = std::fs::read(&path) else { return };
    let Ok(mut doc) = serde_json::from_slice::<Value>(&raw) else { return };
    let Some(srv) = doc.get_mut("mcpServers").and_then(|s| s.get_mut("liftgate-telemetry")).and_then(Value::as_object_mut) else { return };
    srv.insert("command".into(), Value::String(bin.to_string_lossy().into_owned()));
    if let Ok(mut out) = serde_json::to_vec_pretty(&doc) {
        out.push(b'\n');
        let _ = std::fs::write(&path, out);
    }
}
