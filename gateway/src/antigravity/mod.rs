//! Antigravity integration: CLI settings.json custom models, Desktop App env
//! hook, IDE user settings, the stdio MCP server and the background service.

mod envhook;
mod ide;
pub mod mcp;
pub mod plugin;
pub mod service;
#[cfg(windows)]
mod winenv;

pub use envhook::{DesktopHookStatus, install_desktop_hook, remove_desktop_hook, resume_desktop_routing, suspend_desktop_routing};
pub use ide::IdeSyncStatus;

use crate::config::{self, Config};
use crate::fsutil;
use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Antigravity CLI customModelsConfig.customModels entry (modelName + label).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CustomModelEntry {
    pub model_name: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub settings_path: String,
    pub settings_exists: bool,
    pub backup_exists: bool,
    pub synced_keys: Vec<String>,
    pub pending_keys: Vec<String>,
    pub in_sync: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub settings_changed: bool,
    pub desktop_hook: DesktopHookStatus,
    pub ide: IdeSyncStatus,
    pub snippet: Vec<CustomModelEntry>,
    pub endpoint_base: String,
}

/// Machine facts the sync code depends on. Tests pass a sandboxed value
/// instead of mutating process-wide environment variables.
#[derive(Debug, Clone)]
pub struct HostEnv {
    pub home: PathBuf,
    pub config_dir: PathBuf,
    pub appdata: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    pub shell: String,
    pub zdotdir: Option<PathBuf>,
    pub windows: bool,
    pub macos: bool,
    /// Where the Windows User-scope environment lives (the real registry, or
    /// a JSON file in tests).
    pub user_env: UserEnv,
}

/// The per-user environment that programs started from Explorer inherit.
#[derive(Debug, Clone)]
pub enum UserEnv {
    /// HKCU\Environment, written so Explorer picks the change up at once.
    Real,
    /// A JSON object of name → value, for tests.
    #[cfg_attr(not(test), allow(dead_code))]
    File(PathBuf),
}

impl HostEnv {
    pub fn detect() -> Result<Self> {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        Ok(Self {
            home: fsutil::home_dir().ok_or_else(|| anyhow!("could not determine home directory"))?,
            config_dir: config::default_config_dir()?,
            appdata: var("APPDATA"),
            xdg_config_home: var("XDG_CONFIG_HOME"),
            shell: std::env::var("SHELL").unwrap_or_default(),
            zdotdir: var("ZDOTDIR"),
            windows: cfg!(windows),
            macos: cfg!(target_os = "macos"),
            user_env: UserEnv::Real,
        })
    }

    pub fn default_settings_path(&self) -> PathBuf {
        self.home.join(".gemini").join("antigravity-cli").join("settings.json")
    }
}

pub fn resolve_settings_path(cfg: &Config, env: &HostEnv) -> PathBuf {
    let p = cfg.antigravity.settings_path.trim();
    if p.is_empty() { env.default_settings_path() } else { PathBuf::from(p) }
}

pub fn endpoint_base(cfg: &Config) -> String {
    let host = if cfg.server.host.is_empty() { config::DEFAULT_LISTEN_HOST } else { cfg.server.host.as_str() };
    let port = if cfg.server.port == 0 { config::DEFAULT_LISTEN_PORT as i64 } else { cfg.server.port };
    format!("http://{host}:{port}")
}

/// The customModels entries for the user's real enabled models.
pub fn build_custom_models_list(cfg: &Config) -> Vec<CustomModelEntry> {
    let base = endpoint_base(cfg);
    let prefix = cfg.antigravity.model_prefix.trim();
    cfg.providers
        .iter()
        .filter(|p| p.enabled)
        .flat_map(|p| p.models.iter().filter(|m| m.enabled))
        .map(|m| {
            let label = if m.name.is_empty() { &m.id } else { &m.name };
            CustomModelEntry { model_name: format!("gemini-api://{base}/models/{}", m.id), label: format!("{prefix}{label}") }
        })
        .collect()
}

fn custom_model_names(doc: &Value) -> std::collections::HashSet<String> {
    doc.pointer("/customModelsConfig/customModels")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|m| m.get("modelName").and_then(|v| v.as_str()))
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

fn backup_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".liftgate.bak");
    PathBuf::from(s)
}

/// Writes a one-time backup of the original file (never overwrites one).
fn write_backup_once(path: &Path, raw: &[u8]) -> Result<()> {
    let bak = backup_path(path);
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&bak) {
        Ok(mut f) => {
            use std::io::Write;
            let res = f.write_all(raw).and_then(|_| f.sync_all());
            if let Err(e) = res {
                drop(f);
                let _ = std::fs::remove_file(&bak);
                return Err(anyhow!("write backup {}: {e}", bak.display()));
            }
            fsutil::set_mode(&bak, 0o600);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(anyhow!("write backup {}: {e}", bak.display())),
    }
}

pub(crate) fn marshal_indented(doc: &Value) -> Vec<u8> {
    let mut b = serde_json::to_vec_pretty(doc).unwrap_or_default();
    b.push(b'\n');
    b
}

pub(crate) fn write_bytes_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    fsutil::write_atomic(path, data, ".settings-")?;
    Ok(())
}

/// Writes `doc` unless the file already holds exactly those bytes.
pub(crate) fn write_json_if_changed(path: &Path, doc: &Value) -> Result<bool> {
    let b = marshal_indented(doc);
    if std::fs::read(path).is_ok_and(|existing| existing == b) {
        return Ok(false);
    }
    write_bytes_atomic(path, &b)?;
    Ok(true)
}

pub fn get_sync_status(cfg: &Config, env: &HostEnv) -> SyncStatus {
    let path = resolve_settings_path(cfg, env);
    let desired = build_custom_models_list(cfg);
    let desktop = envhook::status(env, &envhook::hook_base(cfg));
    let mut st = SyncStatus {
        settings_path: path.display().to_string(),
        backup_exists: backup_path(&path).exists(),
        ide: ide::status(cfg, env),
        snippet: desired.clone(),
        endpoint_base: endpoint_base(cfg),
        desktop_hook: desktop.clone(),
        ..Default::default()
    };
    let Ok(raw) = std::fs::read(&path) else {
        st.pending_keys = desired.iter().map(|e| e.label.clone()).collect();
        st.pending_keys.sort();
        return st;
    };
    st.settings_exists = true;
    let Ok(doc) = serde_json::from_slice::<Value>(&raw) else { return st };
    let existing = custom_model_names(&doc);
    for want in &desired {
        if existing.contains(&want.model_name) { &mut st.synced_keys } else { &mut st.pending_keys }.push(want.label.clone());
    }
    st.synced_keys.sort();
    st.pending_keys.sort();
    st.in_sync = !desired.is_empty() && st.pending_keys.is_empty() && (env.windows || desktop.installed);
    st
}

// ---------- cross-process lock ----------

static SYNC_MU: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
const SYNC_LOCK_NAME: &str = "settings-sync.lock";
const SYNC_LOCK_TIMEOUT: Duration = Duration::from_secs(10);

/// Exclusive advisory lock in liftgate's own config dir covering every
/// settings surface. The OS releases it when the process exits, so a stale
/// lock file is never a problem.
pub(crate) fn lock_sync_settings(config_dir: &Path) -> Result<std::fs::File> {
    std::fs::create_dir_all(config_dir).context("create lock dir")?;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(config_dir.join(SYNC_LOCK_NAME)).context("open settings sync lock")?;
    let deadline = Instant::now() + SYNC_LOCK_TIMEOUT;
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(f),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Err(std::fs::TryLockError::WouldBlock) => bail!("acquire settings sync lock: timed out waiting for another liftgate process to finish syncing settings"),
            Err(std::fs::TryLockError::Error(e)) => return Err(anyhow!("acquire settings sync lock: {e}")),
        }
    }
}

// ---------- change detection ----------

#[derive(Clone, PartialEq)]
enum Snapshot {
    Missing,
    Unknown,
    Data(Vec<u8>),
}

fn snapshot(path: &Path) -> Snapshot {
    match std::fs::read(path) {
        Ok(b) => Snapshot::Data(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Snapshot::Missing,
        Err(_) => Snapshot::Unknown,
    }
}

fn changed(before: &Snapshot, after: &Snapshot) -> bool {
    matches!(before, Snapshot::Unknown) || matches!(after, Snapshot::Unknown) || before != after
}

fn snapshot_paths(paths: &[PathBuf]) -> HashMap<PathBuf, Snapshot> {
    paths.iter().map(|p| (p.clone(), snapshot(p))).collect()
}

fn paths_changed(before: &HashMap<PathBuf, Snapshot>, after: &[PathBuf]) -> bool {
    after.iter().any(|p| changed(before.get(p).unwrap_or(&Snapshot::Missing), &snapshot(p))) || before.iter().any(|(p, s)| !after.contains(p) && changed(s, &snapshot(p)))
}

// ---------- apply / remove ----------

/// Enables all three surfaces: the Desktop App env hook, the CLI
/// settings.json customModels and (when installed) the IDE user settings.
/// `settings_changed` is true iff any of them changed bytes on disk.
pub fn apply_sync(cfg: &Config) -> Result<SyncStatus> {
    apply_sync_with(cfg, &HostEnv::detect()?)
}

pub fn apply_sync_with(cfg: &Config, env: &HostEnv) -> Result<SyncStatus> {
    let _g = SYNC_MU.lock();
    let _lock = lock_sync_settings(&env.config_dir)?;

    let hook_paths = envhook::apply_paths(env);
    let before = snapshot_paths(&hook_paths);
    let hook = install_desktop_hook(cfg, env).context("install desktop env hook")?;
    let desktop_changed = paths_changed(&before, &envhook::apply_paths(env));

    let cli_changed = apply_cli_settings(cfg, env)?;

    let ide_path = ide::resolve_path(cfg, env);
    let ide_before = ide_path.as_deref().map(snapshot);
    ide::apply(cfg, env).context("apply IDE settings")?;
    let ide_changed = match (&ide_path, &ide_before) {
        (Some(p), Some(b)) => changed(b, &snapshot(p)),
        _ => false,
    };

    let mut st = get_sync_status(cfg, env);
    st.settings_changed = desktop_changed || cli_changed || ide_changed;
    if !hook.warning.is_empty() {
        st.desktop_hook.warning = hook.warning;
    }
    Ok(st)
}

fn strip_owned(cmc: &Map<String, Value>, base_prefix: &str) -> Vec<Value> {
    cmc.get("customModels")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter(|item| !item.get("modelName").and_then(|v| v.as_str()).is_some_and(|mn| mn.starts_with(base_prefix)))
        .cloned()
        .collect()
}

/// Antigravity (or the user) may rewrite settings.json between our read and
/// rename without our lock. Each attempt re-reads, keeps foreign entries,
/// re-applies ours, writes atomically when bytes changed and verifies.
fn apply_cli_settings(cfg: &Config, env: &HostEnv) -> Result<bool> {
    const MAX_ATTEMPTS: usize = 5;
    let path = resolve_settings_path(cfg, env);
    let base_prefix = format!("gemini-api://{}/models/", endpoint_base(cfg));
    let desired = build_custom_models_list(cfg);
    let mut did_change = false;
    for attempt in 0..MAX_ATTEMPTS {
        let last = attempt + 1 == MAX_ATTEMPTS;
        let orig = match std::fs::read(&path) {
            Ok(raw) => Some(raw),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let mut doc = match &orig {
            Some(raw) => {
                let v: Value = serde_json::from_slice(raw).map_err(|e| anyhow!("parse existing {}: {e}", path.display()))?;
                if attempt == 0 {
                    write_backup_once(&path, raw)?;
                }
                v
            }
            None => json!({}),
        };
        let Some(obj) = doc.as_object_mut() else { bail!("parse existing {}: top level is not an object", path.display()) };
        let mut cmc = obj.get("customModelsConfig").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        let mut kept = strip_owned(&cmc, &base_prefix);
        kept.extend(desired.iter().map(|e| json!({"modelName": e.model_name, "label": e.label})));
        cmc.insert("customModels".into(), Value::Array(kept));
        obj.insert("customModelsConfig".into(), Value::Object(cmc));

        let b = marshal_indented(&doc);
        if orig.as_deref() == Some(b.as_slice()) {
            return Ok(did_change);
        }
        write_bytes_atomic(&path, &b)?;
        did_change = true;
        if desired.is_empty() {
            return Ok(did_change);
        }
        let check = match std::fs::read(&path) {
            Ok(raw) => serde_json::from_slice::<Value>(&raw).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !last => continue,
            Err(e) => return Err(e.into()),
        };
        let Some(check) = check else {
            if last {
                bail!("parse written {}: file corrupted by concurrent writer", path.display());
            }
            continue;
        };
        let names = custom_model_names(&check);
        if desired.iter().all(|e| names.contains(&e.model_name)) {
            return Ok(did_change);
        }
    }
    bail!("settings.json kept being rewritten by another process; gateway models not applied")
}

/// Removes the env hook, our CLI customModels entries and our IDE keys.
pub fn remove_sync(cfg: &Config) -> Result<SyncStatus> {
    remove_sync_with(cfg, &HostEnv::detect()?)
}

/// Restores only Antigravity IDE's own routing (its settings.json), leaving
/// the Desktop App integration and the gateway alone.
pub fn remove_ide_sync(cfg: &Config) -> Result<IdeSyncStatus> {
    remove_ide_sync_with(cfg, &HostEnv::detect()?)
}

pub fn remove_ide_sync_with(cfg: &Config, env: &HostEnv) -> Result<IdeSyncStatus> {
    let _g = SYNC_MU.lock();
    let _lock = lock_sync_settings(&env.config_dir)?;
    ide::remove(cfg, env)?;
    Ok(ide::status(cfg, env))
}

pub fn remove_sync_with(cfg: &Config, env: &HostEnv) -> Result<SyncStatus> {
    let _g = SYNC_MU.lock();
    let _lock = lock_sync_settings(&env.config_dir)?;

    let hook_paths = envhook::remove_candidate_paths(env);
    let before = snapshot_paths(&hook_paths);
    let _ = remove_desktop_hook(env);
    let desktop_changed = paths_changed(&before, &hook_paths);

    let ide_path = ide::resolve_path(cfg, env);
    let ide_before = ide_path.as_deref().map(snapshot);
    let _ = ide::remove(cfg, env);
    let ide_changed = match (&ide_path, &ide_before) {
        (Some(p), Some(b)) => changed(b, &snapshot(p)),
        _ => false,
    };

    let path = resolve_settings_path(cfg, env);
    let mut cli_changed = false;
    match std::fs::read(&path) {
        Ok(raw) => {
            let mut doc: Value = serde_json::from_slice(&raw)?;
            if let Some(obj) = doc.as_object_mut()
                && let Some(mut cmc) = obj.get("customModelsConfig").and_then(|v| v.as_object()).cloned()
            {
                let kept = strip_owned(&cmc, &format!("gemini-api://{}/models/", endpoint_base(cfg)));
                if kept.is_empty() {
                    cmc.remove("customModels");
                } else {
                    cmc.insert("customModels".into(), Value::Array(kept));
                }
                if cmc.is_empty() {
                    obj.remove("customModelsConfig");
                } else {
                    obj.insert("customModelsConfig".into(), Value::Object(cmc));
                }
                cli_changed = write_json_if_changed(&path, &doc)?;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let mut st = get_sync_status(cfg, env);
    st.settings_changed = desktop_changed || cli_changed || ide_changed;
    Ok(st)
}

#[cfg(test)]
mod tests;
