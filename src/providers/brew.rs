//! Homebrew providers: taps, formulae, casks.
//!
//! `brew` is resolved through `exec::resolve` (TATU_BREW_BIN override) so
//! tests can point at a fake brew. Checks compare real state, apply converges
//! Missing via `install` and Drift (outdated with upgrade policy) via
//! `upgrade`.

use crate::exec::{self, DEFAULT_TIMEOUT_SECS};
use crate::provider::{CheckStatus, Provider};
use crate::report;
use anyhow::{Result, bail};
use std::time::Duration;

fn brew_timeout() -> Duration {
    Duration::from_secs(DEFAULT_TIMEOUT_SECS)
}

fn list_taps() -> Result<Vec<String>> {
    let out = exec::run("brew", &["tap"], Duration::from_secs(60))?;
    if !out.success() {
        bail!("`brew tap` failed: {}", out.stderr.trim());
    }
    Ok(out
        .stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

#[derive(Debug)]
pub struct BrewTap {
    pub name: String,
}

impl Provider for BrewTap {
    fn kind(&self) -> &'static str {
        "brew_tap"
    }

    fn describe(&self) -> String {
        format!("tap {}", self.name)
    }

    fn check(&self) -> Result<CheckStatus> {
        Ok(if list_taps()?.iter().any(|t| t == &self.name) {
            CheckStatus::Ok
        } else {
            CheckStatus::Missing
        })
    }

    fn apply(&self, _status: &CheckStatus) -> Result<()> {
        let out = exec::run("brew", &["tap", &self.name], brew_timeout())?;
        if !out.success() {
            bail!(
                "`brew tap {}` failed: {}",
                self.name,
                report::stderr_tail(&out.stderr, 400)
            );
        }
        Ok(())
    }

    fn remove(
        &self,
        opts: &crate::provider::RemoveOptions,
    ) -> Result<crate::provider::RemoveOutcome> {
        use crate::provider::RemoveOutcome;
        if !opts.packages {
            return Ok(RemoveOutcome::Left(
                "tap left in place (pass --packages to untap)".to_string(),
            ));
        }
        if !list_taps()?.iter().any(|t| t == &self.name) {
            return Ok(RemoveOutcome::Missing("not tapped".into()));
        }
        let plan = format!("brew untap {}", self.name);
        if !opts.execute {
            return Ok(RemoveOutcome::Removed(plan));
        }
        let out = exec::run("brew", &["untap", &self.name], brew_timeout())?;
        if !out.success() {
            bail!(
                "`brew untap {}` failed: {}",
                self.name,
                report::stderr_tail(&out.stderr, 400)
            );
        }
        Ok(RemoveOutcome::Removed(plan))
    }
}

/// Per-kind installed-name cache: ONE `brew list -1` subprocess serves every
/// brew step in the run. Per-name `brew list <name>` enumerates every
/// installed FILE (minutes for formulae like go/ffmpeg) — never use it to
/// test presence.
fn installed(kind: &str, name: &str) -> Result<bool> {
    use std::sync::OnceLock;
    static FORMULAE: OnceLock<Result<Vec<String>>> = OnceLock::new();
    static CASKS: OnceLock<Result<Vec<String>>> = OnceLock::new();
    let names = match kind {
        "--formula" => &FORMULAE,
        "--cask" => &CASKS,
        _ => unreachable!("kind must be --formula or --cask"),
    };
    names
        .get_or_init(|| list_names(kind))
        .as_ref()
        .map(|v| {
            // Tap-qualified names ("derailed/k9s/k9s") appear in `brew list
            // -1` under their base name only.
            let base = name.rsplit('/').next().unwrap_or(name);
            v.iter().any(|n| n == name || n == base)
        })
        .map_err(|e| anyhow::anyhow!("{e:#}"))
}

fn list_names(kind: &str) -> Result<Vec<String>> {
    let out = exec::run("brew", &["list", kind, "-1"], Duration::from_secs(120))?;
    if !out.success() {
        bail!("`brew list {} -1` failed: {}", kind, out.stderr.trim());
    }
    Ok(out
        .stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

fn outdated(name: &str) -> Result<bool> {
    let out = exec::run("brew", &["outdated", name], Duration::from_secs(300))?;
    Ok(out.success() && !out.stdout.trim().is_empty())
}

#[derive(Debug)]
pub struct BrewPkg {
    pub name: String,
    pub upgrade: bool,
}

impl Provider for BrewPkg {
    fn kind(&self) -> &'static str {
        "brew_pkg"
    }

    fn describe(&self) -> String {
        format!("brew {}", self.name)
    }

    fn check(&self) -> Result<CheckStatus> {
        if !installed("--formula", &self.name)? {
            return Ok(CheckStatus::Missing);
        }
        if self.upgrade && outdated(&self.name)? {
            return Ok(CheckStatus::Drift(vec![format!(
                "{} is outdated",
                self.name
            )]));
        }
        Ok(CheckStatus::Ok)
    }

    fn apply(&self, status: &CheckStatus) -> Result<()> {
        // `brew install` is a no-op on present formulae, but it does NOT
        // upgrade them — Drift with an upgrade policy needs `brew upgrade`.
        let args: Vec<&str> = match status {
            CheckStatus::Drift(_) => vec!["upgrade", &self.name],
            _ => vec!["install", &self.name],
        };
        let out = exec::run("brew", &args, brew_timeout())?;
        if !out.success() {
            bail!(
                "`brew {}` failed: {}",
                args.join(" "),
                report::stderr_tail(&out.stderr, 400)
            );
        }
        Ok(())
    }

    fn update(&self, dry_run: bool) -> Result<crate::provider::UpdateOutcome> {
        use crate::provider::UpdateOutcome;
        if !installed("--formula", &self.name)? {
            // missing installs are apply's job, not update's
            return Ok(UpdateOutcome::NotUpdatable);
        }
        if !self.upgrade {
            return Ok(UpdateOutcome::Pinned(
                "upgrade = false: version pinned by policy".to_string(),
            ));
        }
        if !outdated(&self.name)? {
            return Ok(UpdateOutcome::Latest(
                "already at the newest version".to_string(),
            ));
        }
        if dry_run {
            return Ok(UpdateOutcome::Updated(format!(
                "brew upgrade {}",
                self.name
            )));
        }
        let out = exec::run("brew", &["upgrade", &self.name], brew_timeout())?;
        if !out.success() {
            bail!(
                "`brew upgrade {}` failed: {}",
                self.name,
                report::stderr_tail(&out.stderr, 400)
            );
        }
        Ok(UpdateOutcome::Updated(format!(
            "brew upgrade {}",
            self.name
        )))
    }

    fn remove(
        &self,
        opts: &crate::provider::RemoveOptions,
    ) -> Result<crate::provider::RemoveOutcome> {
        use crate::provider::RemoveOutcome;
        if !opts.packages {
            return Ok(RemoveOutcome::Left(
                "formula left installed (pass --packages to uninstall brew)".to_string(),
            ));
        }
        if !installed("--formula", &self.name)? {
            return Ok(RemoveOutcome::Missing("not installed".into()));
        }
        let plan = format!("brew uninstall {}", self.name);
        if !opts.execute {
            return Ok(RemoveOutcome::Removed(plan));
        }
        let out = exec::run("brew", &["uninstall", &self.name], brew_timeout())?;
        if !out.success() {
            bail!(
                "`brew uninstall {}` failed: {}",
                self.name,
                report::stderr_tail(&out.stderr, 400)
            );
        }
        Ok(RemoveOutcome::Removed(plan))
    }
}

#[derive(Debug)]
pub struct Cask {
    pub name: String,
}
impl Provider for Cask {
    fn kind(&self) -> &'static str {
        "cask"
    }

    fn describe(&self) -> String {
        format!("cask {}", self.name)
    }

    fn check(&self) -> Result<CheckStatus> {
        Ok(if installed("--cask", &self.name)? {
            CheckStatus::Ok
        } else {
            CheckStatus::Missing
        })
    }

    fn apply(&self, _status: &CheckStatus) -> Result<()> {
        let out = exec::run("brew", &["install", "--cask", &self.name], brew_timeout())?;
        if !out.success() {
            bail!(
                "`brew install --cask {}` failed: {}",
                self.name,
                report::stderr_tail(&out.stderr, 400)
            );
        }
        Ok(())
    }

    fn remove(
        &self,
        opts: &crate::provider::RemoveOptions,
    ) -> Result<crate::provider::RemoveOutcome> {
        use crate::provider::RemoveOutcome;
        if !opts.packages {
            return Ok(RemoveOutcome::Left(
                "cask left installed (pass --packages to uninstall brew)".to_string(),
            ));
        }
        if !installed("--cask", &self.name)? {
            return Ok(RemoveOutcome::Missing("not installed".into()));
        }
        let plan = format!("brew uninstall --cask {}", self.name);
        if !opts.execute {
            return Ok(RemoveOutcome::Removed(plan));
        }
        let out = exec::run("brew", &["uninstall", "--cask", &self.name], brew_timeout())?;
        if !out.success() {
            bail!(
                "`brew uninstall --cask {}` failed: {}",
                self.name,
                report::stderr_tail(&out.stderr, 400)
            );
        }
        Ok(RemoveOutcome::Removed(plan))
    }
}
