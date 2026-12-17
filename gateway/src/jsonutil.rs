//! JSON helpers that mirror Go's encoding/json leniency.

use serde::de::DeserializeOwned;
use serde_json::Value;

/// Recursively removes `null` object members so they fall back to serde
/// defaults (Go leaves the zero value in place when it decodes `null`).
pub fn strip_nulls(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(m.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k, strip_nulls(v))).collect()),
        Value::Array(a) => Value::Array(a.into_iter().map(strip_nulls).collect()),
        other => other,
    }
}

/// Decodes JSON into `T`, treating `null` members as absent.
pub fn from_slice_lenient<T: DeserializeOwned>(data: &[u8]) -> serde_json::Result<T> {
    let v: Value = serde_json::from_slice(data)?;
    serde_json::from_value(strip_nulls(v))
}

#[cfg(test)]
pub fn from_value_lenient<T: DeserializeOwned>(v: Value) -> serde_json::Result<T> {
    serde_json::from_value(strip_nulls(v))
}

/// Go's json.Marshal escapes <, > and & as < etc. Upstream signatures do
/// not depend on it, so we emit plain serde_json output; this helper exists
/// for the few places that must render JSON inside HTML.
pub fn to_html_safe_json(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_default().replace('<', "\\u003c").replace('>', "\\u003e").replace('&', "\\u0026")
}

/// Parses JSON with comments and trailing commas (JSONC, as used by VS Code
/// settings files). Returns the parsed value; formatting is not preserved.
pub fn parse_jsonc(input: &str) -> serde_json::Result<Value> {
    serde_json::from_str(&strip_jsonc(input))
}

/// Removes // and /* */ comments and trailing commas outside strings.
pub fn strip_jsonc(input: &str) -> String {
    let src = input.strip_prefix('\u{feff}').unwrap_or(input);
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    let mut in_str = false;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                out.push(c);
                i += 1;
            }
            '/' if i + 1 < chars.len() && chars[i + 1] == '/' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if i + 1 < chars.len() && chars[i + 1] == '*' => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i = (i + 2).min(chars.len());
            }
            ',' => {
                // Drop a trailing comma before } or ].
                let mut j = i + 1;
                loop {
                    while j < chars.len() && chars[j].is_whitespace() {
                        j += 1;
                    }
                    if j + 1 < chars.len() && chars[j] == '/' && chars[j + 1] == '/' {
                        while j < chars.len() && chars[j] != '\n' {
                            j += 1;
                        }
                        continue;
                    }
                    if j + 1 < chars.len() && chars[j] == '/' && chars[j + 1] == '*' {
                        j += 2;
                        while j + 1 < chars.len() && !(chars[j] == '*' && chars[j + 1] == '/') {
                            j += 1;
                        }
                        j = (j + 2).min(chars.len());
                        continue;
                    }
                    break;
                }
                if j < chars.len() && (chars[j] == '}' || chars[j] == ']') {
                    i += 1;
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jsonc_comments_and_trailing_commas() {
        let src = "\u{feff}{\n // c\n \"a\": \"x//y\", /* b */ \"b\": [1,2,],\n \"c\": {\"d\": 1,}, // t\n}";
        let v = parse_jsonc(src).unwrap();
        assert_eq!(v["a"], "x//y");
        assert_eq!(v["b"], serde_json::json!([1, 2]));
        assert_eq!(v["c"]["d"], 1);
    }

    #[test]
    fn nulls_become_defaults() {
        #[derive(serde::Deserialize, Default)]
        #[serde(default)]
        struct T {
            a: String,
            b: Vec<i32>,
        }
        let t: T = from_slice_lenient(br#"{"a":null,"b":null}"#).unwrap();
        assert!(t.a.is_empty() && t.b.is_empty());
    }
}
