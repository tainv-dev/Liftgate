//! Configuration types, validation and the 0600 on-disk vault.

pub mod secret;
pub mod types;
pub mod validate;

pub use secret::{SecretString, is_masked_placeholder, redact_text};
pub use types::*;
pub use validate::*;

use crate::fsutil;
use anyhow::{Context, Result, anyhow, bail};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Provider as written to the 0600 vault: raw API key and header values.
#[derive(Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct PersistedProvider {
    id: String,
    name: String,
    enabled: bool,
    api: String,
    base_url: String,
    #[serde(rename = "auth")]
    auth_type: String,
    #[serde(rename = "apiKey")]
    api_key_raw: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    account_id: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    custom_headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    source: String,
    models: Vec<ModelConfig>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct PersistedConfig {
    schema_version: i64,
    server: ServerConfig,
    providers: Vec<PersistedProvider>,
    routing: RoutingConfig,
    guardrails: GuardrailConfig,
    antigravity: AntigravityConfig,
    #[serde(skip_serializing_if = "Option::is_none")]
    updated_at: Option<chrono::DateTime<chrono::Utc>>,
}

fn to_persisted(cfg: &Config) -> PersistedConfig {
    PersistedConfig {
        schema_version: cfg.schema_version,
        server: cfg.server.clone(),
        providers: cfg
            .providers
            .iter()
            .map(|p| PersistedProvider {
                id: p.id.clone(),
                name: p.name.clone(),
                enabled: p.enabled,
                api: p.api.clone(),
                base_url: p.base_url.clone(),
                auth_type: p.auth_type.clone(),
                api_key_raw: p.api_key.expose().to_string(),
                account_id: p.account_id.clone(),
                custom_headers: p.custom_headers.clone(),
                source: p.source.clone(),
                models: p.models.clone(),
            })
            .collect(),
        routing: cfg.routing.clone(),
        guardrails: cfg.guardrails.clone(),
        antigravity: cfg.antigravity.clone(),
        updated_at: cfg.updated_at,
    }
}

fn from_persisted(pc: PersistedConfig) -> Config {
    Config {
        schema_version: pc.schema_version,
        server: pc.server,
        providers: pc
            .providers
            .into_iter()
            .map(|p| ProviderConfig {
                id: p.id,
                name: p.name,
                enabled: p.enabled,
                api: p.api,
                base_url: p.base_url,
                auth_type: p.auth_type,
                api_key: SecretString::new(p.api_key_raw),
                account_id: p.account_id,
                custom_headers: p.custom_headers,
                source: p.source,
                models: p.models,
            })
            .collect(),
        routing: pc.routing,
        guardrails: pc.guardrails,
        antigravity: pc.antigravity,
        updated_at: pc.updated_at,
    }
}

/// Fills zero values with defaults (mirrors loading an older or partial file).
pub fn apply_defaults(cfg: &mut Config) {
    let def = Config::default();
    if cfg.schema_version == 0 {
        cfg.schema_version = CURRENT_SCHEMA_VER;
    }
    if cfg.server.host.is_empty() {
        cfg.server.host = def.server.host.clone();
    }
    if cfg.server.port == 0 {
        cfg.server.port = def.server.port;
    }
    if cfg.server.read_timeout_sec == 0 {
        cfg.server.read_timeout_sec = def.server.read_timeout_sec;
    }
    if cfg.server.write_timeout_sec == 0 {
        cfg.server.write_timeout_sec = def.server.write_timeout_sec;
    }
    if cfg.server.upstream_timeout == 0 {
        cfg.server.upstream_timeout = def.server.upstream_timeout;
    }
    if cfg.guardrails.max_requests_per_minute <= 0 {
        cfg.guardrails.max_requests_per_minute = def.guardrails.max_requests_per_minute;
    }
    if cfg.guardrails.max_concurrent == 0 {
        cfg.guardrails.max_concurrent = def.guardrails.max_concurrent;
    }
    if cfg.guardrails.breaker_failure_limit == 0 {
        cfg.guardrails.breaker_failure_limit = def.guardrails.breaker_failure_limit;
    }
    if cfg.guardrails.breaker_cooldown_sec == 0 {
        cfg.guardrails.breaker_cooldown_sec = def.guardrails.breaker_cooldown_sec;
    }
    sanitize_legacy_sources(cfg);
}

/// Migrates the legacy "omp" provider source/tag without dropping anything.
fn sanitize_legacy_sources(cfg: &mut Config) {
    const LEGACY: &str = "omp";
    for p in &mut cfg.providers {
        if p.source.trim().eq_ignore_ascii_case(LEGACY) {
            p.source = "manual".into();
        }
        for m in &mut p.models {
            m.tags.retain(|t| !t.trim().eq_ignore_ascii_case(LEGACY));
        }
    }
}

/// Config directory name before the project was renamed to Liftgate.
pub const LEGACY_DIR_NAME: &str = "moonagy";

/// Explicit override: LIFTGATE_CONFIG_DIR, or the pre-rename MOONAGY_CONFIG_DIR.
fn config_dir_override() -> Option<PathBuf> {
    ["LIFTGATE_CONFIG_DIR", "MOONAGY_CONFIG_DIR"].iter().filter_map(|k| std::env::var(k).ok()).map(|v| v.trim().to_string()).find(|v| !v.is_empty()).map(PathBuf::from)
}

fn config_base_dir() -> Result<PathBuf> {
    fsutil::user_config_dir().or_else(|| fsutil::home_dir().map(|h| h.join(".config"))).ok_or_else(|| anyhow!("cannot determine user config directory"))
}

/// OS-native per-user config directory (override with LIFTGATE_CONFIG_DIR).
pub fn default_config_dir() -> Result<PathBuf> {
    if let Some(dir) = config_dir_override() {
        return Ok(dir);
    }
    Ok(config_base_dir()?.join("liftgate"))
}

/// Moves a pre-rename `moonagy` config directory (vault, ChatGPT accounts,
/// telemetry) to the Liftgate location once. Returns the new directory when
/// something was moved; a no-op with an explicit override or an existing
/// Liftgate directory.
pub fn migrate_legacy_config_dir() -> Result<Option<PathBuf>> {
    if config_dir_override().is_some() {
        return Ok(None);
    }
    let base = config_base_dir()?;
    migrate_dir(&base.join(LEGACY_DIR_NAME), &base.join("liftgate"))
}

pub(crate) fn migrate_dir(old: &Path, new: &Path) -> Result<Option<PathBuf>> {
    if new.exists() || !old.is_dir() || std::fs::symlink_metadata(old)?.file_type().is_symlink() {
        return Ok(None);
    }
    if std::fs::rename(old, new).is_err() {
        // Cross-device or a file held open: copy, then drop the old copy so
        // secrets do not stay in two places.
        copy_dir(old, new).with_context(|| format!("copy {} to {}", old.display(), new.display()))?;
        let _ = std::fs::remove_dir_all(old);
    }
    Ok(Some(new.to_path_buf()))
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fsutil::ensure_safe_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dest = to.join(entry.file_name());
        if ty.is_dir() {
            copy_dir(&entry.path(), &dest)?;
        } else if ty.is_file() {
            std::fs::copy(entry.path(), &dest)?;
            fsutil::set_mode(&dest, 0o600);
        }
    }
    Ok(())
}

pub fn default_config_path() -> Result<PathBuf> {
    Ok(default_config_dir()?.join("config.json"))
}

pub fn default_data_dir() -> Result<PathBuf> {
    Ok(default_config_dir()?.join("data"))
}

type Listener = Box<dyn Fn(&Config) + Send + Sync>;

/// Thread-safe access and atomic 0600 persistence for [`Config`].
pub struct Store {
    path: PathBuf,
    cfg: RwLock<Config>,
    write_mu: Mutex<()>,
    listeners: RwLock<Vec<Listener>>,
    /// Modified time and size of the file as last loaded or saved here.
    stamp: Mutex<Option<FileStamp>>,
    last_check: Mutex<Option<std::time::Instant>>,
}

type FileStamp = (std::time::SystemTime, u64);

/// How often `get()` looks at the file for edits made by another process
/// (the `liftgate` CLI, a text editor) while the gateway is running.
const RELOAD_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let md = std::fs::metadata(path).ok()?;
    Some((md.modified().ok()?, md.len()))
}

impl Store {
    pub fn new(path: Option<PathBuf>) -> Result<Arc<Self>> {
        let path = match path {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => default_config_path()?,
        };
        let s = Arc::new(Self { path, cfg: RwLock::new(Config::default()), write_mu: Mutex::new(()), listeners: RwLock::new(vec![]), stamp: Mutex::new(None), last_check: Mutex::new(None) });
        match s.load() {
            Ok(()) => {}
            Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) => {}
            Err(e) => return Err(e),
        }
        Ok(s)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        self.path.exists()
    }

    pub fn on_change(&self, f: impl Fn(&Config) + Send + Sync + 'static) {
        self.listeners.write().push(Box::new(f));
    }

    pub fn get(&self) -> Config {
        self.reload_if_changed();
        self.cfg.read().clone()
    }

    /// Picks up edits another process made to the file, at most once per
    /// `RELOAD_CHECK_INTERVAL`. A file that fails to parse or validate keeps
    /// the current config in memory.
    fn reload_if_changed(&self) {
        {
            let mut last = self.last_check.lock();
            if last.is_some_and(|t| t.elapsed() < RELOAD_CHECK_INTERVAL) {
                return;
            }
            *last = Some(std::time::Instant::now());
        }
        self.check_file();
    }

    fn check_file(&self) {
        let Some(_g) = self.write_mu.try_lock() else { return };
        let now = file_stamp(&self.path);
        if now.is_none() || now == *self.stamp.lock() {
            return;
        }
        match self.load() {
            Ok(()) => {
                let cfg = self.cfg.read().clone();
                for f in self.listeners.read().iter() {
                    f(&cfg);
                }
            }
            Err(e) => {
                // Remember the stamp so a broken file is reported once.
                *self.stamp.lock() = now;
                eprintln!("! Ignoring changed config {}: {e:#}", self.path.display());
            }
        }
    }

    pub fn load(&self) -> Result<()> {
        fsutil::reject_symlink(&self.path)?;
        let stamp = file_stamp(&self.path);
        let raw = std::fs::read(&self.path)?;
        let pc: PersistedConfig = crate::jsonutil::from_slice_lenient(&raw).with_context(|| format!("parse config {}", self.path.display()))?;
        let mut cfg = from_persisted(pc);
        apply_defaults(&mut cfg);
        validate_config(&mut cfg).with_context(|| format!("invalid config {}", self.path.display()))?;
        *self.cfg.write() = cfg;
        *self.stamp.lock() = stamp;
        Ok(())
    }

    /// Validates, persists atomically with 0600 permissions, and notifies listeners.
    pub fn save(&self, next: Config) -> Result<()> {
        let _g = self.write_mu.lock();
        self.save_locked(next)
    }

    fn save_locked(&self, mut next: Config) -> Result<()> {
        apply_defaults(&mut next);
        validate_config(&mut next)?;
        next.updated_at = Some(chrono::Utc::now());
        let mut data = serde_json::to_vec_pretty(&to_persisted(&next))?;
        data.push(b'\n');
        fsutil::write_atomic(&self.path, &data, "config").context("write config")?;
        *self.stamp.lock() = file_stamp(&self.path);
        *self.cfg.write() = next.clone();
        for f in self.listeners.read().iter() {
            f(&next);
        }
        Ok(())
    }

    /// Applies `f` to the current config under the write lock and saves it.
    pub fn update(&self, f: impl FnOnce(&mut Config) -> Result<()>) -> Result<Config> {
        self.check_file();
        let _g = self.write_mu.lock();
        let mut cfg = self.cfg.read().clone();
        f(&mut cfg)?;
        self.save_locked(cfg)?;
        Ok(self.cfg.read().clone())
    }

    /// Merges UI/API config with stored secrets so masked placeholders never
    /// overwrite credentials, then validates and saves.
    pub fn update_from_api(&self, mut incoming: Config) -> Result<Config> {
        self.check_file();
        let _g = self.write_mu.lock();
        let current = self.cfg.read().clone();
        let existing: HashMap<&str, &ProviderConfig> = current.providers.iter().map(|p| (p.id.as_str(), p)).collect();
        for p in &mut incoming.providers {
            let prev = existing.get(p.id.as_str());
            let raw = p.api_key.expose().to_string();
            if raw.is_empty() || is_masked_placeholder(&raw) {
                if let Some(prev) = prev {
                    p.api_key = prev.api_key.clone();
                } else if is_masked_placeholder(&raw) {
                    bail!("provider {:?}: masked placeholder cannot be used as a new apiKey", p.id);
                }
            }
            let prev_hdrs = prev.map(|p| &p.custom_headers);
            for (hk, hv) in p.custom_headers.iter_mut() {
                if hv.is_empty() || is_masked_placeholder(hv) {
                    if let Some(pv) = prev_hdrs.and_then(|h| h.get(hk)) {
                        *hv = pv.clone();
                    } else if is_masked_placeholder(hv) {
                        bail!("provider {:?} header {:?}: masked placeholder cannot be saved for new header", p.id, hk);
                    }
                }
            }
        }
        self.save_locked(incoming)?;
        Ok(self.cfg.read().clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(id: &str, key: &str) -> ProviderConfig {
        ProviderConfig {
            id: id.into(),
            name: id.into(),
            enabled: true,
            api: "openai-compatible".into(),
            base_url: "https://api.example.com/v1".into(),
            api_key: SecretString::new(key),
            models: vec![ModelConfig { id: "M-1".into(), enabled: true, ..Default::default() }],
            ..Default::default()
        }
    }

    #[test]
    fn save_load_roundtrip_keeps_raw_secret_on_disk_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let store = Store::new(Some(path.clone())).unwrap();
        let mut cfg = store.get();
        let mut p = provider("p1", "sk-secret-value-123");
        p.custom_headers.insert("X-Key".into(), "header-secret-999".into());
        cfg.providers.push(p);
        store.save(cfg).unwrap();

        let disk = std::fs::read_to_string(&path).unwrap();
        assert!(disk.contains("sk-secret-value-123"));
        assert!(disk.contains("header-secret-999"));

        let public = serde_json::to_string(&store.get()).unwrap();
        assert!(!public.contains("sk-secret-value-123"));
        assert!(!public.contains("header-secret-999"));

        let reloaded = Store::new(Some(path)).unwrap().get();
        assert_eq!(reloaded.providers[0].api_key.expose(), "sk-secret-value-123");
        assert_eq!(reloaded.providers[0].models[0].alias, "m-1");
        assert_eq!(reloaded.providers[0].auth_type, "bearer");
    }

    #[test]
    fn picks_up_external_edits_and_keeps_them_on_update() {
        let provider = |id: &str, key: &str| {
            let mut p = provider(id, key);
            p.models[0].id = format!("M-{id}");
            p
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let store = Store::new(Some(path.clone())).unwrap();
        let mut cfg = store.get();
        cfg.providers.push(provider("p1", "sk-one"));
        store.save(cfg).unwrap();
        let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen2 = seen.clone();
        store.on_change(move |_| {
            seen2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });

        // Another process (the CLI) adds a provider.
        let other = Store::new(Some(path.clone())).unwrap();
        let mut c = other.get();
        c.providers.push(provider("p2", "sk-two"));
        other.save(c).unwrap();
        *store.last_check.lock() = None;
        assert_eq!(store.get().providers.len(), 2, "external edit is loaded");
        assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 1, "listeners hear about it");

        // Checks are throttled: an edit right after a check waits for the interval.
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(store.get().providers.len(), 2);
        // A broken file keeps the config in memory.
        *store.last_check.lock() = None;
        assert_eq!(store.get().providers.len(), 2);

        // update() starts from the file, so it never drops what the CLI wrote.
        other.save(other.get()).unwrap();
        let mut c = other.get();
        c.providers.push(provider("p3", "sk-three"));
        other.save(c).unwrap();
        let out = store.update(|c| {
            c.server.log_prompts = true;
            Ok(())
        });
        let ids: Vec<_> = out.unwrap().providers.iter().map(|p| p.id.clone()).collect();
        assert_eq!(ids, ["p1", "p2", "p3"]);
    }

    #[test]
    fn update_from_api_keeps_masked_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().join("c.json"))).unwrap();
        let mut cfg = store.get();
        cfg.providers.push(provider("p1", "sk-secret-value-123"));
        store.save(cfg).unwrap();

        let echoed: Config = serde_json::from_str(&serde_json::to_string(&store.get()).unwrap()).unwrap();
        let out = store.update_from_api(echoed).unwrap();
        assert_eq!(out.providers[0].api_key.expose(), "sk-secret-value-123");

        let mut bad = store.get();
        let mut np = provider("p2", "sk-a••••3456");
        np.models[0].id = "other".into();
        bad.providers.push(np);
        let bad: Config = serde_json::from_value({
            let mut v = serde_json::to_value(&bad).unwrap();
            v["providers"][1]["apiKey"] = "sk-a••••3456".into();
            v
        })
        .unwrap();
        assert!(store.update_from_api(bad).is_err());
    }

    #[test]
    fn rejects_non_loopback_and_duplicates() {
        let mut cfg = Config::default();
        cfg.server.host = "0.0.0.0".into();
        assert!(validate_config(&mut cfg).is_err());
        let mut cfg = Config::default();
        cfg.providers.push(provider("a", "k1"));
        cfg.providers.push(provider("a", "k2"));
        assert!(validate_config(&mut cfg).is_err());
    }

    #[test]
    fn auto_routing_picks_fast_and_pro() {
        let mut cfg = Config::default();
        let mut p = provider("p", "k");
        p.models = vec![
            ModelConfig { id: "big-pro".into(), enabled: true, inputs: vec!["text".into(), "image".into()], ..Default::default() },
            ModelConfig { id: "tiny-flash".into(), enabled: true, ..Default::default() },
        ];
        cfg.providers.push(p);
        auto_configure_smart_routing(&mut cfg);
        assert_eq!(cfg.routing.tier_map["flash"], "p/tiny-flash");
        assert_eq!(cfg.routing.tier_map["pro"], "p/big-pro");
        assert_eq!(cfg.routing.multimodal_model, "p/big-pro");
        assert_eq!(cfg.routing.default_model, "p/tiny-flash");
    }
}
