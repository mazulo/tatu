//! Access and identity checks for `doctor --access`.
//!
//! Day-one failures are about access, not installation (the plan's
//! finding): no `brew install` fixes "you were not invited". Everything
//! that CAN be validated for real is validated for real; the rest becomes
//! an explicit manual checklist row instead of a silent gap.

use crate::exec;
use crate::journal::expand_home;
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub enum AccessStatus {
    /// Validated for real.
    Ok(String),
    /// Cannot be validated from here: a manual step, printed as checklist.
    Manual(String),
    /// Validated and failed: this is a problem.
    Fail(String),
}

#[derive(Debug)]
pub struct AccessRow {
    pub name: &'static str,
    pub status: AccessStatus,
}

/// Real validations, then the manual checklist.
pub fn run_checks() -> Vec<AccessRow> {
    let mut rows = Vec::new();

    // GitHub CLI auth: real check
    let gh = exec::run("gh", &["auth", "status"], Duration::from_secs(30));
    rows.push(AccessRow {
        name: "gh",
        status: match gh {
            Ok(out) if out.success() => AccessStatus::Ok("authenticated".into()),
            _ => AccessStatus::Fail("run `gh auth login`".into()),
        },
    });

    // 1Password session: real check
    let op = exec::run("op", &["whoami"], Duration::from_secs(30));
    rows.push(AccessRow {
        name: "op",
        status: match op {
            Ok(out) if out.success() => AccessStatus::Ok("signed in".into()),
            _ => AccessStatus::Fail(
                "run `eval $(op signin)` or enable the desktop app integration".into(),
            ),
        },
    });

    // git identity: real check
    let git = exec::run(
        "git",
        &["config", "--global", "user.email"],
        Duration::from_secs(10),
    );
    let email = git
        .ok()
        .filter(|o| o.success())
        .map(|o| o.stdout.trim().to_string());
    rows.push(AccessRow {
        name: "git-user",
        status: match email {
            Some(e) if !e.is_empty() => AccessStatus::Ok(e),
            _ => AccessStatus::Manual("set `git config --global user.name/user.email`".into()),
        },
    });

    // SSH keys: real check
    let ssh_dir = expand_home("~/.ssh");
    let keys = std::fs::read_dir(&ssh_dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    n.ends_with(".pub")
                })
                .count()
        })
        .unwrap_or(0);
    rows.push(AccessRow {
        name: "ssh-keys",
        status: if keys > 0 {
            AccessStatus::Ok(format!("{keys} public key(s)"))
        } else {
            AccessStatus::Manual("generate a key and add it to your git host".into())
        },
    });

    // Manual checklist: cannot be validated from a CLI
    rows.push(AccessRow {
        name: "claude",
        status: AccessStatus::Manual("run `claude` once and log in".into()),
    });
    rows.push(AccessRow {
        name: "cursor",
        status: AccessStatus::Manual("sign in once in the Cursor app".into()),
    });
    rows.push(AccessRow {
        name: "org",
        status: AccessStatus::Manual(
            "accept pending org invitations; VPN onboarding if the org has one".into(),
        ),
    });

    rows
}

impl AccessRow {
    /// Fails are problems; manual rows are checklist, not problems.
    pub fn is_problem(&self) -> bool {
        matches!(self.status, AccessStatus::Fail(_))
    }
}
