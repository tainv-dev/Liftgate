//! `moonagy install-plugin`: installs the MoonAGY Studio plugin into
//! Antigravity. Release binaries carry the plugin via `include_dir!`, read
//! straight from `plugin/` at build time, so the embedded copy can never be
//! stale (the old Go build embedded a separately synced `dist/` copy).

use anyhow::{Context, Result, bail};
use include_dir::{Dir, include_dir};
use serde_json::Value;
use std::path::{Path, PathBuf};

static PLUGIN: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/plugin");

pub(crate) fn plugin_install_dir(home: &Path) -> PathBuf {
    home.join(".gemini").join("config").join("plugins").join("moonagy")
}

pub(crate) fn cmd_install_plugin(source: Option<PathBuf>) -> Result<()> {
    let home = crate::fsutil::home_dir().context("could not determine home directory")?;
    let dst = plugin_install_dir(&home);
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
            remove_dir_if_exists(&dst)?;
            copy_dir(&src, &dst)?;
        }
        None => {
            remove_dir_if_exists(&dst)?;
            extract_embedded(&dst)?;
        }
    }
    // Plugin <= 1.0.0 shipped a SessionStart hooks.json whose injectSteps
    // payload crashes the Antigravity IDE language server (2.5.x).
    let stale = dst.join("hooks.json");
    if stale.is_file() && std::fs::remove_file(&stale).is_ok() {
        println!("✓ Removed legacy SessionStart hook (crashes Antigravity IDE LS 2.5.x); status now lives in the Studio UI + MCP tools");
    }
    patch_mcp_command(&dst, &home);
    println!("✓ Installed Antigravity plugin (Sidecar UI, MCP, Rules, Skill) to:\n  {}", dst.display());
    Ok(())
}

fn remove_dir_if_exists(p: &Path) -> Result<()> {
    match std::fs::remove_dir_all(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).with_context(|| format!("remove {}", p.display())),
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
    let exe = if cfg!(windows) { "moonagy.exe" } else { "moonagy" };
    let mut candidates = vec![];
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(local).join("moonagy").join("bin").join(exe));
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
    let Some(srv) = doc.get_mut("mcpServers").and_then(|s| s.get_mut("moonagy-telemetry")).and_then(Value::as_object_mut) else { return };
    srv.insert("command".into(), Value::String(bin.to_string_lossy().into_owned()));
    if let Ok(mut out) = serde_json::to_vec_pretty(&doc) {
        out.push(b'\n');
        let _ = std::fs::write(&path, out);
    }
}
