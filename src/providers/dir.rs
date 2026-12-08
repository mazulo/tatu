//! The `dir` provider: ship a whole directory (skills, rule packs) from the
//! manifest repo onto the machine.
//!
//! Check compares the full tree (relative paths + content hashes), so a
//! one-file edit inside a skill is drift, not a false "ok". Apply replaces
//! the target with a one-shot `.tatu-bak` backup first — directory steps
//! own their target, but the review's no-silent-overwrite rule still gets a
//! safety net. Extra files in the target are reported as drift.

use crate::journal::expand_home;
use crate::provider::{CheckStatus, Provider};
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct DirProvider {
    pub source: PathBuf,
    pub target: PathBuf,
}

impl DirProvider {
    pub fn new(source: PathBuf, target: String) -> Self {
        Self {
            source,
            target: expand_home(&target),
        }
    }
}

fn tree(path: &Path) -> Result<Vec<(PathBuf, [u8; 32])>> {
    let mut out = Vec::new();
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in
            std::fs::read_dir(&dir).with_context(|| format!("cannot read {}", dir.display()))?
        {
            let entry = entry?;
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() {
                let bytes = std::fs::read(&p)?;
                out.push((
                    p.strip_prefix(path).unwrap().to_path_buf(),
                    Sha256::digest(bytes).into(),
                ));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

impl Provider for DirProvider {
    fn kind(&self) -> &'static str {
        "dir"
    }

    fn describe(&self) -> String {
        format!("dir {} -> {}", self.source.display(), self.target.display())
    }

    fn check(&self) -> Result<CheckStatus> {
        if !self.source.is_dir() {
            bail!(
                "source {} is missing or not a directory",
                self.source.display()
            );
        }
        if !self.target.exists() {
            return Ok(CheckStatus::Missing);
        }
        if !self.target.is_dir() {
            return Ok(CheckStatus::Drift(vec![format!(
                "{} exists but is not a directory",
                self.target.display()
            )]));
        }
        let src = tree(&self.source)?;
        let dst = tree(&self.target)?;
        let src_files: std::collections::BTreeMap<_, _> = src.into_iter().collect();
        let dst_files: std::collections::BTreeMap<_, _> = dst.into_iter().collect();

        let mut problems: Vec<String> = Vec::new();
        for (rel, hash) in &src_files {
            match dst_files.get(rel) {
                Some(h) if h == hash => {}
                Some(_) => problems.push(rel.display().to_string()),
                None => problems.push(format!("{} (missing)", rel.display())),
            }
        }
        let extra = dst_files.len().saturating_sub(
            dst_files
                .keys()
                .filter(|k| src_files.contains_key(*k))
                .count(),
        );
        if extra > 0 {
            problems.push(format!("{extra} extra file(s) in target"));
        }
        if problems.is_empty() {
            Ok(CheckStatus::Ok)
        } else {
            let mut shown: Vec<String> = problems.iter().take(5).cloned().collect();
            if problems.len() > 5 {
                shown.push(format!("+{} more", problems.len() - 5));
            }
            Ok(CheckStatus::Drift(shown))
        }
    }

    fn apply(&self, _status: &CheckStatus) -> Result<()> {
        if !self.source.is_dir() {
            bail!(
                "source {} is missing or not a directory",
                self.source.display()
            );
        }
        if self.target.exists() {
            if !self.target.is_dir() {
                bail!(
                    "{} exists but is not a directory; resolve manually",
                    self.target.display()
                );
            }
            let bak = self.target.with_extension("tatu-bak");
            std::fs::remove_dir_all(&bak).ok();
            std::fs::rename(&self.target, &bak)
                .with_context(|| format!("backup of {} failed", self.target.display()))?;
        }
        copy_tree(&self.source, &self.target)?;
        Ok(())
    }

    fn remove(
        &self,
        opts: &crate::provider::RemoveOptions,
    ) -> Result<crate::provider::RemoveOutcome> {
        use crate::provider::RemoveOutcome;
        if !self.target.exists() {
            return Ok(RemoveOutcome::Missing("target absent".into()));
        }
        // ownership = the tree still matches what the manifest ships
        if !matches!(self.check()?, CheckStatus::Ok) {
            return Ok(RemoveOutcome::Left(format!(
                "{} diverged from the shipped tree; kept — remove it manually if you really want it gone",
                self.target.display()
            )));
        }
        let plan = format!("delete tree {}", self.target.display());
        if !opts.execute {
            return Ok(RemoveOutcome::Removed(plan));
        }
        std::fs::remove_dir_all(&self.target)?;
        Ok(RemoveOutcome::Removed(plan))
    }
}

pub fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut stack = vec![(src.to_path_buf(), dst.to_path_buf())];
    while let Some((s, d)) = stack.pop() {
        std::fs::create_dir_all(&d)?;
        for entry in
            std::fs::read_dir(&s).with_context(|| format!("cannot read {}", s.display()))?
        {
            let entry = entry?;
            let sp = entry.path();
            let dp = d.join(entry.file_name());
            if sp.is_dir() {
                stack.push((sp, dp));
            } else {
                std::fs::copy(&sp, &dp).with_context(|| format!("copy {} failed", sp.display()))?;
            }
        }
    }
    Ok(())
}
