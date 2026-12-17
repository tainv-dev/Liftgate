use super::types::Config;
use anyhow::{Result, anyhow, bail};
use std::net::IpAddr;

const ALLOWED_API_TYPES: &[&str] = &["anthropic-messages", "openai-compatible", "openai-responses"];
const ALLOWED_AUTH_TYPES: &[&str] = &["apiKey", "bearer", "none", "chatgpt-oauth"];

/// Checks structural and security invariants, normalizing fields in place.
pub fn validate_config(cfg: &mut Config) -> Result<()> {
    validate_listen_host(&cfg.server.host)?;
    if !(1024..=65535).contains(&cfg.server.port) {
        bail!("server.port must be between 1024 and 65535 (got {})", cfg.server.port);
    }
    let allow_lan = cfg.server.allow_insecure_lan;
    let mut seen_providers = std::collections::HashSet::new();
    let mut seen_aliases = std::collections::HashSet::new();

    for (i, p) in cfg.providers.iter_mut().enumerate() {
        p.id = p.id.trim().to_string();
        if p.id.is_empty() {
            bail!("provider[{i}]: id is required");
        }
        if p.id.contains([' ', '/', '\t', '\n', '\r']) {
            bail!("provider {:?}: id must not contain spaces or slashes", p.id);
        }
        if !seen_providers.insert(p.id.clone()) {
            bail!("duplicate provider id {:?}", p.id);
        }
        if p.api.is_empty() {
            p.api = "anthropic-messages".into();
        }
        if !ALLOWED_API_TYPES.contains(&p.api.as_str()) {
            bail!("provider {:?}: unsupported api type {:?}", p.id, p.api);
        }
        if p.auth_type == "siwc" {
            p.auth_type = "chatgpt-oauth".into();
        }
        if p.auth_type.is_empty() {
            p.auth_type = if p.api == "openai-compatible" || p.api == "openai-responses" { "bearer" } else { "apiKey" }.into();
        }
        if !ALLOWED_AUTH_TYPES.contains(&p.auth_type.as_str()) {
            bail!("provider {:?}: unsupported auth type {:?}", p.id, p.auth_type);
        }
        if p.auth_type == "chatgpt-oauth" {
            p.api = "openai-responses".into();
            if p.base_url.trim().is_empty() {
                p.base_url = "https://api.openai.com/v1".into();
            }
        }
        validate_upstream_url(&p.base_url, allow_lan).map_err(|e| anyhow!("provider {:?}: {e}", p.id))?;
        if p.enabled && p.auth_type != "none" && p.auth_type != "chatgpt-oauth" && p.api_key.is_empty() {
            bail!("provider {:?}: apiKey is required when enabled", p.id);
        }
        for (j, m) in p.models.iter_mut().enumerate() {
            m.id = m.id.trim().to_string();
            if m.id.is_empty() {
                bail!("provider {:?} model[{j}]: id is required", p.id);
            }
            if m.alias.is_empty() {
                m.alias = m.id.to_lowercase();
            }
            if !seen_aliases.insert(m.alias.clone()) {
                bail!("duplicate model alias {:?}", m.alias);
            }
            if m.inputs.is_empty() {
                m.inputs = vec!["text".into()];
            }
            if m.context_window <= 0 {
                m.context_window = 200_000;
            }
            if m.max_tokens <= 0 {
                m.max_tokens = 32_768;
            }
            if m.default_max_out <= 0 {
                m.default_max_out = 16_384.min(m.max_tokens);
            }
            if m.default_max_out > m.max_tokens {
                m.default_max_out = m.max_tokens;
            }
        }
    }

    let g = &mut cfg.guardrails;
    if g.max_requests_per_minute < 0 {
        bail!("guardrails.maxRequestsPerMinute cannot be negative");
    }
    if g.max_concurrent < 1 {
        g.max_concurrent = 8;
    }
    if g.breaker_failure_limit < 1 {
        g.breaker_failure_limit = 5;
    }
    if g.breaker_cooldown_sec < 5 {
        g.breaker_cooldown_sec = 30;
    }
    if !(0..=5).contains(&g.max_retries) {
        bail!("guardrails.maxRetries must be between 0 and 5");
    }
    Ok(())
}

fn parse_ip(host: &str) -> Option<IpAddr> {
    host.trim_start_matches('[').trim_end_matches(']').parse().ok()
}

/// Restricts binding strictly to loopback addresses.
pub fn validate_listen_host(host: &str) -> Result<()> {
    let h = host.trim();
    if h.is_empty() {
        bail!("server.host is required");
    }
    if h == "localhost" || h == "127.0.0.1" || h == "::1" {
        return Ok(());
    }
    if parse_ip(h).is_some_and(|ip| ip.is_loopback()) {
        return Ok(());
    }
    bail!("server.host {host:?} rejected: liftgate only binds to loopback (127.0.0.1 / ::1 / localhost)")
}

pub fn is_private_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private(),
        IpAddr::V6(v6) => v6.is_unique_local(),
    }
}

pub fn is_link_local(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_unicast_link_local(),
    }
}

pub fn is_metadata_host(hostname: &str) -> bool {
    if matches!(hostname, "169.254.169.254" | "metadata.google.internal" | "metadata") {
        return true;
    }
    parse_ip(hostname).is_some_and(|ip| is_link_local(&ip))
}

/// Lower-cased hostname without IPv6 brackets (like Go's URL.Hostname()).
pub fn url_hostname(u: &url::Url) -> String {
    u.host_str().unwrap_or("").trim_start_matches('[').trim_end_matches(']').to_lowercase()
}

/// Prevents SSRF and plaintext key leakage: HTTPS for remote hosts; HTTP only
/// for loopback, or private LAN ranges when allowInsecureLan is enabled.
pub fn validate_upstream_url(raw: &str, allow_insecure_lan: bool) -> Result<()> {
    let raw = raw.trim();
    if raw.is_empty() {
        bail!("baseUrl is required");
    }
    let u = url::Url::parse(raw).map_err(|e| anyhow!("invalid baseUrl: {e}"))?;
    if u.host_str().unwrap_or("").is_empty() {
        bail!("baseUrl missing host");
    }
    if !u.username().is_empty() || u.password().is_some() {
        bail!("baseUrl must not embed credentials in URL");
    }
    let scheme = u.scheme().to_lowercase();
    let hostname = url_hostname(&u);
    match scheme.as_str() {
        "https" => {
            if is_metadata_host(&hostname) {
                bail!("blocked metadata host {hostname:?}");
            }
            Ok(())
        }
        "http" => {
            if matches!(hostname.as_str(), "localhost" | "127.0.0.1" | "::1") {
                return Ok(());
            }
            let ip = parse_ip(&hostname);
            if ip.is_some_and(|ip| ip.is_loopback()) {
                return Ok(());
            }
            if allow_insecure_lan && ip.is_some_and(|ip| is_private_ip(&ip)) && !is_metadata_host(&hostname) {
                return Ok(());
            }
            bail!("insecure http:// rejected for {hostname:?} (use https://, or localhost, or opt-in allowInsecureLan for private IPs)")
        }
        other => bail!("unsupported URL scheme {other:?} (only https or local http allowed)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_url_rules() {
        assert!(validate_upstream_url("https://api.openai.com/v1", false).is_ok());
        assert!(validate_upstream_url("http://127.0.0.1:11434", false).is_ok());
        assert!(validate_upstream_url("http://localhost:1234/v1", false).is_ok());
        assert!(validate_upstream_url("http://[::1]:8080", false).is_ok());
        assert!(validate_upstream_url("http://192.168.1.5:8080", false).is_err());
        assert!(validate_upstream_url("http://192.168.1.5:8080", true).is_ok());
        assert!(validate_upstream_url("http://169.254.169.254", true).is_err());
        assert!(validate_upstream_url("https://169.254.169.254", false).is_err());
        assert!(validate_upstream_url("http://example.com", false).is_err());
        assert!(validate_upstream_url("https://user:pw@example.com", false).is_err());
        assert!(validate_upstream_url("ftp://example.com", false).is_err());
    }

    #[test]
    fn listen_host_loopback_only() {
        assert!(validate_listen_host("127.0.0.1").is_ok());
        assert!(validate_listen_host("::1").is_ok());
        assert!(validate_listen_host("127.0.0.2").is_ok());
        assert!(validate_listen_host("0.0.0.0").is_err());
        assert!(validate_listen_host("192.168.0.1").is_err());
    }
}
