//! Plaintext-secret detection and the op:// reference contract.
//!
//! The mcp group is the core of a setup, so it is never excluded from a
//! manifest for carrying credentials — instead, tatu points at exactly which
//! JSON paths look like plaintext secrets and supports op:// (1Password)
//! references as the storage form. Keeping the manifest repo private is the
//! dev's responsibility; this module makes that responsibility visible.

use crate::exec;
use anyhow::Result;
use serde_json::Value;
use std::time::Duration;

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

/// Collect (dot-path, reference) for every op:// value in a JSON tree.
pub fn op_refs(value: &Value, path: &str, out: &mut Vec<(String, String)>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                if let Value::String(s) = v
                    && s.trim().starts_with("op://")
                {
                    out.push((p.clone(), s.trim().to_string()));
                }
                op_refs(v, &p, out);
            }
        }
        Value::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
                op_refs(v, &format!("{path}[{i}]"), out);
            }
        }
        _ => {}
    }
}

/// Does `actual` still carry every op:// reference from `desired` at its
/// path, unresolved? Returns the dot-paths where the value differs or is
/// absent — the json_merge post-check: a resolved token in the target file
/// means something resolved a reference that must stay a reference.
pub fn refs_preserved(desired: &Value, actual: &Value) -> Vec<String> {
    fn walk(desired: &Value, actual: Option<&Value>, path: &str, bad: &mut Vec<String>) {
        match (desired, actual) {
            (Value::Object(d), Some(Value::Object(a))) => {
                for (k, dv) in d {
                    let p = if path.is_empty() {
                        k.clone()
                    } else {
                        format!("{path}.{k}")
                    };
                    walk(dv, a.get(k), &p, bad);
                }
            }
            (Value::String(want), Some(Value::String(got))) => {
                if want.trim().starts_with("op://") && want.trim() != got.trim() {
                    bad.push(path.to_string());
                }
            }
            (Value::String(want), None) => {
                if want.trim().starts_with("op://") {
                    bad.push(path.to_string());
                }
            }
            (Value::Object(_), _) => {
                // desired has a subtree, actual does not (or is not an
                // object): nothing below can preserve a reference
                let mut refs = Vec::new();
                op_refs(desired, path, &mut refs);
                bad.extend(refs.into_iter().map(|(p, _)| p));
            }
            _ => {}
        }
    }
    let mut bad = Vec::new();
    walk(desired, Some(actual), "", &mut bad);
    bad
}

/// One op:// reference validation outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefOutcome {
    Ok,
    Broken(String),
}

/// Read one op:// reference via the op CLI (honors the TATU_OP_BIN
/// override) — Ok carries the resolved value, never persisted by tatu.
pub fn op_read(reference: &str, timeout: Duration) -> Result<String> {
    let out = exec::run("op", &["read", reference], timeout)?;
    if out.success() {
        Ok(out.stdout.trim().to_string())
    } else {
        anyhow::bail!(
            "{}",
            if out.stderr.trim().is_empty() {
                "op read failed".to_string()
            } else {
                out.stderr.trim().to_string()
            }
        )
    }
}

/// Validate every unique reference once, via `op read`.
pub fn validate_refs(refs: &[String]) -> Vec<(String, RefOutcome)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for r in refs {
        if !seen.insert(r.clone()) {
            continue;
        }
        let outcome = match op_read(r, Duration::from_secs(30)) {
            Ok(_) => RefOutcome::Ok,
            Err(e) => RefOutcome::Broken(format!("{e:#}")),
        };
        out.push((r.clone(), outcome));
    }
    out
}

/// Everything `doctor --secrets` reports.
#[derive(Debug, Default)]
pub struct SecretsReport {
    /// (where, dot-path, outcome) — where is a source file or live target.
    pub refs: Vec<(String, String, RefOutcome)>,
    /// (where, dot-path) of plaintext-looking secret values.
    pub plaintext: Vec<(String, String)>,
}

impl SecretsReport {
    pub fn problems(&self) -> usize {
        let broken = self
            .refs
            .iter()
            .filter(|(_, _, o)| !matches!(o, RefOutcome::Ok))
            .count();
        broken + self.plaintext.len()
    }
}

/// Scan the manifest's json_merge sources and their live targets for
/// op:// references and plaintext secrets; validate each unique reference.
pub fn doctor_report(
    manifest: &crate::manifest::Manifest,
    base: &std::path::Path,
) -> SecretsReport {
    use crate::journal::expand_home;
    // (where, dot-path, reference) — references validated once, at the end
    let mut triples: Vec<(String, String, String)> = Vec::new();
    let mut plaintext: Vec<(String, String)> = Vec::new();
    for step in &manifest.steps {
        let crate::manifest::Provider::JsonMerge { target, source } = &step.provider else {
            continue;
        };
        for (label, path) in [
            (source.clone(), src_path(base, source)),
            (target.clone(), expand_home(target)),
        ] {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let mut refs = Vec::new();
            op_refs(&v, "", &mut refs);
            for (dot, reference) in refs {
                triples.push((label.clone(), dot, reference));
            }
            let mut plain = Vec::new();
            scan(&v, "", &mut plain);
            for dot in plain {
                plaintext.push((label.clone(), dot));
            }
        }
    }
    let unique: Vec<String> = triples.iter().map(|(_, _, r)| r.clone()).collect();
    let outcomes: std::collections::HashMap<String, RefOutcome> =
        validate_refs(&unique).into_iter().collect();
    let refs = triples
        .into_iter()
        .map(|(where_, dot, reference)| {
            let outcome = outcomes
                .get(&reference)
                .cloned()
                .unwrap_or(RefOutcome::Broken("not validated".to_string()));
            (where_, dot, outcome)
        })
        .collect();
    SecretsReport { refs, plaintext }
}

fn src_path(base: &std::path::Path, source: &str) -> std::path::PathBuf {
    base.join(source)
}
