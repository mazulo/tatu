//! `tatu submit` — ship the manifest to the curator as a secret gist.
//!
//! Manifest-only by design: `files/` payloads never leave the machine.
//! Redaction is a visible hard gate: the masked lines are shown before
//! the confirm, and the shipped text must still parse as the same
//! manifest (same step ids) or submit aborts. `cmd` steps are flagged
//! by id — no scanner can fully audit arbitrary shell strings. Transport
//! is the `gh` CLI — no HTTP client, no new dependency (invariant 11).

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::exec;
use crate::manifest::{Manifest, Provider};
use crate::report;

const GH_TIMEOUT: Duration = Duration::from_secs(60);

pub fn run_submit(
    manifest: &Path,
    overlays: &[PathBuf],
    note: Option<&str>,
    yes: bool,
) -> Result<()> {
    if !overlays.is_empty() {
        bail!(
            "submit ships a single manifest file; overlay layers are not \
             supported yet (submit the merged file instead)"
        );
    }
    let raw = std::fs::read_to_string(manifest)
        .with_context(|| format!("failed to read {}", manifest.display()))?;
    // Validate before shipping: a broken manifest must fail on this
    // machine, not at the curator's.
    let parsed = Manifest::load(manifest)
        .with_context(|| format!("invalid manifest: {}", manifest.display()))?;

    let redacted = report::redact(&raw);
    // Hard gate: masking may change bytes inside quoted strings, but the
    // shipped copy must still be the same manifest.
    let recheck = toml::from_str::<Manifest>(&redacted)
        .with_context(|| "redaction corrupted the manifest syntax; refusing to ship")?;
    let ids: Vec<&str> = parsed.steps.iter().map(|s| s.id.as_str()).collect();
    let ids_recheck: Vec<&str> = recheck.steps.iter().map(|s| s.id.as_str()).collect();
    if ids != ids_recheck {
        bail!("redaction changed the manifest steps; refusing to ship");
    }

    // Show exactly what would be masked: silent semantic damage (a
    // git@github.com SSH url masked as an email) must be visible before
    // the user confirms. Masking never changes the line count.
    let masked_lines: Vec<&str> = raw
        .lines()
        .zip(redacted.lines())
        .filter_map(|(before, after)| (before != after).then_some(after))
        .collect();

    println!(
        "submit:  {} ({} steps, schema_version {})",
        manifest.display(),
        parsed.steps.len(),
        parsed.schema_version
    );
    if masked_lines.is_empty() {
        println!("redact:  clean (known token/email/op:// shapes)");
    } else {
        println!("redact:  MASKED — the lines below ship masked:");
        for l in masked_lines.iter().take(20) {
            println!("  {l}");
        }
        if masked_lines.len() > 20 {
            println!("  … and {} more", masked_lines.len() - 20);
        }
    }
    let cmd_ids: Vec<&str> = parsed
        .steps
        .iter()
        .filter(|s| matches!(s.provider, Provider::Cmd { .. }))
        .map(|s| s.id.as_str())
        .collect();
    if !cmd_ids.is_empty() {
        println!(
            "warning: cmd steps [{}] embed arbitrary shell strings; make \
             sure they hold no secrets before sending",
            cmd_ids.join(", ")
        );
    }
    println!(
        "target:  secret gist on your GitHub account (anyone with the \
         link can read it)"
    );

    if !yes {
        let ok = inquire::Confirm::new("Create the gist and print the link?")
            .with_default(false)
            .prompt()
            .with_context(|| "confirmation failed (no interactive terminal? pass --yes)")?;
        if !ok {
            println!("aborted — nothing was sent");
            return Ok(());
        }
    }

    // Metadata only, after the user approved. Fails soft on both.
    let login = gh_login();
    let version = env!("CARGO_PKG_VERSION");
    let steps = parsed.steps.len();
    // The note is user free text and lands in the gist description:
    // redact it, then belt-and-braces the whole description.
    let note = note.map(report::redact);
    let desc = match note {
        Some(n) => format!("tatu manifest — {login} — {steps} steps — tatu {version} — {n}"),
        None => format!("tatu manifest — {login} — {steps} steps — tatu {version}"),
    };
    let desc = report::redact(&desc);

    let out = exec::run_bin_input(
        &exec::resolve("gh"),
        &[
            "gist",
            "create",
            "-",
            // secret is gh's default; there is no --secret flag, and
            // --public must never be passed.
            "--filename",
            "tatu.toml",
            "--desc",
            &desc,
        ],
        Some(&redacted),
        GH_TIMEOUT,
    )
    .with_context(
        || "failed to run gh (is it installed and on PATH? run `tatu doctor --access`)",
    )?;
    if !out.success() {
        bail!(
            "gh gist create failed (exit {:?}): {}",
            out.code,
            report::stderr_tail(&out.stderr, 300)
        );
    }
    // gh may print warnings on stdout before the URL, and GHE hosts are
    // not gist.github.com: take the first https line.
    let url = out
        .stdout
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("https://"))
        .with_context(|| {
            format!(
                "gh gist create returned no gist URL (stdout: {}, stderr: {})",
                report::stderr_tail(&out.stdout, 120),
                report::stderr_tail(&out.stderr, 120)
            )
        })?;
    println!("gist:    {url}");
    println!("send that link to the curator — it lives only on GitHub, not in any repo");
    Ok(())
}

/// GitHub login for the gist description. Fails soft: metadata only.
fn gh_login() -> String {
    match exec::run(
        "gh",
        &["api", "user", "--jq", ".login"],
        Duration::from_secs(30),
    ) {
        Ok(out) if out.success() && !out.stdout.trim().is_empty() => out.stdout.trim().to_string(),
        _ => std::env::var("USER").unwrap_or_else(|_| "unknown".to_string()),
    }
}
