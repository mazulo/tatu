//! The declarative manifest (`tatu.toml`).
//!
//! Every step has a mandatory `id` (stable key for overlays, prune and the
//! journal) and a typed provider. `schema_version` gates the format so an old
//! binary fails loudly on a newer manifest instead of mis-parsing it.

use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: i64,
    /// TOML: `[[step]]` (singular, one array-of-tables entry per step).
    #[serde(rename = "step")]
    #[serde(default)]
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Step {
    pub id: String,
    pub group: String,
    #[serde(default)]
    pub after: Vec<String>,
    #[serde(flatten)]
    pub provider: Provider,
}

/// How the `file` provider writes its target.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileMode {
    #[default]
    Block,
    Whole,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum Provider {
    BrewTap {
        name: String,
    },
    BrewPkg {
        name: String,
        #[serde(default)]
        upgrade: bool,
    },
    Cask {
        name: String,
    },
    Cmd {
        run: String,
        check: String,
        #[serde(default)]
        files: Vec<String>,
    },
    ClaudeMarketplace {
        /// GitHub repo of the marketplace, `owner/repo` or a full URL.
        repo: String,
        /// Optional expected marketplace name; when set, a registration under
        /// that name pointing at a different repo is reported as drift.
        #[serde(default)]
        name: Option<String>,
    },
    ClaudePlugin {
        plugin: String,
        marketplace: String,
        #[serde(default = "default_true")]
        enable: bool,
    },
    JsonMerge {
        /// Target file (supports `~`).
        target: String,
        /// Source JSON object, relative to the manifest's directory.
        source: String,
    },
    File {
        source: String,
        target: String,
        #[serde(default)]
        mode: FileMode,
        #[serde(default)]
        force: bool,
    },
    GitRepo {
        url: String,
        /// Destination path (supports `~`).
        path: String,
    },
}

fn default_true() -> bool {
    true
}

impl Provider {
    pub fn kind(&self) -> &'static str {
        match self {
            Provider::BrewTap { .. } => "brew_tap",
            Provider::BrewPkg { .. } => "brew_pkg",
            Provider::Cask { .. } => "cask",
            Provider::Cmd { .. } => "cmd",
            Provider::ClaudeMarketplace { .. } => "claude_marketplace",
            Provider::ClaudePlugin { .. } => "claude_plugin",
            Provider::JsonMerge { .. } => "json_merge",
            Provider::File { .. } => "file",
            Provider::GitRepo { .. } => "git_repo",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("manifest not found: {0}")]
    NotFound(PathBuf),
    #[error("cannot parse manifest {path}: {msg}")]
    Parse { path: PathBuf, msg: String },
    #[error("unsupported schema_version {found}; this tatu supports {supported}")]
    Schema { found: i64, supported: i64 },
    #[error("duplicate step id {0:?}")]
    DuplicateId(String),
    #[error("step {0:?} depends on unknown step {1:?}")]
    UnknownDep(String, String),
    #[error("dependency cycle involving {0:?}")]
    Cycle(String),
}

impl Manifest {
    pub fn load(path: &Path) -> Result<Manifest, ManifestError> {
        let text = std::fs::read_to_string(path)
            .map_err(|_| ManifestError::NotFound(path.to_path_buf()))?;
        let m: Manifest = toml::from_str(&text).map_err(|e| ManifestError::Parse {
            path: path.to_path_buf(),
            msg: e.to_string(),
        })?;
        if m.schema_version != SCHEMA_VERSION {
            return Err(ManifestError::Schema {
                found: m.schema_version,
                supported: SCHEMA_VERSION,
            });
        }
        m.validate()?;
        Ok(m)
    }

    pub fn validate(&self) -> Result<(), ManifestError> {
        let mut ids: HashSet<&str> = HashSet::new();
        for s in &self.steps {
            if !ids.insert(s.id.as_str()) {
                return Err(ManifestError::DuplicateId(s.id.clone()));
            }
        }
        for s in &self.steps {
            for d in &s.after {
                if !ids.contains(d.as_str()) {
                    return Err(ManifestError::UnknownDep(s.id.clone(), d.clone()));
                }
            }
        }
        Ok(())
    }
}
