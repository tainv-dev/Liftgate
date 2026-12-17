use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// Wraps a credential so it is never printed in logs or standard API
/// responses. Call [`SecretString::expose`] only at the outbound boundary
/// or when persisting to the 0600 vault.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(v: impl AsRef<str>) -> Self {
        Self(v.as_ref().trim().to_string())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }

    /// Safe display preview (e.g. "sk-a••••9f2e").
    pub fn masked(&self) -> String {
        mask(&self.0)
    }
}

pub fn mask(v: &str) -> String {
    let v = v.trim();
    if v.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = v.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}••••{tail}")
}

/// True when a value is a masked placeholder echoed back by the UI.
pub fn is_masked_placeholder(v: &str) -> bool {
    v.contains("••••") || v == "[REDACTED]"
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() { f.write_str("\"\"") } else { f.write_str("[REDACTED]") }
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() { Ok(()) } else { f.write_str("[REDACTED]") }
    }
}

/// Serializes masked by default so an accidental serialization never leaks secrets.
impl Serialize for SecretString {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.masked())
    }
}

impl<'de> Deserialize<'de> for SecretString {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = Option::<String>::deserialize(d)?.unwrap_or_default();
        Ok(SecretString::new(raw))
    }
}

/// Removes the given secrets from arbitrary text (error messages, upstream bodies).
pub fn redact_text(input: &str, secrets: &[&SecretString]) -> String {
    let mut out = input.to_string();
    for sec in secrets {
        let raw = sec.expose();
        if raw.len() >= 4 {
            out = out.replace(raw, "[REDACTED]");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_and_redacts() {
        let s = SecretString::new("  sk-abcdef123456  ");
        assert_eq!(s.expose(), "sk-abcdef123456");
        assert_eq!(s.masked(), "sk-a••••3456");
        assert_eq!(serde_json::to_string(&s).unwrap(), "\"sk-a••••3456\"");
        assert_eq!(format!("{s}"), "[REDACTED]");
        assert_eq!(SecretString::new("short").masked(), "••••••••");
        assert_eq!(redact_text("key=sk-abcdef123456!", &[&s]), "key=[REDACTED]!");
    }
}
