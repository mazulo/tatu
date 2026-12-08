//! The checked-in surface catalog (docs/surfaces.md) and the rules that
//! decide whether a manifest covers a catalog surface. The catalog — not
//! init's collector — defines what covered means: a surface is covered only
//! when a step with a convergent provider targets its path.

use crate::journal::expand_home;
use crate::manifest::{FileMode, Manifest, Provider, Step};

/// The catalog, embedded at compile time so an installed binary reports
/// against the exact catalog it was built from.
pub const CATALOG_MD: &str = include_str!("../docs/surfaces.md");

/// Provider kinds as `Provider::kind` returns them; tests validate
/// `SurfaceSpec` against this list.
pub const PROVIDER_KINDS: &[&str] = &[
    "brew_tap",
    "brew_pkg",
    "cask",
    "cmd",
    "claude_marketplace",
    "claude_plugin",
    "json_merge",
    "file",
    "git_repo",
    "dir",
    "cron",
    "launchd",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Covered: init collects it and a convergent provider must target it.
    Covered,
    /// Planned: an owner decision, not a gap.
    Planned,
    /// Deliberately excluded: machine state, credentials or third-party.
    Excluded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    pub section: String,
    pub key: String,
    pub surface: String,
    pub status: Status,
}

#[derive(Debug, thiserror::Error)]
pub enum CoverageError {
    #[error("surfaces.md row is malformed (key, cells or pipes): {row}")]
    BadKey { row: String },
    #[error("surfaces.md row {key} has no status marker: {status}")]
    BadStatus { key: String, status: String },
    #[error("covered surface {key} has no SurfaceSpec in SPECS")]
    NoSpec { key: String },
}

/// Parse the catalog tables out of a surfaces markdown document. Rows are
/// `| key | surface | status | mechanism |` — exactly five cells; header and
/// separator rows are skipped, every other malformed row is an error, never
/// a silent drop.
pub fn parse_catalog(md: &str) -> Result<Vec<CatalogEntry>, CoverageError> {
    let mut out = Vec::new();
    let mut section = String::new();
    for line in md.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            section = h.trim().to_string();
            continue;
        }
        let Some(row) = line.strip_prefix('|') else {
            continue;
        };
        let cells: Vec<&str> = row.split('|').map(str::trim).collect();
        let key = cells.first().copied().unwrap_or("").trim_matches('`');
        // header row and separator rows (including :---: alignment)
        if key.eq_ignore_ascii_case("key")
            || (!key.is_empty() && key.chars().all(|c| matches!(c, '-' | ':')))
        {
            continue;
        }
        // exactly five cells: key, surface, status, mechanism, empty tail
        if cells.len() != 5
            || key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-'))
        {
            return Err(CoverageError::BadKey {
                row: line.to_string(),
            });
        }
        let status = if cells[2].starts_with("✅") {
            Status::Covered
        } else if cells[2].starts_with("🔜") {
            Status::Planned
        } else if cells[2].starts_with("🚫") {
            Status::Excluded
        } else {
            return Err(CoverageError::BadStatus {
                key: key.to_string(),
                status: cells[2].to_string(),
            });
        };
        out.push(CatalogEntry {
            section: section.clone(),
            key: key.to_string(),
            surface: cells[1].to_string(),
            status,
        });
    }
    Ok(out)
}

pub fn catalog() -> Result<Vec<CatalogEntry>, CoverageError> {
    parse_catalog(CATALOG_MD)
}

/// How a covered surface counts as covered in a manifest: the manifest
/// must hold a step with one of these convergent provider kinds whose
/// target matches one of these paths. A target ending in `/` is a
/// directory prefix, otherwise an exact file path. Empty `targets` means
/// the provider kind alone is the contract (brew, cron, plugins).
pub struct SurfaceSpec {
    pub key: &'static str,
    /// True when the surface lives on the filesystem: the coverage test
    /// must ship a fixture item and a collector proof for it.
    pub filesystem: bool,
    pub targets: &'static [&'static str],
    pub providers: &'static [&'static str],
    /// True when a managed-block file step counts for this surface; file
    /// steps in block mode do not replicate a whole surface by default.
    pub allow_block: bool,
}

pub const SPECS: &[SurfaceSpec] = &[
    SurfaceSpec {
        key: "cursor.rules",
        filesystem: true,
        targets: &["~/.cursor/rules/"],
        providers: &["file"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "cursor.commands",
        filesystem: true,
        targets: &["~/.cursor/commands/"],
        providers: &["file"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "cursor.skills",
        filesystem: true,
        targets: &["~/.cursor/skills/"],
        providers: &["dir", "git_repo"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "cursor.hooks-json",
        filesystem: true,
        targets: &["~/.cursor/hooks.json"],
        providers: &["json_merge"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "cursor.hook-scripts",
        filesystem: true,
        targets: &["~/.cursor/hooks/"],
        providers: &["file"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "cursor.mcp",
        filesystem: true,
        targets: &["~/.cursor/mcp.json"],
        providers: &["json_merge"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "claude.commands",
        filesystem: true,
        targets: &["~/.claude/commands/"],
        providers: &["file"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "claude.skills",
        filesystem: true,
        targets: &["~/.claude/skills/"],
        providers: &["dir", "git_repo"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "claude.hook-scripts",
        filesystem: true,
        targets: &["~/.claude/hooks/"],
        providers: &["file"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "claude.settings-hooks",
        filesystem: true,
        targets: &["~/.claude/settings.json"],
        providers: &["json_merge"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "claude.mcp",
        filesystem: true,
        targets: &["~/.claude.json"],
        providers: &["json_merge"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "claude.plugins",
        filesystem: false,
        targets: &[],
        providers: &["claude_plugin", "claude_marketplace"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "claude.agents",
        filesystem: true,
        targets: &["~/.claude/agents/"],
        providers: &["file"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "claude.md",
        filesystem: true,
        targets: &["~/.claude/CLAUDE.md", "~/.claude/instructions/"],
        providers: &["file"],
        // CLAUDE.md ships managed-block-friendly content and the
        // instructions are whole files; either mode counts
        allow_block: true,
    },
    SurfaceSpec {
        key: "claude.crontab",
        filesystem: false,
        targets: &[],
        providers: &["cron"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "claude.launchd",
        filesystem: true,
        targets: &["~/Library/LaunchAgents/"],
        providers: &["launchd"],
        allow_block: false,
    },
    SurfaceSpec {
        key: "cross.brew",
        filesystem: false,
        targets: &[],
        providers: &["brew_tap", "brew_pkg", "cask"],
        allow_block: false,
    },
];

pub fn spec(key: &str) -> Option<&'static SurfaceSpec> {
    SPECS.iter().find(|s| s.key == key)
}

/// Does this step cover `spec`? A step covers a surface when its provider
/// kind is convergent for that surface and its target path matches. `cmd`
/// never counts: it targets nothing.
pub fn step_covers(step: &Step, spec: &SurfaceSpec) -> bool {
    if matches!(step.provider, Provider::Cmd { .. }) {
        return false;
    }
    let kind = step.provider.kind();
    if !spec.providers.contains(&kind) {
        return false;
    }
    // brew, claude plugins, cron: the provider kind alone is the contract
    if spec.targets.is_empty() {
        return true;
    }
    spec.targets
        .iter()
        .any(|t| step_covers_target(step, spec, t))
}

/// Does this step cover one specific target path of a spec? Checks the
/// provider kind too: report() calls this per target without going
/// through step_covers.
fn step_covers_target(step: &Step, spec: &SurfaceSpec, target: &str) -> bool {
    if matches!(step.provider, Provider::Cmd { .. }) {
        return false;
    }
    if !spec.providers.contains(&step.provider.kind()) {
        return false;
    }
    let derived;
    let (path, mode_ok) = match &step.provider {
        Provider::File {
            target: t, mode, ..
        } => (
            Some(t.as_str()),
            // a managed-block insert does not replicate a whole surface
            matches!(mode, FileMode::Whole) || spec.allow_block,
        ),
        Provider::Dir { target: t, .. } | Provider::JsonMerge { target: t, .. } => {
            (Some(t.as_str()), true)
        }
        Provider::GitRepo { path: p, .. } => (Some(p.as_str()), true),
        Provider::Launchd { label, .. } => {
            derived = format!("~/Library/LaunchAgents/{label}.plist");
            (Some(derived.as_str()), true)
        }
        _ => (None, false),
    };
    match path {
        Some(p) if mode_ok => same_path(p, target),
        _ => false,
    }
}

/// Compare a step target against a spec target; both may be `~`-rooted or
/// absolute. Directory specs end in `/` and match by path prefix.
fn same_path(target: &str, spec_target: &str) -> bool {
    let t = expand_home(target);
    match spec_target.strip_suffix('/') {
        Some(prefix) => t.starts_with(expand_home(prefix)),
        None => t == expand_home(spec_target),
    }
}

/// One report row per covered catalog surface.
#[derive(Debug, Clone)]
pub struct CoverageRow {
    pub entry: CatalogEntry,
    pub covered: bool,
    pub covering: Vec<String>,
}

/// Coverage report: a surface is covered when EVERY spec target has at
/// least one convergent step on it (specs with no targets need one step of
/// the right kind). `covering` lists the union of the step ids.
pub fn report(manifest: &Manifest) -> Result<Vec<CoverageRow>, CoverageError> {
    let entries = catalog()?;
    let mut out = Vec::new();
    for entry in entries {
        if entry.status != Status::Covered {
            continue;
        }
        let Some(s) = spec(&entry.key) else {
            return Err(CoverageError::NoSpec {
                key: entry.key.clone(),
            });
        };
        let mut covering: Vec<String> = Vec::new();
        let covered = if s.targets.is_empty() {
            for st in &manifest.steps {
                if step_covers(st, s) {
                    covering.push(st.id.clone());
                }
            }
            !covering.is_empty()
        } else {
            let mut all = true;
            for t in s.targets {
                let ids: Vec<String> = manifest
                    .steps
                    .iter()
                    .filter(|st| step_covers_target(st, s, t))
                    .map(|st| st.id.clone())
                    .collect();
                if ids.is_empty() {
                    all = false;
                }
                covering.extend(ids);
            }
            covering.sort();
            covering.dedup();
            all
        };
        out.push(CoverageRow {
            entry,
            covered,
            covering,
        });
    }
    Ok(out)
}
