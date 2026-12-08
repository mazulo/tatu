//! The `cron` provider: manage a marked block of the user's crontab.
//!
//! The crontab is a blob with no structure, so entries live inside a
//! commented block (`# >>> tatu:cron >>>` … `# <<< tatu:cron <<<`) — cron
//! treats `#` lines as comments, so the block is inert. Checks compare the
//! block's normalized entries as a MULTICONJUNTO (sorted, exact lines —
//! never substring greps: `$HOME` stays literal in crontabs, comments match
//! basenames). Apply rewrites only the block via `crontab -`; everything
//! the dev owns outside the block is preserved untouched. A desired entry
//! that already exists identically OUTSIDE the block aborts apply — silent
//! duplicates are worse than a loud error.

use crate::exec;
use crate::provider::{CheckStatus, Provider};
use crate::report;
use anyhow::{Result, bail};
use std::collections::BTreeSet;
use std::time::Duration;

const OPEN: &str = "# >>> tatu:cron >>>";
const CLOSE: &str = "# <<< tatu:cron <<<";

#[derive(Debug)]
pub struct CronProvider {
    /// Full crontab lines: `schedule command...`.
    pub entries: Vec<String>,
    /// Injectable for tests (TATU_CRONTOB_BIN via exec::resolve).
    pub crontab_bin: String,
}

fn read_crontab(bin: &str) -> Result<Option<String>> {
    let out = exec::run_bin(bin, &["-l"], Duration::from_secs(15))?;
    if out.success() {
        return Ok(Some(out.stdout));
    }
    // `crontab -l` exits 1 with "no crontab for <user>" on an empty crontab.
    if out.stderr.to_ascii_lowercase().contains("no crontab") {
        return Ok(None);
    }
    bail!(
        "`crontab -l` failed: {}",
        report::stderr_tail(&out.stderr, 200)
    );
}

fn split_block(text: &str) -> Option<(usize, usize)> {
    let start = text.find(OPEN)?;
    let close_at = text.find(CLOSE)?;
    if close_at <= start {
        return None;
    }
    Some((start, close_at + CLOSE.len()))
}

fn block_entries(text: &str) -> Vec<String> {
    // Inner lines between the markers, comments stripped.
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.to_string())
        .collect()
}

impl Provider for CronProvider {
    fn kind(&self) -> &'static str {
        "cron"
    }

    fn describe(&self) -> String {
        format!(
            "cron: {} managed entr{}",
            self.entries.len(),
            if self.entries.len() == 1 { "y" } else { "ies" }
        )
    }

    fn check(&self) -> Result<CheckStatus> {
        let current = read_crontab(&self.crontab_bin)?;
        let Some(current) = current else {
            return Ok(if self.entries.is_empty() {
                CheckStatus::Ok
            } else {
                CheckStatus::Missing
            });
        };
        match split_block(&current) {
            None => Ok(if self.entries.is_empty() {
                CheckStatus::Ok
            } else {
                CheckStatus::Missing
            }),
            Some((start, close_at)) => {
                let inner = &current[start + OPEN.len()..close_at - CLOSE.len()];
                let have: BTreeSet<String> = block_entries(inner).into_iter().collect();
                let want: BTreeSet<String> =
                    self.entries.iter().map(|e| e.trim().to_string()).collect();
                Ok(if have == want {
                    CheckStatus::Ok
                } else {
                    CheckStatus::Drift(vec![format!(
                        "{} of {} entries match",
                        have.intersection(&want).count(),
                        want.len()
                    )])
                })
            }
        }
    }

    fn apply(&self, _status: &CheckStatus) -> Result<()> {
        let current = read_crontab(&self.crontab_bin)?.unwrap_or_default();
        // Silent duplicate guard: a desired entry must not exist outside the block.
        let outside = match split_block(&current) {
            Some((start, close_at)) => {
                let before = &current[..start];
                let after = &current[close_at..];
                format!("{before}{after}")
            }
            None => current.clone(),
        };
        let outside_entries: BTreeSet<String> = block_entries(&outside).into_iter().collect();
        for entry in &self.entries {
            if outside_entries.contains(entry.trim()) {
                bail!(
                    "crontab already has an identical entry outside the tatu block: {entry:?} — resolve manually to avoid duplicates"
                );
            }
        }

        let mut new_crontab = String::new();
        match split_block(&current) {
            Some((start, close_at)) => {
                new_crontab.push_str(&current[..start]);
                new_crontab.push_str(&block_text(&self.entries));
                new_crontab.push_str(&current[close_at..]);
            }
            None => {
                let mut base = current.trim_end().to_string();
                if !base.is_empty() && !base.ends_with('\n') {
                    base.push('\n');
                }
                if !base.is_empty() {
                    new_crontab.push_str(&base);
                }
                new_crontab.push_str(&block_text(&self.entries));
            }
        }

        let out = exec::run_bin_input(
            &self.crontab_bin,
            &["-"],
            Some(&new_crontab),
            Duration::from_secs(15),
        )?;
        if !out.success() {
            bail!(
                "`crontab -` failed: {}",
                report::stderr_tail(&out.stderr, 200)
            );
        }
        Ok(())
    }

    fn remove(
        &self,
        opts: &crate::provider::RemoveOptions,
    ) -> Result<crate::provider::RemoveOutcome> {
        use crate::provider::RemoveOutcome;
        let Some(current) = read_crontab(&self.crontab_bin)? else {
            return Ok(RemoveOutcome::Missing("no crontab".into()));
        };
        let Some((start, close_at)) = split_block(&current) else {
            return Ok(RemoveOutcome::Missing(
                "no tatu block in the crontab".into(),
            ));
        };
        let plan = "strip the tatu block from the crontab (personal entries stay)".to_string();
        if !opts.execute {
            return Ok(RemoveOutcome::Removed(plan));
        }
        let new_crontab = format!("{}{}", &current[..start], &current[close_at..]);
        let out = exec::run_bin_input(
            &self.crontab_bin,
            &["-"],
            Some(&new_crontab),
            Duration::from_secs(15),
        )?;
        if !out.success() {
            bail!(
                "`crontab -` failed: {}",
                report::stderr_tail(&out.stderr, 200)
            );
        }
        Ok(RemoveOutcome::Removed(plan))
    }
}

fn block_text(entries: &[String]) -> String {
    let mut out = format!("{OPEN}\n");
    for e in entries {
        out.push_str(e.trim());
        out.push('\n');
    }
    out.push_str(CLOSE);
    out.push('\n');
    out
}
