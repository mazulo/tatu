//! Claude Code plugin/marketplace providers.
//!
//! Checks read plain JSON (no subprocess) — the on-disk state model was
//! verified empirically (docs/spikes/0001-claude-plugin-cli.md):
//!
//! - `~/.claude/settings.json` → `extraKnownMarketplaces`:
//!   `{ "<name>": { "source": { "source": "github", "repo": "owner/repo" } } }`
//! - `~/.claude/settings.json` → `enabledPlugins`:
//!   `{ "plugin@marketplace": bool }`
//! - `~/.claude/plugins/installed_plugins.json` →
//!   `plugins["plugin@marketplace"][0]` = `{ installPath, version, ... }`
//!
//! Apply shells to the `claude` CLI, which is idempotent and works on a
//! machine with no login and no interactive session. Paths are injectable
//! (TATU_CLAUDE_DIR) so tests run against fixtures, never the real ~/.claude.

use crate::exec;
use crate::journal::expand_home;
use crate::provider::{CheckStatus, Provider};
use crate::report;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct ClaudePaths {
    pub settings: PathBuf,
    pub installed: PathBuf,
}

impl ClaudePaths {
    pub fn from_env() -> Self {
        let base = std::env::var("TATU_CLAUDE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| expand_home("~/.claude"));
        ClaudePaths {
            settings: base.join("settings.json"),
            installed: base.join("plugins/installed_plugins.json"),
        }
    }
}

fn read_json(path: &Path) -> Result<Option<Value>> {
    match std::fs::read_to_string(path) {
        Ok(s) => {
            Ok(Some(serde_json::from_str(&s).with_context(|| {
                format!("{} is not valid JSON", path.display())
            })?))
        }
        Err(_) if !path.exists() => Ok(None),
        Err(e) => bail!("cannot read {}: {e}", path.display()),
    }
}

fn json_str_at<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(|v| v.as_str())
}

#[derive(Debug)]
pub struct ClaudeMarketplace {
    pub repo: String,
    /// Optional: the marketplace name the repo is expected to register as.
    pub name: Option<String>,
    pub paths: ClaudePaths,
    pub claude_bin: String,
}

impl ClaudeMarketplace {
    pub fn new(repo: String, name: Option<String>) -> Self {
        Self {
            repo,
            name,
            paths: ClaudePaths::from_env(),
            claude_bin: exec::resolve("claude"),
        }
    }
}

impl Provider for ClaudeMarketplace {
    fn kind(&self) -> &'static str {
        "claude_marketplace"
    }

    fn describe(&self) -> String {
        format!("claude marketplace {}", self.repo)
    }

    fn check(&self) -> Result<CheckStatus> {
        let Some(settings) = read_json(&self.paths.settings)? else {
            return Ok(CheckStatus::Missing);
        };
        let Some(ekm) = settings
            .get("extraKnownMarketplaces")
            .and_then(|v| v.as_object())
        else {
            return Ok(CheckStatus::Missing);
        };
        if let Some(want) = &self.name
            && let Some(entry) = ekm.get(want)
        {
            let repo = json_str_at(entry, "/source/repo");
            return Ok(if repo == Some(self.repo.as_str()) {
                CheckStatus::Ok
            } else {
                CheckStatus::Drift(vec![format!(
                    "marketplace {want:?} is registered from {repo:?}, wanted {:?}",
                    self.repo
                )])
            });
        }
        let by_repo = ekm
            .values()
            .any(|e| json_str_at(e, "/source/repo") == Some(self.repo.as_str()));
        Ok(if by_repo {
            CheckStatus::Ok
        } else {
            CheckStatus::Missing
        })
    }

    fn apply(&self, _status: &CheckStatus) -> Result<()> {
        let out = exec::run_bin(
            &self.claude_bin,
            &["plugin", "marketplace", "add", &self.repo],
            Duration::from_secs(300),
        )?;
        if !out.success() {
            bail!(
                "claude plugin marketplace add failed: {}",
                report::stderr_tail(&out.stderr, 400)
            );
        }
        Ok(())
    }

    fn remove(
        &self,
        _opts: &crate::provider::RemoveOptions,
    ) -> Result<crate::provider::RemoveOutcome> {
        Ok(crate::provider::RemoveOutcome::Left(
            "marketplace registration left; remove manually with `claude plugin marketplace remove`"
                .to_string(),
        ))
    }
}

#[derive(Debug)]
pub struct ClaudePlugin {
    pub plugin: String,
    pub marketplace: String,
    pub enable: bool,
    pub paths: ClaudePaths,
    pub claude_bin: String,
}

impl ClaudePlugin {
    pub fn new(plugin: String, marketplace: String, enable: bool) -> Self {
        Self {
            plugin,
            marketplace,
            enable,
            paths: ClaudePaths::from_env(),
            claude_bin: exec::resolve("claude"),
        }
    }

    pub fn id(&self) -> String {
        format!("{}@{}", self.plugin, self.marketplace)
    }
}

impl Provider for ClaudePlugin {
    fn kind(&self) -> &'static str {
        "claude_plugin"
    }

    fn describe(&self) -> String {
        let state = if self.enable { "enabled" } else { "disabled" };
        format!("claude plugin {} ({})", self.id(), state)
    }

    fn check(&self) -> Result<CheckStatus> {
        let id = self.id();
        let Some(installed) = read_json(&self.paths.installed)? else {
            return Ok(CheckStatus::Missing);
        };
        let Some(entries) = installed
            .pointer("/plugins")
            .and_then(|p| p.as_object())
            .and_then(|p| p.get(&id))
        else {
            return Ok(CheckStatus::Missing);
        };
        // Payload integrity: registry row present does not mean the plugin
        // directory exists (adversarial-review finding) — check the disk.
        let install_path = entries
            .as_array()
            .and_then(|a| a.first())
            .and_then(|e| e.get("installPath"))
            .and_then(|p| p.as_str());
        match install_path {
            Some(p) if Path::new(p).is_dir() => {}
            _ => {
                return Ok(CheckStatus::Drift(vec![
                    "registered in installed_plugins.json but payload directory is missing; re-install repairs it".to_string(),
                ]))
            }
        }
        let settings = read_json(&self.paths.settings)?;
        let enabled = settings
            .as_ref()
            .and_then(|s| s.pointer("/enabledPlugins"))
            .and_then(|e| e.get(&id))
            .and_then(|v| v.as_bool());
        match enabled {
            Some(v) if v == self.enable => Ok(CheckStatus::Ok),
            Some(v) => Ok(CheckStatus::Drift(vec![format!(
                "enabledPlugins says {v}, wanted {}",
                self.enable
            )])),
            None => Ok(CheckStatus::Drift(vec![format!(
                "no enabledPlugins entry (wanted {})",
                self.enable
            )])),
        }
    }

    fn apply(&self, _status: &CheckStatus) -> Result<()> {
        let id = self.id();
        let out = exec::run_bin(
            &self.claude_bin,
            &["plugin", "install", &id],
            Duration::from_secs(600),
        )?;
        if !out.success() {
            bail!(
                "claude plugin install {id} failed: {}",
                report::stderr_tail(&out.stderr, 400)
            );
        }
        // Converge the enable flag through the CLI — never hand-write
        // settings.json (Claude Code owns that file and rewrites it).
        let settings = read_json(&self.paths.settings)?;
        let enabled = settings
            .as_ref()
            .and_then(|s| s.pointer("/enabledPlugins"))
            .and_then(|e| e.get(&id))
            .and_then(|v| v.as_bool());
        if enabled != Some(self.enable) {
            let sub = if self.enable { "enable" } else { "disable" };
            let out = exec::run_bin(
                &self.claude_bin,
                &["plugin", sub, &id],
                Duration::from_secs(60),
            )?;
            if !out.success() {
                bail!(
                    "claude plugin {sub} {id} failed: {}",
                    report::stderr_tail(&out.stderr, 400)
                );
            }
        }
        Ok(())
    }

    fn update(&self, dry_run: bool) -> Result<crate::provider::UpdateOutcome> {
        use crate::provider::UpdateOutcome;
        // only update healthy installs: missing or broken plugins are
        // apply's job (the CLI update cannot repair a missing payload)
        if !matches!(self.check()?, CheckStatus::Ok) {
            return Ok(UpdateOutcome::NotUpdatable);
        }
        let id = self.id();
        if dry_run {
            return Ok(UpdateOutcome::Updated(format!("claude plugin update {id}")));
        }
        let out = exec::run_bin(
            &self.claude_bin,
            &["plugin", "update", &id],
            Duration::from_secs(600),
        )?;
        if !out.success() {
            bail!(
                "claude plugin update {id} failed: {}",
                report::stderr_tail(&out.stderr, 400)
            );
        }
        Ok(UpdateOutcome::Updated(format!("claude plugin update {id}")))
    }

    fn remove(
        &self,
        _opts: &crate::provider::RemoveOptions,
    ) -> Result<crate::provider::RemoveOutcome> {
        let id = self.id();
        Ok(crate::provider::RemoveOutcome::Left(format!(
            "plugin left installed; remove manually with `claude plugin uninstall {id}`"
        )))
    }
}
