//! Plaintext-secret detection for manifest sources.
//!
//! The mcp group is the core of a setup, so it is never excluded from a
//! manifest for carrying credentials — instead, tatu points at exactly which
//! JSON paths look like plaintext secrets. Keeping the manifest repo private
//! is the dev's responsibility; this module makes that responsibility visible.

use serde_json::Value;

/// Collect dot-paths of string values that look like plaintext secrets.
pub fn scan(value: &Value, path: &str, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                if looks_secret_key(k)
                    && let Value::String(s) = v
                    && is_plaintext_secret(s)
                {
                    out.push(p.clone());
                }
                scan(v, &p, out);
            }
        }
        Value::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
                scan(v, &format!("{path}[{i}]"), out);
            }
        }
        _ => {}
    }
}

fn looks_secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.contains("token")
        || k.contains("secret")
        || k.contains("password")
        || k.contains("credential")
        || k.contains("apikey")
        || k.contains("api_key")
        || (k.contains("key") && !k.contains("keyboard"))
}

/// Reference-style values are fine: op:// (1Password), ${VAR}/$VAR (env),
/// plus the common non-secret booleans.
fn is_plaintext_secret(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty()
        && !t.starts_with("op://")
        && !t.starts_with("${")
        && !t.starts_with('$')
        && t != "true"
        && t != "false"
}
