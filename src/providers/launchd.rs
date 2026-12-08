//! The `launchd` provider: one plist + one label, one step.
//!
//! Why a dedicated provider instead of plist file-step + `launchctl load`
//! cmd step: `load` does NOT reload a changed definition (a drifted job
//! keeps running old code while check says ok), and plist order/binding is
//! internal state, not a manifest dependency. Check compares the rendered
//! plist (source with `$HOME` expanded — plists do not expand `~`) AND the
//! loaded state via `launchctl print`. Apply is atomic write → `bootout`
//! (ignoring not-found) → `bootstrap`.

use crate::exec;
use crate::fsutil;
use crate::journal::expand_home;
use crate::provider::{CheckStatus, Provider};
use crate::report;
use anyhow::{Context, Result, bail};
use std::time::Duration;

#[derive(Debug)]
pub struct LaunchdProvider {
    pub label: String,
    /// Source plist (from the manifest repo) with `$HOME` placeholders.
    pub source: std::path::PathBuf,
    pub launchctl_bin: String,
    /// Test injection; None = the real ~/Library/LaunchAgents.
    pub target_dir: Option<std::path::PathBuf>,
}

impl LaunchdProvider {
    pub fn new(label: String, source: std::path::PathBuf) -> Self {
        Self {
            label,
            source,
            launchctl_bin: exec::resolve("launchctl"),
            target_dir: None,
        }
    }

    fn target(&self) -> std::path::PathBuf {
        self.target_dir
            .clone()
            .unwrap_or_else(|| expand_home("~/Library/LaunchAgents"))
            .join(format!("{}.plist", self.label))
    }

    fn rendered(&self) -> Result<String> {
        let text = std::fs::read_to_string(&self.source)
            .with_context(|| format!("source plist {} is unreadable", self.source.display()))?;
        let home = std::env::var("HOME").unwrap_or_default();
        Ok(text.replace("$HOME", &home).replace("${HOME}", &home))
    }

    fn uid() -> Result<String> {
        let out = exec::run("id", &["-u"], Duration::from_secs(10))?;
        if !out.success() {
            bail!("cannot resolve uid via `id -u`");
        }
        Ok(out.stdout.trim().to_string())
    }

    fn loaded(&self, uid: &str) -> bool {
        exec::run_bin(
            &self.launchctl_bin,
            &["print", &format!("gui/{uid}/{}", self.label)],
            Duration::from_secs(15),
        )
        .map(|o| o.success())
        .unwrap_or(false)
    }
}

impl Provider for LaunchdProvider {
    fn kind(&self) -> &'static str {
        "launchd"
    }

    fn describe(&self) -> String {
        format!("launchd {} ({})", self.label, self.source.display())
    }

    fn check(&self) -> Result<CheckStatus> {
        let rendered = self.rendered()?;
        let target = self.target();
        if !target.exists() {
            return Ok(CheckStatus::Missing);
        }
        let current = std::fs::read_to_string(&target)
            .with_context(|| format!("cannot read {}", target.display()))?;
        if current != rendered {
            return Ok(CheckStatus::Drift(vec!["plist differs from source".into()]));
        }
        let uid = Self::uid()?;
        Ok(if self.loaded(&uid) {
            CheckStatus::Ok
        } else {
            CheckStatus::Drift(vec!["plist matches but the agent is not loaded".into()])
        })
    }

    fn apply(&self, _status: &CheckStatus) -> Result<()> {
        let rendered = self.rendered()?;
        let target = self.target();
        fsutil::atomic_write(&target, rendered.as_bytes())?;
        let uid = Self::uid()?;
        // bootout ignores "not currently loaded" (the common fresh-install case).
        let _ = exec::run_bin(
            &self.launchctl_bin,
            &["bootout", &format!("gui/{uid}/{}", self.label)],
            Duration::from_secs(15),
        );
        let out = exec::run_bin(
            &self.launchctl_bin,
            &[
                "bootstrap",
                &format!("gui/{uid}"),
                &target.to_string_lossy(),
            ],
            Duration::from_secs(15),
        )?;
        if !out.success() {
            bail!(
                "launchctl bootstrap {} failed: {}",
                self.label,
                report::stderr_tail(&out.stderr, 300)
            );
        }
        Ok(())
    }

    fn remove(
        &self,
        opts: &crate::provider::RemoveOptions,
    ) -> Result<crate::provider::RemoveOutcome> {
        use crate::provider::RemoveOutcome;
        let target = self.target();
        if !target.exists() {
            return Ok(RemoveOutcome::Missing("plist absent".into()));
        }
        let plan = format!("bootout {} and delete {}", self.label, target.display());
        if !opts.execute {
            return Ok(RemoveOutcome::Removed(plan));
        }
        let uid = Self::uid()?;
        // bootout ignores "not currently loaded"
        let _ = exec::run_bin(
            &self.launchctl_bin,
            &["bootout", &format!("gui/{uid}/{}", self.label)],
            Duration::from_secs(15),
        );
        std::fs::remove_file(&target)?;
        Ok(RemoveOutcome::Removed(plan))
    }
}
