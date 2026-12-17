use super::secret::{SecretString, mask};
use chrono::{DateTime, Utc};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize, Serializer};
use std::collections::BTreeMap;

pub const DEFAULT_LISTEN_HOST: &str = "127.0.0.1";
pub const DEFAULT_LISTEN_PORT: u16 = 24180;
pub const CURRENT_SCHEMA_VER: i64 = 1;

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(n: &i64) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub schema_version: i64,
    pub server: ServerConfig,
    pub providers: Vec<ProviderConfig>,
    pub routing: RoutingConfig,
    pub guardrails: GuardrailConfig,
    pub antigravity: AntigravityConfig,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct ServerConfig {
    pub host: String,
    pub port: i64,
    /// Explicit opt-in for http:// LAN upstreams.
    #[serde(skip_serializing_if = "is_false")]
    pub allow_insecure_lan: bool,
    pub read_timeout_sec: i64,
    pub write_timeout_sec: i64,
    #[serde(rename = "upstreamTimeoutSec")]
    pub upstream_timeout: i64,
    /// Always false by default for privacy.
    pub log_prompts: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self { host: DEFAULT_LISTEN_HOST.into(), port: DEFAULT_LISTEN_PORT as i64, allow_insecure_lan: false, read_timeout_sec: 60, write_timeout_sec: 600, upstream_timeout: 300, log_prompts: false }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// "anthropic-messages", "openai-compatible", or "openai-responses".
    pub api: String,
    pub base_url: String,
    /// "apiKey", "bearer", "none", or "chatgpt-oauth".
    #[serde(rename = "auth")]
    pub auth_type: String,
    pub api_key: SecretString,
    /// Linked OAuth account ID (for chatgpt-oauth).
    pub account_id: String,
    pub custom_headers: BTreeMap<String, String>,
    /// "manual", "local", or "chatgpt".
    pub source: String,
    pub models: Vec<ModelConfig>,
}

/// Public serialization masks the API key and every custom header value so
/// API/JSON responses never disclose bearer tokens or custom auth headers.
impl Serialize for ProviderConfig {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("ProviderConfig", 11)?;
        st.serialize_field("id", &self.id)?;
        st.serialize_field("name", &self.name)?;
        st.serialize_field("enabled", &self.enabled)?;
        st.serialize_field("api", &self.api)?;
        st.serialize_field("baseUrl", &self.base_url)?;
        st.serialize_field("auth", &self.auth_type)?;
        st.serialize_field("apiKey", &self.api_key.masked())?;
        if !self.account_id.is_empty() {
            st.serialize_field("accountId", &self.account_id)?;
        }
        if !self.custom_headers.is_empty() {
            let masked: BTreeMap<&String, String> = self.custom_headers.iter().map(|(k, v)| (k, if v.trim().is_empty() { v.clone() } else { mask(v) })).collect();
            st.serialize_field("customHeaders", &masked)?;
        }
        if !self.source.is_empty() {
            st.serialize_field("source", &self.source)?;
        }
        st.serialize_field("models", &self.models)?;
        st.end()
    }
}

/// Maps common provider API dialect aliases to the canonical values.
pub fn normalize_api_type(api: &str) -> String {
    match api.trim().to_lowercase().as_str() {
        "" | "anthropic" | "anthropic-messages" => "anthropic-messages".into(),
        "openai" | "openai-compatible" | "openai-completions" | "chat-completions" => "openai-compatible".into(),
        "openai-responses" | "responses" => "openai-responses".into(),
        _ => api.trim().to_string(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ThinkingConfig {
    /// "anthropic-adaptive", "enabled", "off".
    pub mode: String,
    pub efforts: Vec<String>,
    pub default_level: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub budget_tokens: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelConfig {
    /// Upstream model ID.
    pub id: String,
    /// Short alias exposed to Antigravity.
    pub alias: String,
    pub name: String,
    pub enabled: bool,
    /// ["text"], ["text","image","video"].
    pub inputs: Vec<String>,
    pub reasoning: bool,
    pub thinking: ThinkingConfig,
    pub context_window: i64,
    pub max_tokens: i64,
    /// Safe default max_tokens when the client omits it.
    pub default_max_out: i64,
    pub supports_tools: bool,
    /// Optional: ["orchestrator","executor"]; empty allows both.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    /// Lower = preferred for tie-break.
    #[serde(skip_serializing_if = "is_zero")]
    pub priority: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

impl ModelConfig {
    /// Whether the model is permitted in the given Orchestrator role.
    pub fn allows_role(&self, role: &str) -> bool {
        self.roles.is_empty() || self.roles.iter().any(|r| r.trim().eq_ignore_ascii_case(role))
    }

    pub fn supports_media(&self, kind: &str) -> bool {
        self.inputs.iter().any(|i| i == kind)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct RoutingConfig {
    pub default_model: String,
    pub tier_map: BTreeMap<String, String>,
    pub background_guard: bool,
    pub background_model: String,
    pub background_effort: String,
    pub multimodal_auto_route: bool,
    pub multimodal_model: String,
    pub fallback_enabled: bool,
    pub fallback_order: Vec<String>,
    pub prompt_cache_control: bool,
}

impl Default for RoutingConfig {
    fn default() -> Self {
        let mut tier_map = BTreeMap::new();
        for k in ["flash", "flash_lite", "pro"] {
            tier_map.insert(k.to_string(), String::new());
        }
        Self {
            default_model: String::new(),
            tier_map,
            background_guard: true,
            background_model: String::new(),
            background_effort: "minimal".into(),
            multimodal_auto_route: true,
            multimodal_model: String::new(),
            fallback_enabled: true,
            fallback_order: vec![],
            prompt_cache_control: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GuardrailConfig {
    pub max_requests_per_minute: i64,
    pub max_concurrent: i64,
    pub breaker_failure_limit: i64,
    pub breaker_cooldown_sec: i64,
    pub max_retries: i64,
}

impl Default for GuardrailConfig {
    fn default() -> Self {
        Self { max_requests_per_minute: 120, max_concurrent: 12, breaker_failure_limit: 5, breaker_cooldown_sec: 30, max_retries: 1 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct AntigravityConfig {
    /// Default: ~/.gemini/antigravity-cli/settings.json
    pub settings_path: String,
    /// Antigravity IDE user settings.json (auto-detected when empty).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ide_settings_path: String,
    pub expose_tier_aliases: bool,
    pub model_prefix: String,
    /// Opt-in: injects the Orchestrator mode selector into the catalog and
    /// puts Liftgate models first in the orchestrator/executor role lists.
    pub unlock_orchestrator: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub synced_models: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VER,
            server: ServerConfig::default(),
            providers: vec![],
            routing: RoutingConfig::default(),
            guardrails: GuardrailConfig::default(),
            antigravity: AntigravityConfig::default(),
            updated_at: None,
        }
    }
}

/// Picks sensible tier, background, multimodal and fallback routes from the
/// enabled models, filling only the slots that are still empty.
#[cfg(test)]
pub fn auto_configure_smart_routing(cfg: &mut Config) {
    let (mut fast_ref, mut pro_ref, mut multi_ref) = (String::new(), String::new(), String::new());
    let mut all_refs: Vec<String> = vec![];

    for p in cfg.providers.iter().filter(|p| p.enabled) {
        for m in p.models.iter().filter(|m| m.enabled) {
            let r = format!("{}/{}", p.id, m.id);
            all_refs.push(r.clone());
            let lower = format!("{} {}", m.id, m.name).to_lowercase();
            if (m.supports_media("image") || m.supports_media("video")) && multi_ref.is_empty() {
                multi_ref = r.clone();
            }
            let is_fast = ["flash", "lite", "fast", "haiku"].iter().any(|k| lower.contains(k));
            let is_pro = !is_fast && ["-max", " max", "pro", "opus", "sonnet"].iter().any(|k| lower.contains(k));
            if is_fast && fast_ref.is_empty() {
                fast_ref = r.clone();
            }
            if is_pro && pro_ref.is_empty() {
                pro_ref = r.clone();
            }
        }
    }
    if all_refs.is_empty() {
        return;
    }
    if fast_ref.is_empty() {
        fast_ref = all_refs[0].clone();
    }
    if pro_ref.is_empty() {
        pro_ref = all_refs.get(1).unwrap_or(&all_refs[0]).clone();
    }
    if multi_ref.is_empty() {
        multi_ref = pro_ref.clone();
    }

    let r = &mut cfg.routing;
    if r.default_model.is_empty() {
        r.default_model = fast_ref.clone();
    }
    for (k, v) in [("flash", &fast_ref), ("flash_lite", &fast_ref), ("pro", &pro_ref)] {
        let e = r.tier_map.entry(k.to_string()).or_default();
        if e.is_empty() {
            *e = v.clone();
        }
    }
    if r.background_model.is_empty() {
        r.background_model = fast_ref.clone();
    }
    if r.background_effort.is_empty() {
        r.background_effort = "minimal".into();
    }
    if r.multimodal_model.is_empty() {
        r.multimodal_model = multi_ref;
    }
    if r.fallback_order.is_empty() {
        r.fallback_order = all_refs;
    }
}
