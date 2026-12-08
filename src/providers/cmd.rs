//! The `cmd` provider: arbitrary shell for everything not yet typed.
//!
//! Deliberately second-class: not convergent by construction. `check` must
//! test the step's EFFECT (never mere existence of a file the manifest also
//! ships), and the journal hashes run + check + referenced file contents so
//! edits re-trigger. apply failures are recorded as failed and always re-run.

use crate::exec::{self, DEFAULT_TIMEOUT_SECS};
use crate::journal::input_hash;
use crate::provider::{CheckStatus, Provider};
use crate::report;
use anyhow::{Result, bail};
use std::time::Duration;

#[derive(Debug)]
pub struct Cmd {
    pub run: String,
    pub check: String,
    pub files: Vec<String>,
}

impl Provider for Cmd {
    fn kind(&self) -> &'static str {
        "cmd"
    }

    fn describe(&self) -> String {
        self.run.clone()
    }

    fn convergent(&self) -> bool {
        false
    }

    fn journal_key(&self) -> Option<String> {
        Some(input_hash(&self.run, &self.check, &self.files))
    }

    fn check(&self) -> Result<CheckStatus> {
        let out = exec::run(
            "sh",
            &["-c", &self.check],
            Duration::from_secs(DEFAULT_TIMEOUT_SECS),
        )?;
        Ok(if out.success() {
            CheckStatus::Ok
        } else {
            CheckStatus::Missing
        })
    }

    fn apply(&self, _status: &CheckStatus) -> Result<()> {
        let out = exec::run(
            "sh",
            &["-c", &self.run],
            Duration::from_secs(DEFAULT_TIMEOUT_SECS),
        )?;
        if !out.success() {
            bail!(
                "exit {}: {}",
                out.code
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "killed by signal".to_string()),
                report::stderr_tail(&out.stderr, 400)
            );
        }
        Ok(())
    }
}
