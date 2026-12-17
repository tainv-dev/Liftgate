//! Antigravity IDE (VS Code based) user settings. Its extension host reads:
//!   - "jetski.cloudCodeUrl": passed as --cloud_code_endpoint, so the IDE
//!     model catalog flows through the gateway;
//!   - "codeiumDev.languageServerEnv": merged into the language server env
//!     (GEMINI_API_KEY + GOOGLE_GEMINI_BASE_URL for gemini-api:// models);
//!   - "codeiumDev.disableOneLS" = true: One-LS mode spawns the server from
//!     the main process and ignores languageServerEnv.
//!
//! Every unrelated key is preserved; OAuth tokens live elsewhere.

use super::{HostEnv, endpoint_base, write_backup_once, write_json_if_changed};
use crate::config::Config;
use anyhow::{Result, anyhow};
use serde::Serialize;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

const CLOUD_CODE_URL_KEY: &str = "jetski.cloudCodeUrl";
const LS_ENV_KEY: &str = "codeiumDev.languageServerEnv";
const DISABLE_ONE_LS_KEY: &str = "codeiumDev.disableOneLS";
const LOCAL_API_KEY: &str = "liftgate-local";
/// Placeholder written by builds from before the rename to Liftgate.
const LEGACY_LOCAL_API_KEY: &str = "moonagy-local";

fn is_local_key(key: &str) -> bool {
    key == LOCAL_API_KEY || key == LEGACY_LOCAL_API_KEY
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeSyncStatus {
    pub installed: bool,
    pub settings_path: String,
    pub settings_exists: bool,
    pub backup_exists: bool,
    pub in_sync: bool,
    pub cloud_code_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// Standard IDE user settings.json, or None when the IDE is not installed.
fn default_path(env: &HostEnv) -> Option<PathBuf> {
    let dir = if env.windows {
        env.appdata.clone().unwrap_or_else(|| env.home.join("AppData").join("Roaming")).join("Antigravity IDE")
    } else if env.macos {
        env.home.join("Library").join("Application Support").join("Antigravity IDE")
    } else {
        env.xdg_config_home.clone().unwrap_or_else(|| env.home.join(".config")).join("Antigravity IDE")
    };
    dir.is_dir().then(|| dir.join("User").join("settings.json"))
}

pub(crate) fn resolve_path(cfg: &Config, env: &HostEnv) -> Option<PathBuf> {
    let p = cfg.antigravity.ide_settings_path.trim();
    if p.is_empty() { default_path(env) } else { Some(PathBuf::from(p)) }
}

fn is_local_url(u: &str) -> bool {
    u.starts_with("http://127.0.0.1:") || u.starts_with("http://localhost:")
}

/// Accepts plain JSON and JSONC (comments, trailing commas).
fn parse(raw: &[u8]) -> Result<Map<String, Value>> {
    let text = String::from_utf8_lossy(raw);
    let v = crate::jsonutil::parse_jsonc(&text).map_err(|e| anyhow!("parse IDE settings.json: {e}"))?;
    match v {
        Value::Object(m) => Ok(m),
        Value::Null => Ok(Map::new()),
        _ => Err(anyhow!("parse IDE settings.json: top level is not an object")),
    }
}

fn doc_in_sync(doc: &Map<String, Value>, base: &str) -> bool {
    let s = |v: Option<&Value>| v.and_then(|x| x.as_str()).unwrap_or("").to_string();
    if s(doc.get(CLOUD_CODE_URL_KEY)).trim_end_matches('/') != base {
        return false;
    }
    if doc.get(DISABLE_ONE_LS_KEY).and_then(|v| v.as_bool()) != Some(true) {
        return false;
    }
    let Some(env) = doc.get(LS_ENV_KEY).and_then(|v| v.as_object()) else { return false };
    s(env.get("GEMINI_API_KEY")) == LOCAL_API_KEY && s(env.get("GOOGLE_GEMINI_BASE_URL")) == base
}

pub(crate) fn status(cfg: &Config, env: &HostEnv) -> IdeSyncStatus {
    let base = endpoint_base(cfg);
    let path = resolve_path(cfg, env);
    let mut st = IdeSyncStatus { installed: path.is_some(), settings_path: path.as_ref().map(|p| p.display().to_string()).unwrap_or_default(), cloud_code_url: base.clone(), ..Default::default() };
    let Some(path) = path else { return st };
    st.backup_exists = super::backup_path(&path).exists();
    let Ok(raw) = std::fs::read(&path) else { return st };
    st.settings_exists = true;
    match parse(&raw) {
        Ok(doc) => st.in_sync = doc_in_sync(&doc, &base),
        Err(_) => st.note = "settings.json is not valid JSON/JSONC; liftgate will not modify it automatically".into(),
    }
    st
}

/// Raw bytes plus the parsed JSON object.
type SettingsDoc = (Vec<u8>, Map<String, Value>);

fn read_doc(path: &Path) -> Result<Option<SettingsDoc>> {
    match std::fs::read(path) {
        Ok(raw) => {
            let doc = parse(&raw).map_err(|e| anyhow!("{}: {e} (left untouched; fix JSON or set antigravity.ideSettingsPath)", path.display()))?;
            Ok(Some((raw, doc)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Merges the gateway keys. Ok(false) when the IDE is not installed.
pub(crate) fn apply(cfg: &Config, env: &HostEnv) -> Result<bool> {
    let Some(path) = resolve_path(cfg, env) else { return Ok(false) };
    let base = endpoint_base(cfg);
    let mut doc = match read_doc(&path)? {
        Some((raw, doc)) => {
            write_backup_once(&path, &raw)?;
            doc
        }
        None => Map::new(),
    };
    doc.insert(CLOUD_CODE_URL_KEY.into(), Value::String(base.clone()));
    doc.insert(DISABLE_ONE_LS_KEY.into(), Value::Bool(true));
    let mut ls_env = doc.get(LS_ENV_KEY).and_then(|v| v.as_object()).cloned().unwrap_or_default();
    // Never clobber a real Gemini key or a non-local base URL.
    let cur = |m: &Map<String, Value>, k: &str| m.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let key = cur(&ls_env, "GEMINI_API_KEY");
    if key.is_empty() || is_local_key(&key) {
        ls_env.insert("GEMINI_API_KEY".into(), LOCAL_API_KEY.into());
    }
    let url = cur(&ls_env, "GOOGLE_GEMINI_BASE_URL");
    if url.is_empty() || is_local_url(&url) {
        ls_env.insert("GOOGLE_GEMINI_BASE_URL".into(), Value::String(base));
    }
    doc.insert(LS_ENV_KEY.into(), Value::Object(ls_env));
    write_json_if_changed(&path, &Value::Object(doc))?;
    Ok(true)
}

/// Removes only what liftgate owns; foreign URLs and real keys stay.
pub(crate) fn remove(cfg: &Config, env: &HostEnv) -> Result<()> {
    let Some(path) = resolve_path(cfg, env) else { return Ok(()) };
    // Never touch a file we cannot safely round-trip.
    let Ok(Some((_, mut doc))) = read_doc(&path) else { return Ok(()) };
    if doc.get(CLOUD_CODE_URL_KEY).and_then(|v| v.as_str()).is_some_and(is_local_url) {
        doc.remove(CLOUD_CODE_URL_KEY);
        if doc.get(DISABLE_ONE_LS_KEY).and_then(|v| v.as_bool()) == Some(true) {
            doc.remove(DISABLE_ONE_LS_KEY);
        }
    }
    if let Some(mut e) = doc.get(LS_ENV_KEY).and_then(|v| v.as_object()).cloned() {
        if e.get("GEMINI_API_KEY").and_then(|v| v.as_str()).is_some_and(is_local_key) {
            e.remove("GEMINI_API_KEY");
        }
        if e.get("GOOGLE_GEMINI_BASE_URL").and_then(|v| v.as_str()).is_some_and(is_local_url) {
            e.remove("GOOGLE_GEMINI_BASE_URL");
        }
        if e.is_empty() {
            doc.remove(LS_ENV_KEY);
        } else {
            doc.insert(LS_ENV_KEY.into(), Value::Object(e));
        }
    }
    write_json_if_changed(&path, &Value::Object(doc))?;
    Ok(())
}
