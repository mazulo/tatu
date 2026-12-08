//! The provider contract.
//!
//! Convergent providers (brew_tap, brew_pkg, cask, …) can fully verify desired
//! state in `check`, so re-runs skip anything already present — this is what
//! makes `tatu apply` safe to re-run after an interrupted run. `cmd` steps
//! cannot fully verify their effect, so they rely on the journal and always
//! re-run after a recorded failure.

use anyhow::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckStatus {
    Ok,
    Missing,
    Drift(Vec<String>),
}

impl CheckStatus {
    pub fn is_ok(&self) -> bool {
        matches!(self, CheckStatus::Ok)
    }

    pub fn label(&self) -> &'static str {
        match self {
            CheckStatus::Ok => "ok",
            CheckStatus::Missing => "missing",
            CheckStatus::Drift(_) => "drift",
        }
    }

    pub fn detail(&self) -> Option<String> {
        match self {
            CheckStatus::Drift(parts) => Some(parts.join("; ")),
            _ => None,
        }
    }

    pub fn display(&self) -> String {
        match self.detail() {
            Some(d) => format!("{}: {}", self.label(), d),
            None => self.label().to_string(),
        }
    }
}

pub trait Provider: std::fmt::Debug {
    fn kind(&self) -> &'static str;

    /// Short human description for plan output (e.g. "tap commure/packages").
    fn describe(&self) -> String;

    /// True when check() fully observes desired state. Convergent providers
    /// skip the journal entirely; the journal is a cache, not the truth.
    fn convergent(&self) -> bool {
        true
    }

    /// Stable hash of the step inputs for the journal (cmd steps only).
    fn journal_key(&self) -> Option<String> {
        None
    }

    /// Warnings surfaced by plan/apply for this step (e.g. plaintext-secret
    /// paths in the source). Not an error: the dev keeps the manifest repo
    /// private — tatu just makes the responsibility visible.
    fn caveats(&self) -> Vec<String> {
        Vec::new()
    }

    fn check(&self) -> Result<CheckStatus>;

    /// `status` is the CheckStatus that triggered this apply, so providers can
    /// act differently on Missing (install) vs Drift (upgrade).
    fn apply(&self, status: &CheckStatus) -> Result<()>;

    /// Pull the latest upstream version (`tatu update`). Providers with no
    /// version concept keep the default. `cmd` never updates: it is not
    /// convergent and targets nothing. With `dry_run` the provider reports
    /// what it WOULD do without touching anything.
    fn update(&self, dry_run: bool) -> Result<UpdateOutcome> {
        let _ = dry_run;
        Ok(UpdateOutcome::NotUpdatable)
    }

    /// Remove what this step owns from the machine (`tatu uninstall`).
    /// Ownership is derived from live state (managed markers, content
    /// match), never from the journal. In a plan pass (`execute: false`)
    /// the provider reports what it would do and mutates nothing.
    fn remove(&self, opts: &RemoveOptions) -> Result<RemoveOutcome> {
        let _ = opts;
        Ok(RemoveOutcome::Left(
            "provider owns nothing removable".to_string(),
        ))
    }
}

/// Options for remove().
#[derive(Debug, Clone, Copy)]
pub struct RemoveOptions {
    /// False = plan pass: report what remove would do, mutate nothing.
    pub execute: bool,
    /// Also uninstall brew packages/casks (off by default: removal can
    /// break things that depend on them).
    pub packages: bool,
}

/// What `tatu uninstall` did (or would do) for one step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveOutcome {
    /// Removed (or would remove, in a plan pass); carries what happened.
    Removed(String),
    /// Nothing owned on the machine: absent, or no managed block.
    Missing(String),
    /// Deliberately kept, with the reason.
    Left(String),
}

/// What `tatu update` did for one step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOutcome {
    /// The provider has no version concept (taps, files, cmd steps).
    NotUpdatable,
    /// A version policy pins this step: upgrade = false (brew) and friends.
    Pinned(String),
    /// Already at the latest known version.
    Latest(String),
    /// Updated; carries what ran.
    Updated(String),
}
