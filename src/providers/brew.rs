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
}

fn installed(kind: &str, name: &str) -> Result<bool> {
    let out = exec::run("brew", &["list", kind, name], Duration::from_secs(120))?;
    Ok(out.success())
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
}
