//! Subprocess execution with timeout and captured output.
//!
//! `resolve` honors the `TATU_BREW_BIN` override so tests and CI fixtures can
//! fake the Homebrew CLI instead of touching the real one.

use anyhow::{Context, Result};
use std::process::{Command, Stdio};
use std::time::Duration;
use wait_timeout::ChildExt;

/// Generous ceiling for a single command: brew installs can take a while.
pub const DEFAULT_TIMEOUT_SECS: u64 = 15 * 60;

#[derive(Debug)]
pub struct RunOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl RunOutput {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

pub fn resolve(name: &str) -> String {
    match name {
        "brew" => std::env::var("TATU_BREW_BIN").unwrap_or_else(|_| "brew".to_string()),
        "crontab" => std::env::var("TATU_CRONTOB_BIN").unwrap_or_else(|_| "crontab".to_string()),
        "launchctl" => {
            std::env::var("TATU_LAUNCHCTL_BIN").unwrap_or_else(|_| "launchctl".to_string())
        }
        "op" => std::env::var("TATU_OP_BIN").unwrap_or_else(|_| "op".to_string()),
        "gh" => std::env::var("TATU_GH_BIN").unwrap_or_else(|_| "gh".to_string()),
        "git" => std::env::var("TATU_GIT_BIN").unwrap_or_else(|_| "git".to_string()),
        n => n.to_string(),
    }
}

pub fn run(name: &str, args: &[&str], timeout: Duration) -> Result<RunOutput> {
    run_bin(&resolve(name), args, timeout)
}

/// Run a specific binary path (already resolved). Providers that need an
/// injectable binary for tests hold the path themselves and call this.
pub fn run_bin(bin: &str, args: &[&str], timeout: Duration) -> Result<RunOutput> {
    run_bin_input(bin, args, None, timeout)
}

/// Run with optional stdin (e.g. `crontab -` takes the new crontab on stdin).
pub fn run_bin_input(
    bin: &str,
    args: &[&str],
    input: Option<&str>,
    timeout: Duration,
) -> Result<RunOutput> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to spawn {bin} (is it installed and on PATH?)"))?;
    if let Some(text) = input
        && let Some(mut stdin) = child.stdin.take()
    {
        use std::io::Write;
        // The child may exit without reading stdin (auth failure, early
        // rejection). A broken pipe here must not mask the child's real
        // exit code and stderr below.
        let _ = stdin.write_all(text.as_bytes());
    }
    match child
        .wait_timeout(timeout)
        .with_context(|| format!("wait failed for {bin}"))?
    {
        Some(status) => {
            let out = child.wait_with_output()?;
            Ok(RunOutput {
                code: status.code(),
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            })
        }
        None => {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!(
                "timed out after {}s: {bin} {}",
                timeout.as_secs(),
                args.join(" ")
            );
        }
    }
}
