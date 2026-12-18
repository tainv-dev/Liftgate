//! Removing the Liftgate Studio plugin from Antigravity: its folder (and the
//! old MoonAGY one), plus Antigravity's records of them in
//! ~/.gemini/config (plugin entry, sidecar entry, sidecar project file).
//!
//! On Windows a running Antigravity holds the plugin folder, so removal
//! from inside Studio cannot finish at once. It is then left pending: a
//! marker file asks the gateway to finish once Antigravity has closed.

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Plugin folder names: current and pre-2.0.
const PLUGIN_NAMES: [&str; 2] = ["liftgate", "moonagy"];
const PENDING_MARKER: &str = ".liftgate-plugin.remove-pending";

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginRemoval {
    /// Plugin folders deleted.
    pub removed: Vec<String>,
    /// Plugin and sidecar entries dropped from Antigravity's config.json.
    pub config_entries: usize,
    /// Sidecar project files deleted.
    pub project_files: usize,
    /// Antigravity holds the folder; removal finishes once it closes.
    pub pending: bool,
}

fn gemini_config(home: &Path) -> PathBuf {
    home.join(".gemini").join("config")
}

fn marker(home: &Path) -> PathBuf {
    gemini_config(home).join(PENDING_MARKER)
}

pub fn removal_pending(home: &Path) -> bool {
    marker(home).is_file()
}

/// Cancels a pending removal (a reinstall, or the user changed their mind).
pub fn cancel_removal(home: &Path) -> bool {
    std::fs::remove_file(marker(home)).is_ok()
}

/// Removes the plugin now, or marks the removal pending when Antigravity
/// holds the folder.
pub fn request_removal(home: &Path) -> Result<PluginRemoval> {
    let out = remove_plugin(home)?;
    if out.pending {
        let m = marker(home);
        if let Some(dir) = m.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&m, b"remove the Liftgate Studio plugin once Antigravity has closed\n").with_context(|| format!("write {}", m.display()))?;
    } else {
        cancel_removal(home);
    }
    Ok(out)
}

/// Finishes a pending removal; Ok(None) when there is none or Antigravity
/// still holds the folder.
pub fn finish_pending_removal(home: &Path) -> Result<Option<PluginRemoval>> {
    if !removal_pending(home) {
        return Ok(None);
    }
    let out = remove_plugin(home)?;
    if out.pending {
        return Ok(None);
    }
    cancel_removal(home);
    Ok(Some(out))
}

/// Moves every plugin folder out first (all or nothing), so a folder held
/// by Antigravity leaves the plugin fully installed rather than half gone.
pub fn remove_plugin(home: &Path) -> Result<PluginRemoval> {
    let root = gemini_config(home);
    let mut out = PluginRemoval::default();
    let mut moved: Vec<(PathBuf, PathBuf, &str)> = vec![];
    for name in PLUGIN_NAMES {
        let dir = root.join("plugins").join(name);
        if !dir.exists() {
            continue;
        }
        let trash = root.join(format!(".liftgate-plugin.removing-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&trash);
        if std::fs::rename(&dir, &trash).is_err() {
            for (dir, trash, _) in moved.iter().rev() {
                let _ = std::fs::rename(trash, dir);
            }
            out.pending = true;
            return Ok(out);
        }
        moved.push((dir, trash, name));
    }
    for (_, trash, name) in &moved {
        let _ = std::fs::remove_dir_all(trash);
        out.removed.push(name.to_string());
    }
    let project_ids = clean_antigravity_config(&root.join("config.json"), &mut out)?;
    for id in project_ids {
        let p = root.join("projects").join(format!("{id}.json"));
        let ours = std::fs::read(&p)
            .ok()
            .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
            .and_then(|v| v.pointer("/sidecar/sidecarId").and_then(Value::as_str).map(is_our_sidecar))
            .unwrap_or(false);
        if ours && std::fs::remove_file(&p).is_ok() {
            out.project_files += 1;
        }
    }
    Ok(out)
}

fn is_our_sidecar(id: &str) -> bool {
    PLUGIN_NAMES.iter().any(|n| id.strip_prefix(n).is_some_and(|rest| rest.starts_with('/')))
}

/// Drops our plugin and sidecar entries; returns the sidecars' project IDs.
fn clean_antigravity_config(path: &Path, out: &mut PluginRemoval) -> Result<Vec<String>> {
    let Ok(raw) = std::fs::read(path) else { return Ok(vec![]) };
    let Ok(mut doc) = serde_json::from_slice::<Value>(&raw) else { return Ok(vec![]) };
    let mut ids = vec![];
    if let Some(plugins) = doc.get_mut("plugins").and_then(Value::as_object_mut) {
        for name in PLUGIN_NAMES {
            if plugins.shift_remove(name).is_some() {
                out.config_entries += 1;
            }
        }
    }
    if let Some(sidecars) = doc.get_mut("sidecars").and_then(Value::as_object_mut) {
        let ours: Vec<String> = sidecars.keys().filter(|k| is_our_sidecar(k)).cloned().collect();
        for k in ours {
            if let Some(v) = sidecars.shift_remove(&k) {
                out.config_entries += 1;
                if let Some(id) = v.get("projectId").and_then(Value::as_str).filter(|id| !id.is_empty() && !id.contains(['/', '\\', '.'])) {
                    ids.push(id.to_string());
                }
            }
        }
    }
    if out.config_entries > 0 {
        let mut data = serde_json::to_vec_pretty(&doc)?;
        data.push(b'\n');
        crate::fsutil::write_atomic_preserve(path, &data, ".config.json", 0o600).with_context(|| format!("write {}", path.display()))?;
    }
    Ok(ids)
}
