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
const GIT_TIMEOUT: Duration = Duration::from_secs(120);

pub fn run_submit(
    manifest: &Path,
    overlays: &[PathBuf],
    note: Option<&str>,
    yes: bool,
    repo: Option<&str>,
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
    // machine, not at the receiver's.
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

    let file_ids = file_backed_ids(&parsed);

    if let Some(name) = repo {
        return submit_repo(manifest, &parsed, &file_ids, name, yes);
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
    if !file_ids.is_empty() {
        println!(
            "warning: {} step(s) reference files/ which will NOT ship in a \
             gist; use --repo to include them",
            file_ids.len()
        );
    }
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

/// Ids of steps whose payloads live in `files/` (they need the tree to
/// be useful at the receiver): json_merge/file/dir sources, launchd
/// plists and cmd file references.
fn file_backed_ids(m: &Manifest) -> Vec<&str> {
    m.steps
        .iter()
        .filter_map(|s| match &s.provider {
            Provider::JsonMerge { source, .. }
            | Provider::File { source, .. }
            | Provider::Dir { source, .. }
            | Provider::Launchd { source, .. } => {
                source.starts_with("files/").then_some(s.id.as_str())
            }
            Provider::Cmd { files, .. } => files
                .iter()
                .any(|f| f.starts_with("files/"))
                .then_some(s.id.as_str()),
            _ => None,
        })
        .collect()
}

struct FilesFinding {
    rel: String,
    masked_lines: usize,
}

/// Recursively scan `files/` for text files whose content redaction
/// would change (tokens, emails, op:// refs, connection strings). Every
/// hit is shown to the user before anything ships; shipping with hits
/// requires an explicit confirmation.
fn scan_files_for_findings(dir: &Path, out: &mut Vec<FilesFinding>) -> Result<()> {
    let entries = std::fs::read_dir(dir)
        .with_context(|| format!("failed to read files dir {}", dir.display()))?;
    for entry in entries {
        let path = entry?.path();
        if path.is_dir() {
            scan_files_for_findings(&path, out)?;
            continue;
        }
        let bytes =
            std::fs::read(&path).with_context(|| format!("failed to read {}", path.display()))?;
        if bytes.contains(&0) {
            continue; // binary, nothing to mask
        }
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        let masked = text.lines().filter(|l| report::redact(l) != *l).count();
        if masked > 0 {
            out.push(FilesFinding {
                rel: path
                    .strip_prefix(dir.parent().unwrap_or(dir))
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| path.display().to_string()),
                masked_lines: masked,
            });
        }
    }
    Ok(())
}

/// The repo channel: private GitHub repo carrying manifest + files/.
/// The gist channel cannot ship directory trees; file-backed manifests
/// need this. Everything gate-checked: plaintext-shape scan on files/,
/// explicit confirmation (blocked outright under --yes when findings
/// exist), create-or-update semantics on the repo.
fn submit_repo(
    manifest: &Path,
    parsed: &Manifest,
    file_ids: &[&str],
    name: &str,
    yes: bool,
) -> Result<()> {
    let dir = manifest
        .parent()
        .context("manifest has no parent directory")?;
    let files_dir = dir.join("files");
    if !files_dir.is_dir() {
        println!(
            "note: no files/ directory next to the manifest; the repo will carry the manifest only"
        );
    }

    let mut findings: Vec<FilesFinding> = Vec::new();
    if files_dir.is_dir() {
        scan_files_for_findings(&files_dir, &mut findings)?;
    }

    println!(
        "submit:  {} ({} steps, schema_version {}, {} file-backed)",
        manifest.display(),
        parsed.steps.len(),
        parsed.schema_version,
        file_ids.len()
    );
    if findings.is_empty() {
        println!("redact:  files/ clean (known token/email/op:// shapes)");
    } else {
        println!(
            "redact:  MASKED — {} file(s) contain maskable content (tokens, \
             emails, op:// refs):",
            findings.len()
        );
        for f in findings.iter().take(20) {
            println!("  {} ({} masked line(s))", f.rel, f.masked_lines);
        }
        if findings.len() > 20 {
            println!("  … and {} more", findings.len() - 20);
        }
    }
    println!("target:  private repo on your GitHub account");
    println!(
        "note:    the manifest ships UNREDACTED (receivers need the real \
         values; op:// references are expected and safe)"
    );

    if !findings.is_empty() && yes {
        bail!(
            "{} file(s) contain maskable content; re-run without --yes to \
             review and confirm, or clean them up first",
            findings.len()
        );
    }
    if !yes {
        let msg = if findings.is_empty() {
            "Create the private repo and push?"
        } else {
            "Ship anyway (maskable content listed above)?"
        };
        let ok = inquire::Confirm::new(msg)
            .with_default(false)
            .prompt()
            .with_context(|| "confirmation failed (no interactive terminal? pass --yes)")?;
        if !ok {
            println!("aborted — nothing was sent");
            return Ok(());
        }
    }

    let login = gh_login();
    let version = env!("CARGO_PKG_VERSION");
    let desc = format!(
        "tatu manifest — {login} — {} steps — tatu {version}",
        parsed.steps.len()
    );
    let create = exec::run(
        "gh",
        &["repo", "create", name, "--private", "--description", &desc],
        GH_TIMEOUT,
    )
    .with_context(
        || "failed to run gh (is it installed and on PATH? run `tatu doctor --access`)",
    )?;
    if create.success() {
        // created
    } else if create.stderr.to_lowercase().contains("exists") {
        println!("repo {login}/{name} already exists; pushing an update");
    } else {
        bail!(
            "gh repo create failed (exit {:?}): {}",
            create.code,
            report::stderr_tail(&create.stderr, 300)
        );
    }

    let remote = format!("git@github.com:{login}/{name}.git");
    // Every git call is pinned to the manifest's directory (-C): running
    // in the user's CWD would add and push unrelated files and rewrite
    // an unrelated repo's remote and branch (adversarial review blocker).
    let dir_str = dir.display().to_string();
    let manifest_name = manifest
        .file_name()
        .and_then(|s| s.to_str())
        .context("manifest path has no file name")?;
    let git = |args: &[&str]| {
        let mut full: Vec<String> = vec!["-C".to_string(), dir_str.clone()];
        full.extend(args.iter().map(|s| s.to_string()));
        let refs: Vec<&str> = full.iter().map(|s| s.as_str()).collect();
        exec::run("git", &refs, GIT_TIMEOUT)
            .with_context(|| "failed to run git (is it installed and on PATH?)")
    };
    // git init on an existing repo reinitializes and exits 0.
    git(&["init"])?;
    let remote_add = git(&["remote", "add", "origin", &remote])?;
    if !remote_add.success() {
        git(&["remote", "set-url", "origin", &remote])?;
    }
    // Ship exactly the manifest plus files/ — never `add -A`: the
    // directory may hold unrelated files, notes or state that must not
    // be published.
    if files_dir.is_dir() {
        git(&["add", manifest_name, "files"])?;
    } else {
        git(&["add", manifest_name])?;
    }
    // Update mode: align the local branch to the remote tip so the
    // push fast-forwards instead of dying on non-fast-forward. A fetch
    // failure (fresh empty repo) just skips the alignment.
    let fetch = git(&["fetch", "origin", "main"])?;
    if fetch.success() {
        git(&["reset", "--soft", "FETCH_HEAD"])?;
    }
    git(&["branch", "-M", "main"])?;
    let commit = git(&["commit", "-m", "chore: tatu manifest + sources"])?;
    // "nothing to commit" is git's happy no-op, and it prints to STDOUT
    // (to stderr only with hints); check both.
    if !commit.success()
        && !commit.stdout.contains("nothing to commit")
        && !commit.stderr.contains("nothing to commit")
    {
        bail!(
            "git commit failed (exit {:?}): {}",
            commit.code,
            report::stderr_tail(&commit.stderr, 200)
        );
    }
    let push = git(&["push", "-u", "origin", "main"])?;
    if !push.success() {
        bail!(
            "git push failed (exit {:?}): {}",
            push.code,
            report::stderr_tail(&push.stderr, 300)
        );
    }

    println!("repo:    https://github.com/{login}/{name}");
    println!("receivers: git clone it, then `tatu plan --manifest tatu.toml`");
    println!(
        "to give someone access: gh api -X PUT /repos/{login}/{name}/\
         collaborators/USERNAME -f permission=pull"
    );
    Ok(())
}
