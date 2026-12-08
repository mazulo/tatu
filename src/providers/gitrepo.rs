//! The `git_repo` provider: a checkout of a repo at a fixed path.
//!
//! Check verifies the path exists, is a git checkout, and its origin remote
//! matches the manifest. Tatu never re-points remotes or overwrites existing
//! directories — a drift that is not a plain missing checkout is a hard
//! error for the human to resolve.

use crate::exec;
use crate::journal::expand_home;
use crate::provider::{CheckStatus, Provider};
use crate::report;
use anyhow::{Result, bail};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug)]
pub struct GitRepo {
    pub url: String,
    pub path: PathBuf,
}

impl GitRepo {
    pub fn new(url: String, path: String) -> Self {
        Self {
            url,
            path: expand_home(&path),
        }
    }
}

impl Provider for GitRepo {
    fn kind(&self) -> &'static str {
        "git_repo"
    }

    fn describe(&self) -> String {
        format!("git clone {} -> {}", self.url, self.path.display())
    }

    fn check(&self) -> Result<CheckStatus> {
        if !self.path.exists() {
            return Ok(CheckStatus::Missing);
        }
        if !self.path.join(".git").exists() {
            return Ok(CheckStatus::Drift(vec![format!(
                "{} exists but is not a git checkout; tatu will not overwrite it",
                self.path.display()
            )]));
        }
        let p = self.path.to_string_lossy().into_owned();
        let out = exec::run_bin(
            "git",
            &["-C", &p, "remote", "get-url", "origin"],
            Duration::from_secs(30),
        )?;
        if !out.success() {
            return Ok(CheckStatus::Drift(vec![
                "checkout has no origin remote".into(),
            ]));
        }
        let current = out.stdout.trim();
        Ok(if current == self.url {
            CheckStatus::Ok
        } else {
            CheckStatus::Drift(vec![format!("origin is {current}, wanted {}", self.url)])
        })
    }

    fn apply(&self, status: &CheckStatus) -> Result<()> {
        match status {
            CheckStatus::Missing => {
                let p = self.path.to_string_lossy().into_owned();
                let out =
                    exec::run_bin("git", &["clone", &self.url, &p], Duration::from_secs(600))?;
                if !out.success() {
                    bail!(
                        "git clone {} failed: {}",
                        self.url,
                        report::stderr_tail(&out.stderr, 400)
                    );
                }
                Ok(())
            }
            _ => bail!(
                "refusing to change the existing checkout at {}; resolve manually",
                self.path.display()
            ),
        }
    }
}
