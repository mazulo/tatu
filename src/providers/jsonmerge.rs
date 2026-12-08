//! The `json_merge` provider: guarantee a JSON subtree inside a target file
//! (e.g. an MCP server entry in `~/.cursor/mcp.json`).
//!
//! Contract (from the adversarial review):
//! - check is deep-equal on VALUES, never just key presence — drift lists the
//!   exact JSON paths that differ, so `tatu update` actually converges.
//! - apply is additive-only: keys present in the target but not in the
//!   source are never removed (a dev's manual servers survive).
//! - atomic write + one-shot `.tatu-bak` backup before the first overwrite.
//! - guarded: refuses to run while Claude Code or Cursor is open, because
//!   those apps rewrite these files on exit and would silently revert the
//!   merge (pass --force to override).

use crate::exec;
use crate::flags;
use crate::fsutil;
use crate::journal::expand_home;
use crate::provider::{CheckStatus, Provider};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug)]
pub struct JsonMerge {
    pub target: PathBuf,
    pub source: PathBuf,
}

impl JsonMerge {
    pub fn new(target: String, source: PathBuf) -> Self {
        Self {
            target: expand_home(&target),
            source,
        }
    }

    fn desired(&self) -> Result<Value> {
        let text = std::fs::read_to_string(&self.source)
            .with_context(|| format!("source file {} is unreadable", self.source.display()))?;
        let v: Value = serde_json::from_str(&text)
            .with_context(|| format!("source {} is not valid JSON", self.source.display()))?;
        if !v.is_object() {
            bail!("source {} must be a JSON object", self.source.display());
        }
        Ok(v)
    }

    fn current(&self) -> Result<Option<Value>> {
        match std::fs::read_to_string(&self.target) {
            Ok(s) => Ok(Some(serde_json::from_str(&s).with_context(|| {
                format!(
                    "target {} is not valid JSON; refusing to merge",
                    self.target.display()
                )
            })?)),
            Err(_) if !self.target.exists() => Ok(None),
            Err(e) => bail!("cannot read {}: {e}", self.target.display()),
        }
    }
}

/// Collect the dot-paths in `desired` whose values differ in `actual`.
fn diff(desired: &Value, actual: &Value, prefix: &str, out: &mut Vec<String>) {
    match (desired, actual) {
        (Value::Object(d), Value::Object(a)) => {
            for (k, dv) in d {
                let p = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                match a.get(k) {
                    None => out.push(p),
                    Some(av) => diff(dv, av, &p, out),
                }
            }
        }
        (d, a) if d == a => {}
        _ => out.push(prefix.to_string()),
    }
}

/// Deep merge, source wins on conflicts, never removes keys.
fn merge(target: &mut Value, source: &Value) {
    match (target, source) {
        (Value::Object(t), Value::Object(s)) => {
            for (k, sv) in s {
                let can_recurse =
                    matches!((t.get(k), sv), (Some(Value::Object(_)), Value::Object(_)));
                if can_recurse {
                    if let Some(tv @ Value::Object(_)) = t.get_mut(k) {
                        merge(tv, sv);
                    }
                } else {
                    t.insert(k.clone(), sv.clone());
                }
            }
        }
        (t, s) => *t = s.clone(),
    }
}

fn apps_running() -> Vec<&'static str> {
    let mut found = Vec::new();
    for p in ["claude", "Cursor"] {
        let running = exec::run_bin("pgrep", &["-x", p], Duration::from_secs(5))
            .map(|o| o.success())
            .unwrap_or(false);
        if running {
            found.push(p);
        }
    }
    found
}

impl Provider for JsonMerge {
    fn kind(&self) -> &'static str {
        "json_merge"
    }

    fn describe(&self) -> String {
        format!(
            "merge {} -> {}",
            self.source.display(),
            self.target.display()
        )
    }

    fn caveats(&self) -> Vec<String> {
        let Ok(desired) = self.desired() else {
            return Vec::new();
        };
        let mut found = Vec::new();
        crate::secrets::scan(&desired, "", &mut found);
        found
            .iter()
            .take(3)
            .map(|p| format!("plaintext-looking secret at {p}"))
            .chain(std::iter::once(
                "keep the manifest repo private; M2 moves these to op:// references".to_string(),
            ))
            .collect()
    }

    fn check(&self) -> Result<CheckStatus> {
        let desired = self.desired()?;
        match self.current()? {
            None => Ok(CheckStatus::Missing),
            Some(current) => {
                let mut paths = Vec::new();
                diff(&desired, &current, "", &mut paths);
                if paths.is_empty() {
                    Ok(CheckStatus::Ok)
                } else {
                    let mut shown: Vec<String> = paths.iter().take(5).cloned().collect();
                    if paths.len() > 5 {
                        shown.push(format!("+{} more", paths.len() - 5));
                    }
                    Ok(CheckStatus::Drift(shown))
                }
            }
        }
    }

    fn apply(&self, _status: &CheckStatus) -> Result<()> {
        if !flags::force() {
            let running = apps_running();
            if !running.is_empty() {
                bail!(
                    "{} {} running; they may rewrite {} on exit and silently revert this merge. Close them or pass --force.",
                    running.join(" and "),
                    if running.len() == 1 { "is" } else { "are" },
                    self.target.display()
                );
            }
        }
        let desired = self.desired()?;
        let merged = match self.current()? {
            None => desired.clone(),
            Some(mut current) => {
                merge(&mut current, &desired);
                current
            }
        };
        if self.target.exists() {
            let bak = self.target.with_extension("json.tatu-bak");
            std::fs::copy(&self.target, &bak)
                .with_context(|| format!("backup to {} failed", bak.display()))?;
        }
        fsutil::atomic_write(&self.target, &serde_json::to_vec_pretty(&merged)?)?;
        // Post-check: op:// references must land as references, never as
        // resolved values — a resolved token in the target file is a
        // secret persisted on disk; roll the backup back and fail.
        let written = self.current()?.context("re-read after write failed")?;
        let unpreserved = crate::secrets::refs_preserved(&desired, &written);
        if !unpreserved.is_empty() {
            let bak = self.target.with_extension("json.tatu-bak");
            let _ = std::fs::copy(&bak, &self.target);
            bail!(
                "op:// references were not preserved at {} — restored {} from backup; refusing to persist resolved secrets",
                unpreserved.join(", "),
                self.target.display()
            );
        }
        Ok(())
    }

    fn remove(
        &self,
        opts: &crate::provider::RemoveOptions,
    ) -> Result<crate::provider::RemoveOutcome> {
        use crate::provider::RemoveOutcome;
        let desired = self.desired()?;
        let Some(mut current) = self.current()? else {
            return Ok(RemoveOutcome::Missing("target absent".into()));
        };
        // Remove only merged values that still match what was shipped;
        // dev-modified values stay (the additive-only contract, mirrored).
        let mut removed_paths = Vec::new();
        deep_remove(&mut current, &desired, "", &mut removed_paths);
        if removed_paths.is_empty() {
            return Ok(RemoveOutcome::Missing(
                "no merged values found unchanged".into(),
            ));
        }
        let plan = format!(
            "remove {} merged value(s) from {}{}",
            removed_paths.len(),
            self.target.display(),
            if removed_paths.len() > 5 {
                format!(" (+{} more)", removed_paths.len() - 5)
            } else {
                String::new()
            }
        );
        if !opts.execute {
            return Ok(RemoveOutcome::Removed(plan));
        }
        if self.target.exists() {
            let bak = self.target.with_extension("json.tatu-bak");
            std::fs::copy(&self.target, &bak)
                .with_context(|| format!("backup to {} failed", bak.display()))?;
        }
        fsutil::atomic_write(&self.target, &serde_json::to_vec_pretty(&current)?)?;
        Ok(RemoveOutcome::Removed(plan))
    }
}

/// Remove from `target` every key in `desired` whose value still matches
/// what was shipped; dev-modified values and foreign keys stay. An
/// untouched subtree is removed whole; a modified one loses only the
/// leaves that still match. Returns the removed dot-paths.
fn deep_remove(target: &mut Value, desired: &Value, prefix: &str, out: &mut Vec<String>) {
    let (Value::Object(d), Value::Object(t)) = (desired, target) else {
        return;
    };
    for (k, dv) in d {
        let p = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match t.get(k) {
            // untouched subtree: remove it whole
            Some(av) if av == dv => {
                t.remove(k);
                out.push(p);
            }
            // diverged subtree: strip only the leaves that still match
            Some(Value::Object(_)) if matches!(dv, Value::Object(_)) => {
                if let Some(tv @ Value::Object(_)) = t.get_mut(k) {
                    deep_remove(tv, dv, &p, out);
                }
            }
            _ => {}
        }
    }
}
