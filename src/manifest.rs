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
    /// Overlay layers only: ids of accumulated steps to drop before this
    /// layer's own steps merge in.
    #[serde(default)]
    pub remove: Vec<String>,
    /// `[coverage]` — waivers for `doctor --coverage`, base manifest only.
    #[serde(default)]
    pub coverage: Option<CoverageCfg>,
}

/// The `[coverage]` manifest section.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageCfg {
    /// Catalog keys (docs/surfaces.md) this manifest deliberately does not
    /// cover; `doctor --coverage` reports them as waived, not missing.
    /// Unknown keys are an error — typos must not pass silently.
    #[serde(default)]
    pub waive: Vec<String>,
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
    Dir {
        /// Source directory, relative to the manifest's directory.
        source: String,
        /// Destination directory (supports `~`).
        target: String,
    },
    Cron {
        /// Full crontab lines (`schedule command...`) managed inside the
        /// marked tatu block.
        #[serde(default)]
        entries: Vec<String>,
    },
    Launchd {
        /// launchd job label (matches the plist filename and its Label key).
        label: String,
        /// Source plist, relative to the manifest's directory. `$HOME` is
        /// expanded at apply time — plists do not expand `~`.
        source: String,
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
            Provider::Dir { .. } => "dir",
            Provider::Cron { .. } => "cron",
            Provider::Launchd { .. } => "launchd",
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
    #[error("{overlay}: remove of unknown step id {id}")]
    UnknownRemove { overlay: String, id: String },
    #[error("overlay {overlay} has schema_version {found}, base has {base}")]
    OverlaySchema {
        overlay: PathBuf,
        found: i64,
        base: i64,
    },
    #[error("{overlay}: [coverage] belongs to the base manifest only")]
    OverlayCoverage { overlay: String },
}

/// What one overlay layer did to the accumulated manifest.
#[derive(Debug)]
pub struct LayerReport {
    pub name: String,
    pub added: usize,
    pub replaced: usize,
    pub removed: usize,
}

/// Layer loading summary for the CLI's layer line.
#[derive(Debug)]
pub struct LayersSummary {
    pub base: String,
    pub base_steps: usize,
    pub layers: Vec<LayerReport>,
}

impl Manifest {
    /// Load the base manifest and fold overlay layers on top of it.
    ///
    /// Layer semantics (the M3 core), applied per overlay in order: first
    /// drop the accumulated steps listed in `remove`; then steps whose `id`
    /// already exists REPLACE the accumulated step, and new ids are
    /// appended. Every layer must match the base's schema_version, and the
    /// merged manifest is validated (unique ids, known deps) before use.
    pub fn load_layers(
        base: &Path,
        overlays: &[PathBuf],
    ) -> Result<(Manifest, LayersSummary), ManifestError> {
        let mut merged = Self::parse_raw(base)?;
        if merged.schema_version != SCHEMA_VERSION {
            return Err(ManifestError::Schema {
                found: merged.schema_version,
                supported: SCHEMA_VERSION,
            });
        }
        merged.validate()?;
        let mut summary = LayersSummary {
            base: base
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| base.to_string_lossy().into_owned()),
            base_steps: merged.steps.len(),
            layers: Vec::new(),
        };
        let mut reports = Vec::new();
        for overlay in overlays {
            let layer = Self::parse_raw(overlay)?;
            if layer.schema_version != merged.schema_version {
                return Err(ManifestError::OverlaySchema {
                    overlay: overlay.to_path_buf(),
                    found: layer.schema_version,
                    base: merged.schema_version,
                });
            }
            if layer.coverage.is_some() {
                return Err(ManifestError::OverlayCoverage {
                    overlay: overlay
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| overlay.to_string_lossy().into_owned()),
                });
            }
            let name = overlay
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| overlay.to_string_lossy().into_owned());
            let mut report = LayerReport {
                name,
                added: 0,
                replaced: 0,
                removed: 0,
            };
            // A layer shadowing its own steps is an author error — without
            // this, the second same-id step would silently replace the first.
            let mut layer_ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
            for s in &layer.steps {
                if !layer_ids.insert(s.id.as_str()) {
                    return Err(ManifestError::DuplicateId(s.id.clone()));
                }
            }
            if !layer.remove.is_empty() {
                let known: std::collections::HashSet<&str> =
                    merged.steps.iter().map(|s| s.id.as_str()).collect();
                for id in &layer.remove {
                    if !known.contains(id.as_str()) {
                        return Err(ManifestError::UnknownRemove {
                            overlay: report.name.clone(),
                            id: id.clone(),
                        });
                    }
                }
                let drop: std::collections::HashSet<&str> =
                    layer.remove.iter().map(|s| s.as_str()).collect();
                let before = merged.steps.len();
                merged.steps.retain(|s| !drop.contains(s.id.as_str()));
                report.removed = before - merged.steps.len();
            }
            for step in layer.steps {
                match merged.steps.iter().position(|x| x.id == step.id) {
                    Some(i) => {
                        merged.steps[i] = step;
                        report.replaced += 1;
                    }
                    None => {
                        merged.steps.push(step);
                        report.added += 1;
                    }
                }
            }
            if report.added > 0 || report.replaced > 0 || report.removed > 0 {
                reports.push(report);
            }
        }
        merged.validate()?;
        summary.layers = reports;
        Ok((merged, summary))
    }
}

impl Manifest {
    pub fn load(path: &Path) -> Result<Manifest, ManifestError> {
        let m = Self::parse_raw(path)?;
        if m.schema_version != SCHEMA_VERSION {
            return Err(ManifestError::Schema {
                found: m.schema_version,
                supported: SCHEMA_VERSION,
            });
        }
        m.validate()?;
        Ok(m)
    }

    /// Read and parse a manifest file without the schema-version gate or
    /// cross-step validation — layers are validated after merging, because
    /// an overlay may depend on base steps.
    fn parse_raw(path: &Path) -> Result<Manifest, ManifestError> {
        let text = std::fs::read_to_string(path)
            .map_err(|_| ManifestError::NotFound(path.to_path_buf()))?;
        toml::from_str(&text).map_err(|e| ManifestError::Parse {
            path: path.to_path_buf(),
            msg: e.to_string(),
        })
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
