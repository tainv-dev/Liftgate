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

/// OS-native per-user config directory (override with MOONAGY_CONFIG_DIR).
pub fn default_config_dir() -> Result<PathBuf> {
    if let Ok(env) = std::env::var("MOONAGY_CONFIG_DIR")
        && !env.trim().is_empty()
    {
        return Ok(PathBuf::from(env.trim()));
    }
    let base = fsutil::user_config_dir().or_else(|| fsutil::home_dir().map(|h| h.join(".config"))).ok_or_else(|| anyhow!("cannot determine user config directory"))?;
    Ok(base.join("moonagy"))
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
}

impl Store {
    pub fn new(path: Option<PathBuf>) -> Result<Arc<Self>> {
        let path = match path {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => default_config_path()?,
        };
        let s = Arc::new(Self { path, cfg: RwLock::new(Config::default()), write_mu: Mutex::new(()), listeners: RwLock::new(vec![]) });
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
        self.cfg.read().clone()
    }

    pub fn load(&self) -> Result<()> {
        fsutil::reject_symlink(&self.path)?;
        let raw = std::fs::read(&self.path)?;
        let pc: PersistedConfig = crate::jsonutil::from_slice_lenient(&raw).with_context(|| format!("parse config {}", self.path.display()))?;
        let mut cfg = from_persisted(pc);
        apply_defaults(&mut cfg);
        validate_config(&mut cfg).with_context(|| format!("invalid config {}", self.path.display()))?;
        *self.cfg.write() = cfg;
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
        *self.cfg.write() = next.clone();
        for f in self.listeners.read().iter() {
            f(&next);
        }
        Ok(())
    }

    /// Applies `f` to the current config under the write lock and saves it.
    pub fn update(&self, f: impl FnOnce(&mut Config) -> Result<()>) -> Result<Config> {
        let _g = self.write_mu.lock();
        let mut cfg = self.get();
        f(&mut cfg)?;
        self.save_locked(cfg)?;
        Ok(self.get())
    }

    /// Merges UI/API config with stored secrets so masked placeholders never
    /// overwrite credentials, then validates and saves.
    pub fn update_from_api(&self, mut incoming: Config) -> Result<Config> {
        let _g = self.write_mu.lock();
        let current = self.get();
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
        Ok(self.get())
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
