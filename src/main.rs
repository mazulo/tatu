use anyhow::Result;
use clap::{Parser, Subcommand};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use tatu::report::{Row, StepFailure, print_failures, print_rows};
use tatu::{exec, init, journal, manifest::Manifest, plan, submit};

/// Tatu — the animal that carries its house on its back.
///
/// Idempotent, declarative setup replication for Claude Code / Cursor.
#[derive(Parser)]
#[command(
    name = "tatu",
    version,
    about = "Tatu — idempotent, declarative setup replication"
)]
struct Cli {
    /// Path to the base manifest
    #[arg(long, global = true, default_value = "tatu.toml")]
    manifest: PathBuf,
    /// Overlay layer on top of the base manifest (repeatable). Steps replace
    /// base steps by id; new ids append; `remove` drops base steps.
    #[arg(long = "overlay", global = true, value_name = "FILE")]
    overlays: Vec<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show what apply would do, without doing it
    Plan {
        /// Only these groups (comma-separated)
        #[arg(long, value_delimiter = ',')]
        only: Option<Vec<String>>,
        /// Skip these groups (comma-separated)
        #[arg(long, value_delimiter = ',')]
        skip: Option<Vec<String>>,
    },
    /// Show drift without changing anything (same checks as plan)
    Diff {
        #[arg(long, value_delimiter = ',')]
        only: Option<Vec<String>>,
        #[arg(long, value_delimiter = ',')]
        skip: Option<Vec<String>>,
    },
    /// Converge the machine to the manifest
    Apply {
        #[arg(long, value_delimiter = ',')]
        only: Option<Vec<String>>,
        #[arg(long, value_delimiter = ',')]
        skip: Option<Vec<String>>,
        /// Show what would run, without running it
        #[arg(long)]
        dry_run: bool,
        /// Do not ask for confirmation on cmd steps
        #[arg(long)]
        yes: bool,
        /// Keep going after a failed step (default: stop)
        #[arg(long)]
        continue_on_error: bool,
        /// Skip the running-app guard on guarded providers (json_merge)
        #[arg(long)]
        force: bool,
        /// Open a GitHub issue with the redacted failure report (via gh)
        #[arg(long)]
        report_issue: bool,
        /// Target repo for --report-issue (owner/name)
        #[arg(long, requires = "report_issue", value_name = "OWNER/NAME")]
        issue_repo: Option<String>,
    },
    /// Pull the latest upstream versions (brew upgrade per policy, claude
    /// plugin update); never installs and never runs cmd steps
    Update {
        /// Only these groups (comma-separated)
        #[arg(long, value_delimiter = ',')]
        only: Option<Vec<String>>,
        /// Skip these groups (comma-separated)
        #[arg(long, value_delimiter = ',')]
        skip: Option<Vec<String>>,
        /// Show what would update, without updating
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove what the manifest ships from this machine. Ownership is
    /// derived from live state (managed markers, content match), never
    /// from the journal; diverged files are kept, not deleted.
    /// Without --yes this only prints what would be removed.
    Uninstall {
        /// Only these groups (comma-separated)
        #[arg(long, value_delimiter = ',')]
        only: Option<Vec<String>>,
        /// Skip these groups (comma-separated)
        #[arg(long, value_delimiter = ',')]
        skip: Option<Vec<String>>,
        /// Actually remove (default: plan only)
        #[arg(long)]
        yes: bool,
        /// Also uninstall brew formulae/casks and untap (off by default)
        #[arg(long)]
        packages: bool,
    },
    /// Check prerequisites and environment health
    Doctor {
        /// Also audit the manifest against the catalog in docs/surfaces.md
        #[arg(long)]
        coverage: bool,
        /// With --coverage: also list machine items no step targets
        #[arg(long, requires = "coverage")]
        drift: bool,
        /// Validate op:// references and report plaintext secrets in
        /// json_merge sources and live targets
        #[arg(long)]
        secrets: bool,
        /// Validate access and identity for real (gh, op, git, ssh) and
        /// print the manual checklist for what no CLI can check
        #[arg(long)]
        access: bool,
        /// Home dir to scan for --drift (default $HOME)
        #[arg(long, value_name = "DIR")]
        home: Option<PathBuf>,
    },
    /// Scan this machine and interactively compose a manifest
    /// (checkbox per category; --all skips prompts)
    Init {
        /// Overwrite the manifest file if it already exists
        #[arg(long)]
        force: bool,
        /// Non-interactive: take everything found on this machine
        #[arg(long)]
        all: bool,
        /// Print the machine inventory as JSON and exit (no manifest written)
        #[arg(long)]
        dump: bool,
    },
    /// Ship the manifest to the curator as a secret gist via the gh CLI.
    /// Manifest-only: files/ payloads never leave this machine; masked
    /// lines are shown before sending; cmd steps are flagged. With
    /// --repo NAME: create/update a private GitHub repo carrying the
    /// manifest plus files/ (secret gate + confirmation first). Prints
    /// the gist URL or the repo URL to hand to the curator.
    Submit {
        /// Short note appended to the gist description
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
        /// Skip the confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Ship to a private repo of this name (manifest + files/)
        /// instead of a secret gist
        #[arg(long, value_name = "NAME")]
        repo: Option<String>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("tatu: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        Command::Update {
            only,
            skip,
            dry_run,
        } => update_run(
            &cli.manifest,
            &cli.overlays,
            only.as_deref(),
            skip.as_deref(),
            dry_run,
        ),
        Command::Uninstall {
            only,
            skip,
            yes,
            packages,
        } => uninstall_run(
            &cli.manifest,
            &cli.overlays,
            only.as_deref(),
            skip.as_deref(),
            yes,
            packages,
        ),
        Command::Doctor {
            coverage,
            drift,
            secrets,
            access,
            home,
        } => doctor(
            &cli.manifest,
            &cli.overlays,
            coverage,
            drift,
            secrets,
            access,
            home,
        ),
        Command::Init { force, all, dump } => {
            init::run_init(&cli.manifest, force, all, dump)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Submit { note, yes, repo } => {
            submit::run_submit(
                &cli.manifest,
                &cli.overlays,
                note.as_deref(),
                yes,
                repo.as_deref(),
            )?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Plan { only, skip } => show(
            &cli.manifest,
            &cli.overlays,
            only.as_deref(),
            skip.as_deref(),
        ),
        Command::Diff { only, skip } => show(
            &cli.manifest,
            &cli.overlays,
            only.as_deref(),
            skip.as_deref(),
        ),
        Command::Apply {
            only,
            skip,
            dry_run,
            yes,
            continue_on_error,
            force,
            report_issue,
            issue_repo,
        } => apply(
            &cli.manifest,
            &cli.overlays,
            only.as_deref(),
            skip.as_deref(),
            dry_run,
            yes,
            continue_on_error,
            force,
            report_issue,
            issue_repo,
        ),
    }
}

fn load_layers(
    path: &Path,
    overlays: &[PathBuf],
) -> Result<(Manifest, tatu::manifest::LayersSummary)> {
    Manifest::load_layers(path, overlays).map_err(|e| anyhow::anyhow!("{e}"))
}

fn print_layers(summary: &tatu::manifest::LayersSummary, total: usize) {
    let mut line = format!("layers: {} ({} steps)", summary.base, summary.base_steps);
    for r in &summary.layers {
        line.push_str(&format!(
            " + {} (+{} new, {} replaced, {} removed)",
            r.name, r.added, r.replaced, r.removed
        ));
    }
    println!("{line} -> {total} steps");
}

/// The manifest's directory: where relative `source` paths resolve from.
fn manifest_base(path: &Path) -> PathBuf {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

#[allow(clippy::too_many_arguments)]
fn show(
    path: &Path,
    overlays: &[PathBuf],
    only: Option<&[String]>,
    skip: Option<&[String]>,
) -> Result<ExitCode> {
    let (m, summary) = load_layers(path, overlays)?;
    let base = manifest_base(path);
    let planned = plan::resolve(&m, &base, only, skip).map_err(|e| anyhow::anyhow!("{e}"))?;
    print_layers(&summary, planned.len());
    let mut rows = Vec::new();
    let mut failures = Vec::new();
    for p in &planned {
        match p.provider.check() {
            Ok(status) => rows.push(Row {
                status: status.display(),
                id: p.step.id.clone(),
                group: p.step.group.clone(),
                kind: p.provider.kind().to_string(),
                action: p.provider.describe(),
            }),
            Err(e) => failures.push(StepFailure {
                id: p.step.id.clone(),
                kind: p.provider.kind(),
                action: p.provider.describe(),
                error: format!("{e:#}"),
                hint: "check failed; run `tatu doctor`",
            }),
        }
        for c in p.provider.caveats() {
            println!("  ! {} ({}): {}", p.step.id, p.provider.kind(), c);
        }
    }
    print_rows(&rows);
    if !failures.is_empty() {
        print_failures(&failures);
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

#[allow(clippy::too_many_arguments)]
fn apply(
    path: &Path,
    overlays: &[PathBuf],
    only: Option<&[String]>,
    skip: Option<&[String]>,
    dry_run: bool,
    yes: bool,
    continue_on_error: bool,
    force: bool,
    report_issue: bool,
    issue_repo: Option<String>,
) -> Result<ExitCode> {
    tatu::flags::set_force(force);
    let (m, summary) = load_layers(path, overlays)?;
    let base = manifest_base(path);
    let planned = plan::resolve(&m, &base, only, skip).map_err(|e| anyhow::anyhow!("{e}"))?;
    print_layers(&summary, planned.len());
    let state_path = journal::default_path();
    let mut jr = journal::Journal::load(&state_path);
    println!(
        "tatu apply — {} steps selected (state: {})",
        planned.len(),
        state_path.display()
    );

    let mut applied = 0;
    let mut ok_skipped = 0;
    let mut failures: Vec<StepFailure> = Vec::new();

    'steps: for p in planned {
        let (status, check_err) = match p.provider.check() {
            Ok(s) => (Some(s), None),
            Err(e) => (None, Some(e)),
        };
        let Some(status) = status else {
            let e = check_err.expect("status and check_err are mutually exclusive");
            println!("  FAIL     {} ({})", p.step.id, p.provider.kind());
            failures.push(StepFailure {
                id: p.step.id.clone(),
                kind: p.provider.kind(),
                action: p.provider.describe(),
                error: format!("{e:#}"),
                hint: "check failed; run `tatu doctor`",
            });
            if !continue_on_error {
                break 'steps;
            }
            continue;
        };

        let hash = p.provider.journal_key();
        let failed_before = hash.is_some() && jr.failed(&p.step.id);
        if status.is_ok() && !failed_before {
            println!("  ok       {} ({})", p.step.id, p.provider.kind());
            ok_skipped += 1;
            for c in p.provider.caveats() {
                println!("  !        {} caveat: {}", p.step.id, c);
            }
            continue;
        }

        if dry_run {
            println!(
                "  would    {} ({}) — {}",
                p.step.id,
                p.provider.kind(),
                p.provider.describe()
            );
            continue;
        }

        // cmd steps run arbitrary shell: confirm-first unless --yes.
        if !p.provider.convergent() && !yes {
            println!("  cmd step {}: $ {}", p.step.id, p.provider.describe());
            print!("  run it? [y/N] ");
            std::io::stdout().flush()?;
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            if !line.trim().eq_ignore_ascii_case("y") {
                println!(
                    "  skipped  {} (not confirmed; pass --yes to run unattended)",
                    p.step.id
                );
                continue;
            }
        }

        match p.provider.apply(&status) {
            Ok(()) => {
                if let Some(h) = hash {
                    jr.record(&p.step.id, &h, true)?;
                }
                println!("  applied  {} ({})", p.step.id, p.provider.kind());
                applied += 1;
            }
            Err(e) => {
                if let Some(h) = hash {
                    jr.record(&p.step.id, &h, false)?;
                }
                println!("  FAIL     {} ({})", p.step.id, p.provider.kind());
                failures.push(StepFailure {
                    id: p.step.id.clone(),
                    kind: p.provider.kind(),
                    action: p.provider.describe(),
                    error: format!("{e:#}"),
                    hint: "fix the cause, then re-run: convergent steps will be skipped",
                });
                if !continue_on_error {
                    break 'steps;
                }
            }
        }
    }

    println!(
        "\napplied {applied}, already ok {ok_skipped}, failed {}",
        failures.len()
    );
    if !failures.is_empty() {
        print_failures(&failures);
        let report_path = write_failure_report(&failures)?;
        println!("  report: {}", report_path.display());
        if report_issue {
            let repo = issue_repo.unwrap_or_default();
            if repo.is_empty() {
                println!("  --report-issue needs --issue-repo OWNER/NAME");
            } else {
                open_failure_issue(&repo, &failures, &report_path)?;
            }
        }
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

/// Local-first failure report, redacted: no resolved tokens, references,
/// emails or connection strings leave the machine unmasked.
fn write_failure_report(failures: &[StepFailure]) -> Result<PathBuf> {
    use tatu::report::{redact, truncate};
    let dir = journal::expand_home("~/.local/state/tatu/reports");
    std::fs::create_dir_all(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("apply-{ts}.md"));
    let mut body = String::from("# tatu apply failure report\n\n");
    for f in failures {
        body.push_str(&format!(
            "## [{}] {}\n\n- action: {}\n- error: {}\n- hint: {}\n\n",
            f.kind,
            f.id,
            redact(&truncate(&f.action, 80)),
            redact(&f.error),
            f.hint
        ));
    }
    std::fs::write(&path, body)?;
    Ok(path)
}

/// Open a GitHub issue with the redacted report via gh; on any failure,
/// keep it local and print where to paste it.
fn open_failure_issue(repo: &str, failures: &[StepFailure], report_path: &Path) -> Result<()> {
    use tatu::report::redact;
    let title = redact(&format!("tatu apply failed: {} step(s)", failures.len()));
    let body = std::fs::read_to_string(report_path)?;
    let out = exec::run_bin_input(
        "gh",
        &[
            "issue",
            "create",
            "--repo",
            repo,
            "--title",
            &title,
            "--body-file",
            "-",
        ],
        Some(&body),
        Duration::from_secs(30),
    )?;
    if out.success() {
        println!("  issue: {}", out.stdout.trim());
    } else {
        println!(
            "  gh failed (not authenticated?); report is at {} — paste it into https://github.com/{repo}/issues/new",
            report_path.display()
        );
    }
    Ok(())
}

/// `tatu update`: pull latest upstream versions for steps that have a
/// version concept. Missing installs are apply's job; cmd steps never
/// update; brew honours the per-step upgrade policy.
fn update_run(
    path: &Path,
    overlays: &[PathBuf],
    only: Option<&[String]>,
    skip: Option<&[String]>,
    dry_run: bool,
) -> Result<ExitCode> {
    use tatu::provider::UpdateOutcome;
    let (m, summary) = load_layers(path, overlays)?;
    let base = manifest_base(path);
    let planned = plan::resolve(&m, &base, only, skip).map_err(|e| anyhow::anyhow!("{e}"))?;
    print_layers(&summary, planned.len());
    println!(
        "tatu update — {} steps selected (installs nothing, runs no cmd)",
        planned.len()
    );

    let mut updated = 0;
    let mut latest = 0;
    let mut pinned = 0;
    let mut without = 0;
    let mut failures: Vec<StepFailure> = Vec::new();

    for p in &planned {
        let outcome = p.provider.update(dry_run);
        match outcome {
            Ok(UpdateOutcome::NotUpdatable) => {
                without += 1;
                println!("  none      {} ({})", p.step.id, p.provider.kind());
            }
            Ok(UpdateOutcome::Pinned(why)) => {
                pinned += 1;
                println!(
                    "  pinned    {} ({}) — {}",
                    p.step.id,
                    p.provider.kind(),
                    why
                );
            }
            Ok(UpdateOutcome::Latest(why)) => {
                latest += 1;
                println!(
                    "  latest    {} ({}) — {}",
                    p.step.id,
                    p.provider.kind(),
                    why
                );
            }
            Ok(UpdateOutcome::Updated(msg)) if dry_run => {
                updated += 1;
                println!(
                    "  would     {} ({}) — {}",
                    p.step.id,
                    p.provider.kind(),
                    msg
                );
            }
            Ok(UpdateOutcome::Updated(msg)) => {
                updated += 1;
                println!(
                    "  updated   {} ({}) — {}",
                    p.step.id,
                    p.provider.kind(),
                    msg
                );
            }
            Err(e) => {
                println!("  FAIL      {} ({})", p.step.id, p.provider.kind());
                failures.push(StepFailure {
                    id: p.step.id.clone(),
                    kind: p.provider.kind(),
                    action: p.provider.describe(),
                    error: format!("{e:#}"),
                    hint: "update failed; the previous version stays installed",
                });
                break;
            }
        }
    }

    println!(
        "\nupdated {updated}, latest {latest}, pinned {pinned}, {without} without a version concept"
    );
    if !failures.is_empty() {
        print_failures(&failures);
        let report_path = write_failure_report(&failures)?;
        println!("  report: {}", report_path.display());
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

/// `tatu uninstall`: remove what the manifest ships. Ownership is derived
/// from live state — managed markers, exact content match — never from the
/// journal. Diverged files are kept with a reason; brew stays installed
/// unless --packages. Without --yes this is a plan pass: nothing changes.
fn uninstall_run(
    path: &Path,
    overlays: &[PathBuf],
    only: Option<&[String]>,
    skip: Option<&[String]>,
    yes: bool,
    packages: bool,
) -> Result<ExitCode> {
    use tatu::provider::{RemoveOptions, RemoveOutcome};
    let (m, summary) = load_layers(path, overlays)?;
    let base = manifest_base(path);
    let planned = plan::resolve(&m, &base, only, skip).map_err(|e| anyhow::anyhow!("{e}"))?;
    print_layers(&summary, planned.len());
    let opts = RemoveOptions {
        execute: yes,
        packages,
    };
    println!(
        "tatu uninstall — {} steps selected ({})",
        planned.len(),
        if yes {
            "executing"
        } else {
            "plan only; pass --yes to remove"
        }
    );

    let mut removed = 0;
    let mut missing = 0;
    let mut left = 0;
    let mut failures: Vec<StepFailure> = Vec::new();

    for p in &planned {
        match p.provider.remove(&opts) {
            Ok(RemoveOutcome::Removed(what)) => {
                removed += 1;
                println!(
                    "  {}  {} ({}) — {what}",
                    if yes { "removed  " } else { "would    " },
                    p.step.id,
                    p.provider.kind()
                );
            }
            Ok(RemoveOutcome::Missing(why)) => {
                missing += 1;
                println!("  none     {} ({}) — {why}", p.step.id, p.provider.kind());
            }
            Ok(RemoveOutcome::Left(why)) => {
                left += 1;
                println!("  kept     {} ({}) — {why}", p.step.id, p.provider.kind());
            }
            Err(e) => {
                println!("  FAIL     {} ({})", p.step.id, p.provider.kind());
                failures.push(StepFailure {
                    id: p.step.id.clone(),
                    kind: p.provider.kind(),
                    action: p.provider.describe(),
                    error: format!("{e:#}"),
                    hint: "uninstall failed mid-way; re-run after fixing",
                });
                break;
            }
        }
    }

    println!("\n{removed} removable, {missing} nothing on the machine, {left} deliberately kept");
    if !failures.is_empty() {
        print_failures(&failures);
        let report_path = write_failure_report(&failures)?;
        println!("  report: {}", report_path.display());
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

fn doctor(
    manifest_path: &Path,
    overlays: &[PathBuf],
    coverage: bool,
    drift: bool,
    secrets: bool,
    access: bool,
    home: Option<PathBuf>,
) -> Result<ExitCode> {
    println!("tatu doctor");
    let mut problems = 0;
    for bin in [
        "brew", "git", "gh", "op", "claude", "cursor", "python3", "node", "uv",
    ] {
        let probe = format!("command -v {bin}");
        let out = exec::run("sh", &["-c", &probe], Duration::from_secs(10))?;
        if out.success() {
            println!("  {:<8} ok", bin);
        } else {
            println!("  {:<8} MISSING — install it or add it to PATH", bin);
            problems += 1;
        }
    }
    match Manifest::load(manifest_path) {
        Ok(m) => println!(
            "  {:<8} ok (schema_version {}, {} steps)",
            "manifest",
            m.schema_version,
            m.steps.len()
        ),
        Err(e) => {
            println!("  {:<8} ERROR: {e}", "manifest");
            problems += 1;
        }
    }
    let home_env = std::env::var("HOME").unwrap_or_default();
    let local_bin = format!("{home_env}/.local/bin");
    let on_path = std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|p| p == local_bin);
    if on_path {
        println!("  {:<8} ok", "PATH");
    } else {
        println!("  {:<8} MISSING — ~/.local/bin is not on PATH", "PATH");
        problems += 1;
    }
    if coverage {
        println!("  coverage (catalog: docs/surfaces.md)");
        match load_layers(manifest_path, overlays) {
            Ok((m, _)) => {
                let rows = tatu::coverage::report(&m).map_err(|e| anyhow::anyhow!("{e}"))?;
                let mut missing = 0;
                for row in &rows {
                    if row.covered {
                        println!(
                            "    {:<26} ok       {}",
                            row.entry.key,
                            row.covering.join(", ")
                        );
                    } else if row.waived {
                        println!(
                            "    {:<26} waived   (manifest [coverage] waive)",
                            row.entry.key
                        );
                    } else {
                        println!("    {:<26} MISSING  {}", row.entry.key, row.entry.surface);
                        missing += 1;
                    }
                }
                println!("    {} covered, {missing} missing", rows.len() - missing);
                problems += missing;
                if drift {
                    let scan_home = home.unwrap_or_else(|| {
                        PathBuf::from(std::env::var("HOME").unwrap_or_default())
                    });
                    match tatu::coverage::drift(&m, &scan_home) {
                        Ok(rows) if rows.is_empty() => {
                            println!("    drift: no machine items without a step");
                        }
                        Ok(rows) => {
                            println!("    drift: machine items no step targets");
                            for (key, items) in &rows {
                                println!("      {key}:");
                                for i in items {
                                    println!("        {i}");
                                }
                            }
                        }
                        Err(e) => {
                            println!("    ERROR scanning home: {e}");
                            problems += 1;
                        }
                    }
                }
            }
            Err(e) => {
                println!("    ERROR loading manifest layers: {e:#}");
                problems += 1;
            }
        }
    }
    if secrets {
        println!("  secrets (op:// refs and plaintext tokens)");
        match load_layers(manifest_path, overlays) {
            Ok((m, _)) => {
                let base = manifest_base(manifest_path);
                let r = tatu::secrets::doctor_report(&m, &base);
                use tatu::secrets::RefOutcome;
                let ok_refs = r
                    .refs
                    .iter()
                    .filter(|(_, _, o)| matches!(o, RefOutcome::Ok))
                    .count();
                println!("    refs: {ok_refs} ok, {} broken", r.refs.len() - ok_refs);
                for (where_, dot, outcome) in &r.refs {
                    if let RefOutcome::Broken(msg) = outcome {
                        println!(
                            "      broken: {where_} {dot} — {}",
                            tatu::report::redact(msg)
                        );
                    }
                }
                println!("    plaintext: {} value(s)", r.plaintext.len());
                for (where_, dot) in r.plaintext.iter().take(10) {
                    println!("      {where_}: {dot}");
                }
                if r.plaintext.len() > 10 {
                    println!("      ... and {} more", r.plaintext.len() - 10);
                }
                if !r.plaintext.is_empty() {
                    println!(
                        "    move plaintext values to op:// references and keep the manifest repo private"
                    );
                }
                problems += r.problems();
            }
            Err(e) => {
                println!("    ERROR loading manifest layers: {e:#}");
                problems += 1;
            }
        }
    }
    if access {
        println!("  access (identity and logins)");
        let rows = tatu::access::run_checks();
        for row in &rows {
            match &row.status {
                tatu::access::AccessStatus::Ok(what) => {
                    println!("    {:<10} ok        {what}", row.name)
                }
                tatu::access::AccessStatus::Manual(what) => {
                    println!("    {:<10} checklist {what}", row.name)
                }
                tatu::access::AccessStatus::Fail(what) => {
                    println!("    {:<10} MISSING   {what}", row.name);
                }
            }
        }
        problems += rows.iter().filter(|r| r.is_problem()).count();
    }
    Ok(if problems == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
