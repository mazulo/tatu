//! The journal: a local cache of step outcomes, keyed by step id.
//!
//! Only non-convergent steps (cmd) consult it. Convergence of the machine
//! always comes from provider `check`s; the journal only decides whether a cmd
//! step must re-run: a recorded failure always re-runs, and a recorded ok with
//! the same input hash lets a step with an unreliable check rest.
//!
//! The input hash covers the run command, the check command AND the content of
//! referenced files — editing the underlying script re-triggers the step even
//! when the manifest line is unchanged.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EntryStatus {
    Ok,
    Failed,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Entry {
    pub input_hash: String,
    pub status: EntryStatus,
    pub ts: u64,
}

pub struct Journal {
    path: PathBuf,
    entries: BTreeMap<String, Entry>,
}

pub fn default_state_dir() -> PathBuf {
    std::env::var("TATU_STATE_DIR")
        .ok()
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
                .join(".local/state/tatu")
        })
}

pub fn default_path() -> PathBuf {
    default_state_dir().join("state.json")
}

impl Journal {
    /// Missing or corrupt state files load as an empty journal: the cache is
    /// disposable and convergence is rebuilt from provider checks.
    pub fn load(path: &Path) -> Journal {
        let entries = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<BTreeMap<String, Entry>>(&s).ok())
            .unwrap_or_default();
        Journal {
            path: path.to_path_buf(),
            entries,
        }
    }

    pub fn entries_count(&self) -> usize {
        self.entries.len()
    }

    pub fn is_ok(&self, id: &str, hash: &str) -> bool {
        self.entries
            .get(id)
            .is_some_and(|e| e.status == EntryStatus::Ok && e.input_hash == hash)
    }

    /// A step whose last recorded outcome was a failure always re-runs.
    pub fn failed(&self, id: &str) -> bool {
        self.entries
            .get(id)
            .is_some_and(|e| e.status == EntryStatus::Failed)
    }

    pub fn record(&mut self, id: &str, hash: &str, ok: bool) -> Result<()> {
        self.entries.insert(
            id.to_string(),
            Entry {
                input_hash: hash.to_string(),
                status: if ok {
                    EntryStatus::Ok
                } else {
                    EntryStatus::Failed
                },
                ts: now_epoch(),
            },
        );
        self.flush()
    }

    fn flush(&self) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.entries)?)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn input_hash(run: &str, check: &str, files: &[String]) -> String {
    let mut h = Sha256::new();
    h.update(run.as_bytes());
    h.update([0u8]);
    h.update(check.as_bytes());
    h.update([0u8]);
    for f in files {
        match std::fs::read_to_string(expand_home(f)) {
            Ok(content) => h.update(content.as_bytes()),
            Err(_) => h.update(b"<unreadable>"),
        }
        h.update([0u8]);
    }
    format!("{:x}", h.finalize())
}

pub fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rest),
        None => PathBuf::from(p),
    }
}
