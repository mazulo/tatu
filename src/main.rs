use anyhow::Result;
use clap::{Parser, Subcommand};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use tatu::report::{Row, StepFailure, print_failures, print_rows};
use tatu::{exec, init, journal, manifest::Manifest, plan};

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
    },
    /// Check prerequisites and environment health
    Doctor {
        /// Also audit the manifest against the catalog in docs/surfaces.md
        #[arg(long)]
        coverage: bool,
        /// With --coverage: also list machine items no step targets
        #[arg(long, requires = "coverage")]
        drift: bool,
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
        Command::Doctor {
            coverage,
            drift,
            home,
        } => doctor(&cli.manifest, &cli.overlays, coverage, drift, home),
        Command::Init { force, all, dump } => {
            init::run_init(&cli.manifest, force, all, dump)?;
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
        } => apply(
            &cli.manifest,
            &cli.overlays,
            only.as_deref(),
            skip.as_deref(),
            dry_run,
            yes,
            continue_on_error,
            force,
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
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

fn doctor(
    manifest_path: &Path,
    overlays: &[PathBuf],
    coverage: bool,
    drift: bool,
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
    Ok(if problems == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
