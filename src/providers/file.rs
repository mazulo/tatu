//! The `file` provider: ship a file from the manifest repo onto the machine.
//!
//! Two modes (the adversarial review banned silent overwrites of files the
//! dev owns):
//!
//! - `block` (default): the content is inserted between managed markers
//!   `# >>> tatu:<step_id> >>>` / `# <<< tatu:<step_id> <<<`. Everything
//!   outside the markers is untouchable — safe for `~/.zshrc` and friends.
//! - `whole`: full-file copy. A diverging existing target aborts unless the
//!   step declares `force = true`.
//!
//! Check compares real content (deep drift, not existence).

use crate::fsutil;
use crate::journal::expand_home;
use crate::manifest::FileMode;
use crate::provider::{CheckStatus, Provider};
use anyhow::{Context, Result, bail};
use std::path::PathBuf;

#[derive(Debug)]
pub struct FileProvider {
    pub source: PathBuf,
    pub target: PathBuf,
    pub mode: FileMode,
    pub force: bool,
    pub step_id: String,
}

impl FileProvider {
    pub fn new(
        source: PathBuf,
        target: String,
        mode: FileMode,
        force: bool,
        step_id: String,
    ) -> Self {
        Self {
            source,
            target: expand_home(&target),
            mode,
            force,
            step_id,
        }
    }

    fn content(&self) -> Result<String> {
        std::fs::read_to_string(&self.source)
            .with_context(|| format!("source file {} is unreadable", self.source.display()))
    }

    fn open_marker(&self) -> String {
        format!("# >>> tatu:{} >>>", self.step_id)
    }

    fn close_marker(&self) -> String {
        format!("# <<< tatu:{} <<<", self.step_id)
    }

    fn read_target(&self) -> Result<Option<String>> {
        match std::fs::read_to_string(&self.target) {
            Ok(t) => Ok(Some(t)),
            Err(_) if !self.target.exists() => Ok(None),
            Err(e) => bail!("cannot read {}: {e}", self.target.display()),
        }
    }

    fn check_block(&self) -> Result<CheckStatus> {
        let Some(text) = self.read_target()? else {
            return Ok(CheckStatus::Missing);
        };
        let content = self.content()?;
        let content = content.trim_end_matches('\n');
        let open = self.open_marker();
        let close = self.close_marker();
        match find_block(&text, &open, &close) {
            None => Ok(CheckStatus::Missing),
            Some((start, close_at, _)) => {
                let inner = &text[start + open.len()..close_at];
                let inner = inner.strip_prefix('\n').unwrap_or(inner);
                let inner = inner.strip_suffix('\n').unwrap_or(inner);
                Ok(if inner == content {
                    CheckStatus::Ok
                } else {
                    CheckStatus::Drift(vec!["block content differs from source".into()])
                })
            }
        }
    }

    fn apply_block(&self) -> Result<()> {
        let content = self.content()?;
        let content = content.trim_end_matches('\n').to_string();
        let open = self.open_marker();
        let close = self.close_marker();
        let text = self.read_target()?.unwrap_or_default();
        let new_text = match find_block(&text, &open, &close) {
            Some((start, _close_at, close_end)) => {
                let before = text[..start].to_string();
                let after = text[close_end..].to_string();
                format!("{before}{open}\n{content}\n{close}{after}")
            }
            None => {
                let mut base = text;
                if !base.is_empty() && !base.ends_with('\n') {
                    base.push('\n');
                }
                if base.is_empty() {
                    format!("{open}\n{content}\n{close}\n")
                } else {
                    format!("{base}{open}\n{content}\n{close}\n")
                }
            }
        };
        fsutil::atomic_write(&self.target, new_text.as_bytes())?;
        Ok(())
    }

    fn check_whole(&self) -> Result<CheckStatus> {
        let content = self.content()?;
        match self.read_target()? {
            Some(text) => Ok(if text == content {
                CheckStatus::Ok
            } else {
                CheckStatus::Drift(vec![
                    "target differs from source (whole mode; overwrite needs force=true)".into(),
                ])
            }),
            None => Ok(CheckStatus::Missing),
        }
    }

    fn apply_whole(&self, status: &CheckStatus) -> Result<()> {
        if matches!(status, CheckStatus::Drift(_)) && !self.force {
            bail!("target differs from source; whole mode overwrites only with force=true");
        }
        if self.target.exists() {
            // Same one-shot backup contract as dir/json_merge.
            let bak = PathBuf::from(format!("{}.tatu-bak", self.target.display()));
            std::fs::copy(&self.target, &bak)
                .with_context(|| format!("backup of {} failed", self.target.display()))?;
        }
        let content = self.content()?;
        fsutil::atomic_write(&self.target, content.as_bytes())?;
        Ok(())
    }
}

/// Locate the managed block: (start of open marker, start of close marker,
/// end of close marker) as byte offsets.
fn find_block(text: &str, open: &str, close: &str) -> Option<(usize, usize, usize)> {
    let start = text.find(open)?;
    let close_at = text.find(close)?;
    if close_at <= start {
        return None;
    }
    Some((start, close_at, close_at + close.len()))
}

impl Provider for FileProvider {
    fn kind(&self) -> &'static str {
        "file"
    }

    fn describe(&self) -> String {
        let mode = match self.mode {
            FileMode::Block => "block",
            FileMode::Whole => "whole",
        };
        format!(
            "file {} -> {} ({mode})",
            self.source.display(),
            self.target.display()
        )
    }

    fn check(&self) -> Result<CheckStatus> {
        match self.mode {
            FileMode::Block => self.check_block(),
            FileMode::Whole => self.check_whole(),
        }
    }

    fn apply(&self, status: &CheckStatus) -> Result<()> {
        match self.mode {
            FileMode::Block => self.apply_block(),
            FileMode::Whole => self.apply_whole(status),
        }
    }
}
