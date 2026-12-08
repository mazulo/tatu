//! `tatu init`: scan this machine and interactively compose a manifest.
//!
//! The builder half of the tool: `plan`/`apply` converge a machine to a
//! manifest; `init` turns a real machine INTO one. It inventories brew,
//! Claude Code plugins and MCP servers, shows one checkbox list per
//! category (space to toggle, enter to confirm) and writes only the marked
//! items as steps. `--all` skips the prompts for scripting; MCP sources
//! carry the current env values, so tatu scans them and prints caveats —
//! keeping the manifest repo private is the owner's responsibility.

use crate::exec;
use crate::fsutil;
use crate::journal::expand_home;
use crate::providers::claude::ClaudePaths;
use anyhow::{Context, Result, bail};
use inquire::MultiSelect;
use serde_json::Value;
use std::collections::HashSet;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Everything findable on this machine that tatu can express as steps.
#[derive(Debug, Default, serde::Serialize)]
pub struct Inventory {
    pub taps: Vec<String>,
    /// Formulae installed on request (`brew leaves -r`) — the curated set.
    pub formulae: Vec<String>,
    pub casks: Vec<String>,
    /// (name, repo) from ~/.claude/settings.json extraKnownMarketplaces.
    pub marketplaces: Vec<(String, String)>,
    /// (plugin, marketplace, enabled) from installed_plugins + settings.
    pub plugins: Vec<(String, String, bool)>,
    pub claude_mcp: Vec<String>,
    pub cursor_mcp: Vec<String>,
    /// Config content: (name, absolute path) of files and personal skill
    /// directories. Real entries only — symlinks and plugin-synced roots
    /// are skipped (plugins and repos model those).
    pub cursor_rules: Vec<(String, PathBuf)>,
    pub cursor_commands: Vec<(String, PathBuf)>,
    pub claude_commands: Vec<(String, PathBuf)>,
    pub cursor_skills: Vec<(String, PathBuf)>,
    pub claude_skills: Vec<(String, PathBuf)>,
    /// Hook scripts (real files): the automations a setup runs on.
    pub cursor_hook_scripts: Vec<(String, PathBuf)>,
    pub claude_hook_scripts: Vec<(String, PathBuf)>,
    /// Hook registries: full ~/.cursor/hooks.json content and the "hooks"
    /// subtree of ~/.claude/settings.json (None when absent/empty).
    pub cursor_hooks_json: Option<Value>,
    pub claude_settings_hooks: Option<Value>,
    /// Custom agents (source of truth: ~/.claude/agents; the cursor copy
    /// is a sync-script mirror, never modeled directly).
    pub claude_agents: Vec<(String, PathBuf)>,
    /// Instruction files imported by CLAUDE.md (hard dependency of it).
    pub claude_instructions: Vec<(String, PathBuf)>,
    pub claude_md: bool,
    /// launchd agents: (label, plist path) in ~/Library/LaunchAgents.
    pub launchd_agents: Vec<(String, PathBuf)>,
    /// Non-comment crontab lines (the watchdog/automation family).
    pub crontab: Vec<String>,
    /// Entries the collectors skip (path, reason) — reported, never silent.
    pub skipped: Vec<(String, String)>,
}
#[derive(Debug, Default)]
pub struct Selection {
    pub taps: Vec<String>,
    pub formulae: Vec<String>,
    pub casks: Vec<String>,
    pub marketplaces: Vec<(String, String)>,
    pub plugins: Vec<(String, String, bool)>,
    pub claude_mcp: Vec<String>,
    pub cursor_mcp: Vec<String>,
    pub cursor_rules: Vec<(String, PathBuf)>,
    pub cursor_commands: Vec<(String, PathBuf)>,
    pub claude_commands: Vec<(String, PathBuf)>,
    pub cursor_skills: Vec<(String, PathBuf)>,
    pub claude_skills: Vec<(String, PathBuf)>,
    pub cursor_hook_scripts: Vec<(String, PathBuf)>,
    pub claude_hook_scripts: Vec<(String, PathBuf)>,
    pub cursor_hooks_json: bool,
    pub claude_settings_hooks: bool,
    pub claude_agents: Vec<(String, PathBuf)>,
    pub claude_instructions: Vec<(String, PathBuf)>,
    pub claude_md: bool,
    pub launchd_agents: Vec<(String, PathBuf)>,
    pub crontab_entries: Vec<String>,
    /// Present when ~/.cursor/scripts/sync-claude-assets.py exists — the
    /// mirror generator for cursor agents.
    pub sync_script: Option<PathBuf>,
}

pub fn collect() -> Result<Inventory> {
    let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_default();
    let mut inv = collect_from(&home)?;

    inv.taps = exec::run("brew", &["tap"], Duration::from_secs(60))?
        .stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    inv.formulae = exec::run("brew", &["leaves", "-r"], Duration::from_secs(60))?
        .stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    inv.casks = exec::run("brew", &["list", "--cask", "-1"], Duration::from_secs(60))?
        .stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();

    let paths = ClaudePaths::from_env();
    let settings = read_json(&paths.settings)?.unwrap_or(Value::Null);
    let installed = read_json(&paths.installed)?.unwrap_or(Value::Null);

    let mut marketplaces = Vec::new();
    if let Some(map) = settings
        .get("extraKnownMarketplaces")
        .and_then(|v| v.as_object())
    {
        for (name, entry) in map {
            let repo = entry
                .pointer("/source/repo")
                .and_then(|r| r.as_str())
                .unwrap_or("");
            marketplaces.push((name.clone(), repo.to_string()));
        }
    }
    let mut plugins = Vec::new();
    if let Some(map) = installed.pointer("/plugins").and_then(|v| v.as_object()) {
        for id in map.keys() {
            if let Some((plugin, marketplace)) = id.split_once('@') {
                let enabled = settings
                    .pointer("/enabledPlugins")
                    .and_then(|e| e.get(id))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                plugins.push((plugin.to_string(), marketplace.to_string(), enabled));
            }
        }
    }
    inv.marketplaces = marketplaces;
    inv.plugins = plugins;

    // User crontab (the watchdog/automation family).
    if let Ok(out) = exec::run("crontab", &["-l"], Duration::from_secs(15))
        && out.success()
    {
        inv.crontab = out
            .stdout
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| l.to_string())
            .collect();
    }

    Ok(inv)
}

/// Filesystem-only inventory from a home directory — every config surface
/// that is a file/dir. `collect` adds the shell-state parts (brew, plugin
/// registries, crontab) on top. Being home-parameterized is what makes the
/// coverage test possible: a fixture home exercises every surface without
/// env mutation or external binaries.
pub fn collect_from(home: &Path) -> Result<Inventory> {
    let mut inv = Inventory {
        claude_mcp: server_names(&home.join(".claude.json")),
        cursor_mcp: server_names(&home.join(".cursor/mcp.json")),
        cursor_rules: md_files(&home.join(".cursor/rules")),
        cursor_commands: md_files(&home.join(".cursor/commands")),
        claude_commands: md_files(&home.join(".claude/commands")),
        cursor_skills: skill_dirs(&home.join(".cursor/skills")),
        claude_skills: skill_dirs(&home.join(".claude/skills")),
        cursor_hook_scripts: script_files(&home.join(".cursor/hooks")),
        claude_hook_scripts: script_files(&home.join(".claude/hooks")),
        cursor_hooks_json: read_json(&home.join(".cursor/hooks.json"))
            .ok()
            .flatten()
            .filter(|v| !v.is_null()),
        claude_settings_hooks: read_json(&home.join(".claude/settings.json"))
            .ok()
            .flatten()
            .and_then(|s| s.get("hooks").cloned())
            .filter(|h| !h.is_null()),
        claude_agents: md_files(&home.join(".claude/agents")),
        claude_instructions: md_files(&home.join(".claude/instructions")),
        claude_md: home.join(".claude/CLAUDE.md").is_file(),
        launchd_agents: plist_files(&home.join("Library/LaunchAgents")),
        ..Inventory::default()
    };

    // Skipped entries are reported, never silent (adversarial-review rule).
    let mut skipped: Vec<(String, String)> = Vec::new();
    for (dir, what) in [
        (".cursor/rules", "rule"),
        (".cursor/commands", "command"),
        (".claude/commands", "command"),
        (".claude/agents", "agent"),
        (".claude/instructions", "instruction"),
        (".cursor/hooks", "hook script"),
        (".claude/hooks", "hook script"),
    ] {
        for name in symlink_names(&home.join(dir)) {
            skipped.push((
                format!("{dir}/{name}"),
                format!("symlinked {what} (plugin-owned)"),
            ));
        }
    }
    for host_dir in [".cursor/skills", ".claude/skills"] {
        for name in symlink_skill_dirs(&home.join(host_dir)) {
            skipped.push((
                format!("{host_dir}/{name}"),
                "symlinked skill (sync or plugin)".to_string(),
            ));
        }
    }
    inv.skipped = skipped;

    Ok(inv)
}

/// `.mdc`/`.md` files in a config directory, real files only (no symlinks).
fn md_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let is_real_file = p.is_file()
                && std::fs::symlink_metadata(&p)
                    .map(|m| !m.file_type().is_symlink())
                    .unwrap_or(false);
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_real_file && (name.ends_with(".mdc") || name.ends_with(".md")) {
                out.push((name, p));
            }
        }
    }
    out.sort();
    out
}

/// Real files (any extension, no symlinks) in a directory — hook scripts.
fn script_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let is_real_file = p.is_file()
                && std::fs::symlink_metadata(&p)
                    .map(|m| !m.file_type().is_symlink())
                    .unwrap_or(false);
            if is_real_file {
                out.push((entry.file_name().to_string_lossy().into_owned(), p));
            }
        }
    }
    out.sort();
    out
}

/// launchd agent plists: (label, path) — the label is the filename stem,
/// which launchd requires to match the plist's Label key.
fn plist_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("plist") {
                let label = p.file_stem().map(|s| s.to_string_lossy().into_owned());
                if let Some(label) = label {
                    out.push((label, p));
                }
            }
        }
    }
    out.sort();
    out
}

/// Symlinked top-level entries in a config directory — skipped by the
/// real-file collectors, reported so the user knows they exist.
fn symlink_names(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let is_symlink = std::fs::symlink_metadata(&p)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false);
            if is_symlink {
                out.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    out.sort();
    out
}

/// Symlinked skill dirs (skill_dirs excludes them; this reports them).
fn symlink_skill_dirs(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let is_symlink = std::fs::symlink_metadata(&p)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false);
            if is_symlink {
                out.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    out.sort();
    out
}
/// Personal skill directories: real dirs (not symlinks) with a SKILL.md at
/// the top. Plugin-synced roots (claude-user, claude-synced, ...) are
/// symlinked by the sync script and fall out via the symlink check.
fn skill_dirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let is_real_dir = p.is_dir()
                && std::fs::symlink_metadata(&p)
                    .map(|m| !m.file_type().is_symlink())
                    .unwrap_or(false);
            if is_real_dir && p.join("SKILL.md").is_file() {
                out.push((entry.file_name().to_string_lossy().into_owned(), p));
            }
        }
    }
    out.sort();
    out
}

fn read_json(path: &Path) -> Result<Option<Value>> {
    match std::fs::read_to_string(path) {
        Ok(s) => {
            Ok(Some(serde_json::from_str(&s).with_context(|| {
                format!("{} is not valid JSON", path.display())
            })?))
        }
        Err(_) if !path.exists() => Ok(None),
        Err(e) => bail!("cannot read {}: {e}", path.display()),
    }
}

fn server_names(path: &Path) -> Vec<String> {
    read_json(path)
        .ok()
        .flatten()
        .and_then(|v| {
            v.pointer("/mcpServers")
                .and_then(|s| s.as_object())
                .cloned()
        })
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default()
}

fn pick(prompt: &str, items: &[String], defaults: &[bool]) -> Result<Vec<usize>> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let prechecked: Vec<usize> = defaults
        .iter()
        .enumerate()
        .filter(|(_, d)| **d)
        .map(|(i, _)| i)
        .collect();
    let sel = MultiSelect::new(prompt, items.to_vec())
        .with_page_size(15)
        .with_default(&prechecked)
        .with_help_message(
            "type to filter | space: toggle | -> select all | <- clear all | enter: confirm",
        )
        .raw_prompt()
        .context("multi-select failed (need a terminal; use --all to skip prompts)")?;
    Ok(sel.into_iter().map(|o| o.index).collect())
}

pub fn run_init(manifest: &Path, force: bool, all: bool, dump: bool) -> Result<()> {
    if manifest.exists() && !force && !dump {
        bail!(
            "{} already exists; pass --force to overwrite it",
            manifest.display()
        );
    }
    let inv = collect()?;
    if dump {
        println!("{}", serde_json::to_string_pretty(&inv)?);
        return Ok(());
    }
    println!(
        "inventory: {} taps, {} formulae, {} casks, {} marketplaces, {} plugins, {} claude mcp servers, {} cursor mcp servers, {} cursor rules, {} cursor commands, {} claude commands, {} cursor skills, {} claude skills, {} cursor hook scripts, {} claude hook scripts, cursor hooks.json: {}, claude settings hooks: {}, {} claude agents, {} instructions, CLAUDE.md: {}, {} launchd agents, {} crontab entries, {} skipped entries",
        inv.taps.len(),
        inv.formulae.len(),
        inv.casks.len(),
        inv.marketplaces.len(),
        inv.plugins.len(),
        inv.claude_mcp.len(),
        inv.cursor_mcp.len(),
        inv.cursor_rules.len(),
        inv.cursor_commands.len(),
        inv.claude_commands.len(),
        inv.cursor_skills.len(),
        inv.claude_skills.len(),
        inv.cursor_hook_scripts.len(),
        inv.claude_hook_scripts.len(),
        if inv.cursor_hooks_json.is_some() {
            "yes"
        } else {
            "no"
        },
        if inv.claude_settings_hooks.is_some() {
            "yes"
        } else {
            "no"
        },
        inv.claude_agents.len(),
        inv.claude_instructions.len(),
        if inv.claude_md { "yes" } else { "no" },
        inv.launchd_agents.len(),
        inv.crontab.len(),
        inv.skipped.len()
    );
    for (path, reason) in inv.skipped.iter().take(8) {
        println!("  skipped: {path} ({reason})");
    }
    if inv.skipped.len() > 8 {
        println!("  ... and {} more skipped entries", inv.skipped.len() - 8);
    }

    let sel = if all {
        Selection {
            taps: inv.taps.clone(),
            formulae: inv.formulae.clone(),
            casks: inv.casks.clone(),
            marketplaces: inv.marketplaces.clone(),
            plugins: inv.plugins.clone(),
            claude_mcp: inv.claude_mcp.clone(),
            cursor_mcp: inv.cursor_mcp.clone(),
            cursor_rules: inv.cursor_rules.clone(),
            cursor_commands: inv.cursor_commands.clone(),
            claude_commands: inv.claude_commands.clone(),
            cursor_skills: inv.cursor_skills.clone(),
            claude_skills: inv.claude_skills.clone(),
            cursor_hook_scripts: inv.cursor_hook_scripts.clone(),
            claude_hook_scripts: inv.claude_hook_scripts.clone(),
            cursor_hooks_json: inv.cursor_hooks_json.is_some(),
            claude_settings_hooks: inv.claude_settings_hooks.is_some(),
            claude_agents: inv.claude_agents.clone(),
            claude_instructions: inv.claude_instructions.clone(),
            claude_md: inv.claude_md,
            launchd_agents: inv.launchd_agents.clone(),
            crontab_entries: inv.crontab.clone(),
            sync_script: None,
        }
    } else if !std::io::stdin().is_terminal() {
        bail!("no terminal for the picker; run from an interactive shell or pass --all")
    } else {
        let taps = pick_indices(
            &inv.taps,
            &pick("brew taps", &inv.taps, &vec![true; inv.taps.len()])?,
        );
        let formulae = pick_indices(
            &inv.formulae,
            &pick(
                "brew formulae",
                &inv.formulae,
                &vec![true; inv.formulae.len()],
            )?,
        );
        let casks = pick_indices(
            &inv.casks,
            &pick("brew casks", &inv.casks, &vec![true; inv.casks.len()])?,
        );
        let marketplaces = pick_pairs(
            &inv.marketplaces,
            &pick(
                "claude marketplaces",
                &pair_labels(&inv.marketplaces),
                &vec![true; inv.marketplaces.len()],
            )?,
        );
        let plugin_defaults: Vec<bool> = inv.plugins.iter().map(|p| p.2).collect();
        let plugins = pick_triples(
            &inv.plugins,
            &pick(
                "claude plugins",
                &triple_labels(&inv.plugins),
                &plugin_defaults,
            )?,
        );
        if !inv.claude_mcp.is_empty() || !inv.cursor_mcp.is_empty() {
            println!(
                "  note: mcp sources are written with current env values — keep the manifest repo private"
            );
        }
        let claude_mcp = pick_indices(
            &inv.claude_mcp,
            &pick(
                "claude mcp servers",
                &inv.claude_mcp,
                &vec![false; inv.claude_mcp.len()],
            )?,
        );
        let cursor_mcp = pick_indices(
            &inv.cursor_mcp,
            &pick(
                "cursor mcp servers",
                &inv.cursor_mcp,
                &vec![false; inv.cursor_mcp.len()],
            )?,
        );
        let cursor_rules = pick_paths(
            &inv.cursor_rules,
            &pick(
                "cursor rules (~/.cursor/rules)",
                &name_labels(&inv.cursor_rules),
                &vec![true; inv.cursor_rules.len()],
            )?,
        );
        let cursor_commands = pick_paths(
            &inv.cursor_commands,
            &pick(
                "cursor commands (~/.cursor/commands)",
                &name_labels(&inv.cursor_commands),
                &vec![true; inv.cursor_commands.len()],
            )?,
        );
        let claude_commands = pick_paths(
            &inv.claude_commands,
            &pick(
                "claude commands (~/.claude/commands)",
                &name_labels(&inv.claude_commands),
                &vec![true; inv.claude_commands.len()],
            )?,
        );
        let cursor_skills = pick_paths(
            &inv.cursor_skills,
            &pick(
                "cursor skills (~/.cursor/skills, personal)",
                &name_labels(&inv.cursor_skills),
                &vec![true; inv.cursor_skills.len()],
            )?,
        );
        let claude_skills = pick_paths(
            &inv.claude_skills,
            &pick(
                "claude skills (~/.claude/skills, personal)",
                &name_labels(&inv.claude_skills),
                &vec![true; inv.claude_skills.len()],
            )?,
        );
        let cursor_hook_scripts = pick_paths(
            &inv.cursor_hook_scripts,
            &pick(
                "cursor hook scripts (~/.cursor/hooks)",
                &name_labels(&inv.cursor_hook_scripts),
                &vec![true; inv.cursor_hook_scripts.len()],
            )?,
        );
        let claude_hook_scripts = pick_paths(
            &inv.claude_hook_scripts,
            &pick(
                "claude hook scripts (~/.claude/hooks)",
                &name_labels(&inv.claude_hook_scripts),
                &vec![true; inv.claude_hook_scripts.len()],
            )?,
        );
        let cursor_hooks_json = if inv.cursor_hooks_json.is_some() {
            !pick(
                "include cursor hooks.json (hook registry)",
                &["yes".to_string()],
                &[true],
            )?
            .is_empty()
        } else {
            false
        };
        let claude_settings_hooks = if inv.claude_settings_hooks.is_some() {
            !pick(
                "include claude settings hooks (settings.json hooks section)",
                &["yes".to_string()],
                &[true],
            )?
            .is_empty()
        } else {
            false
        };
        let claude_agents = pick_paths(
            &inv.claude_agents,
            &pick(
                "claude agents (~/.claude/agents — source of truth; cursor copy is synced)",
                &name_labels(&inv.claude_agents),
                &vec![true; inv.claude_agents.len()],
            )?,
        );
        let claude_instructions = pick_paths(
            &inv.claude_instructions,
            &pick(
                "claude instructions (~/.claude/instructions — imported by CLAUDE.md)",
                &name_labels(&inv.claude_instructions),
                &vec![true; inv.claude_instructions.len()],
            )?,
        );
        let claude_md = if inv.claude_md {
            !pick("include ~/.claude/CLAUDE.md", &["yes".to_string()], &[true])?.is_empty()
        } else {
            false
        };
        let launchd_agents = pick_paths(
            &inv.launchd_agents,
            &pick(
                "launchd agents (~/Library/LaunchAgents)",
                &name_labels(&inv.launchd_agents),
                &vec![true; inv.launchd_agents.len()],
            )?,
        );
        let crontab_entries = pick_strings(
            &inv.crontab,
            &pick(
                "crontab entries (managed inside a marked tatu block)",
                &inv.crontab,
                &vec![true; inv.crontab.len()],
            )?,
        );
        Selection {
            taps,
            formulae,
            casks,
            marketplaces,
            plugins,
            claude_mcp,
            cursor_mcp,
            cursor_rules,
            cursor_commands,
            claude_commands,
            cursor_skills,
            claude_skills,
            cursor_hook_scripts,
            claude_hook_scripts,
            cursor_hooks_json,
            claude_settings_hooks,
            claude_agents,
            claude_instructions,
            claude_md,
            launchd_agents,
            crontab_entries,
            sync_script: None,
        }
    };

    // The sync script (when it exists) mirrors agents into cursor.
    let sync_script_path = expand_home("~/.cursor/scripts/sync-claude-assets.py");
    let mut sel = sel;
    if !sel.claude_agents.is_empty() && sync_script_path.is_file() {
        sel.sync_script = Some(sync_script_path);
    }
    for e in &sel.crontab_entries {
        if e.contains("://") && e.contains('@') {
            println!("  ! cron entry may embed credentials in a URL: {e}");
        }
    }

    let toml_text = render(&sel);
    fsutil::atomic_write(manifest, toml_text.as_bytes())?;

    let files_dir = manifest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join("files"))
        .unwrap_or_else(|| Path::new("files").to_path_buf());
    if !sel.claude_mcp.is_empty() {
        write_mcp_source(
            &files_dir,
            "claude-mcp.json",
            &expand_home("~/.claude.json"),
            &sel.claude_mcp,
        )?;
    }
    if !sel.cursor_mcp.is_empty() {
        write_mcp_source(
            &files_dir,
            "cursor-mcp.json",
            &expand_home("~/.cursor/mcp.json"),
            &sel.cursor_mcp,
        )?;
    }
    copy_config_sources(&files_dir, &sel)?;

    println!(
        "\nwrote {} ({} steps){}",
        manifest.display(),
        toml::from_str::<crate::manifest::Manifest>(&toml_text)
            .map(|m| m.steps.len())
            .unwrap_or(0),
        if sel.claude_mcp.is_empty() && sel.cursor_mcp.is_empty() {
            String::new()
        } else {
            format!(
                " + {} mcp source file(s)",
                usize::from(!sel.claude_mcp.is_empty()) + usize::from(!sel.cursor_mcp.is_empty())
            )
        }
    );
    println!(
        "next: `tatu plan --manifest {}` to review, then `tatu apply`",
        manifest.display()
    );
    Ok(())
}

type NamedPath = (String, PathBuf);

/// Copy the chosen rules/commands/skills into the manifest repo so the
/// generated steps' `source` paths resolve. This is the moment the manifest
/// repo becomes the source of truth for config content.
fn copy_config_sources(files_dir: &Path, s: &Selection) -> Result<()> {
    let file_groups: [(&str, &str, &[NamedPath]); 3] = [
        ("cursor", "rules", &s.cursor_rules),
        ("cursor", "commands", &s.cursor_commands),
        ("claude", "commands", &s.claude_commands),
    ];
    for (host, kind, entries) in file_groups {
        let dir = files_dir.join(format!("{host}-{kind}"));
        for (name, src) in entries {
            std::fs::create_dir_all(&dir)?;
            std::fs::copy(src, dir.join(name))
                .with_context(|| format!("copy {} failed", src.display()))?;
        }
    }
    for (host, skills) in [("cursor", &s.cursor_skills), ("claude", &s.claude_skills)] {
        let dir = files_dir.join("skills").join(host);
        for (name, src) in skills {
            crate::providers::dir::copy_tree(src, &dir.join(name))?;
        }
    }
    for (host, scripts) in [
        ("cursor", &s.cursor_hook_scripts),
        ("claude", &s.claude_hook_scripts),
    ] {
        let dir = files_dir.join(format!("{host}-hooks"));
        for (name, src) in scripts {
            std::fs::create_dir_all(&dir)?;
            std::fs::copy(src, dir.join(name))
                .with_context(|| format!("copy {} failed", src.display()))?;
        }
    }
    if s.cursor_hooks_json {
        let src = expand_home("~/.cursor/hooks.json");
        let content = std::fs::read_to_string(&src)
            .with_context(|| format!("copy {} failed", src.display()))?;
        fsutil::atomic_write(&files_dir.join("cursor-hooks.json"), content.as_bytes())?;
    }
    if s.claude_settings_hooks {
        let settings =
            read_json(&ClaudePaths::from_env().settings)?.context("claude settings unreadable")?;
        let subtree = serde_json::json!({ "hooks": settings.get("hooks") });
        fsutil::atomic_write(
            &files_dir.join("claude-settings-hooks.json"),
            &serde_json::to_vec_pretty(&subtree)?,
        )?;
    }
    for (dir_name, entries) in [
        ("claude-agents", &s.claude_agents),
        ("claude-instructions", &s.claude_instructions),
    ] {
        let dir = files_dir.join(dir_name);
        for (name, src) in entries {
            std::fs::create_dir_all(&dir)?;
            std::fs::copy(src, dir.join(name))
                .with_context(|| format!("copy {} failed", src.display()))?;
        }
    }
    if s.claude_md {
        let dir = files_dir.join("claude");
        std::fs::create_dir_all(&dir)?;
        std::fs::copy(expand_home("~/.claude/CLAUDE.md"), dir.join("CLAUDE.md"))?;
    }
    if let Some(sync) = &s.sync_script {
        let dir = files_dir.join("cursor-scripts");
        std::fs::create_dir_all(&dir)?;
        std::fs::copy(sync, dir.join("sync-claude-assets.py"))
            .with_context(|| format!("copy {} failed", sync.display()))?;
    }
    if !s.launchd_agents.is_empty() {
        let dir = files_dir.join("launchd");
        std::fs::create_dir_all(&dir)?;
        let user = std::env::var("USER").unwrap_or_default();
        for (label, src) in &s.launchd_agents {
            let text = std::fs::read_to_string(src)
                .with_context(|| format!("read {} failed", src.display()))?;
            let templated = text.replace(&format!("/Users/{user}"), "$HOME");
            if templated != text {
                println!("  ! launchd {label}: /Users/{user} templated to $HOME");
            }
            fsutil::atomic_write(&dir.join(format!("{label}.plist")), templated.as_bytes())?;
        }
    }
    Ok(())
}

fn pick_indices(all: &[String], chosen: &[usize]) -> Vec<String> {
    chosen.iter().map(|&i| all[i].clone()).collect()
}
fn pick_pairs(all: &[(String, String)], chosen: &[usize]) -> Vec<(String, String)> {
    chosen.iter().map(|&i| all[i].clone()).collect()
}
fn pick_triples(all: &[(String, String, bool)], chosen: &[usize]) -> Vec<(String, String, bool)> {
    chosen.iter().map(|&i| all[i].clone()).collect()
}
fn pick_paths(all: &[(String, PathBuf)], chosen: &[usize]) -> Vec<(String, PathBuf)> {
    chosen.iter().map(|&i| all[i].clone()).collect()
}
fn pick_strings(all: &[String], chosen: &[usize]) -> Vec<String> {
    chosen.iter().map(|&i| all[i].clone()).collect()
}
fn name_labels(v: &[(String, PathBuf)]) -> Vec<String> {
    v.iter().map(|(n, _)| n.clone()).collect()
}
fn pair_labels(v: &[(String, String)]) -> Vec<String> {
    v.iter().map(|(n, r)| format!("{n} ({r})")).collect()
}
fn triple_labels(v: &[(String, String, bool)]) -> Vec<String> {
    v.iter()
        .map(|(p, m, e)| format!("{p}@{m} {}", if *e { "[enabled]" } else { "[disabled]" }))
        .collect()
}

/// Extract the chosen mcpServers subtree from a live config file content.
pub fn filter_servers(config: &Value, chosen: &[String]) -> Value {
    let mut out = serde_json::Map::new();
    if let Some(servers) = config.pointer("/mcpServers").and_then(|s| s.as_object()) {
        for name in chosen {
            if let Some(srv) = servers.get(name) {
                out.insert(name.clone(), srv.clone());
            }
        }
    }
    Value::Object(serde_json::Map::from_iter([(
        "mcpServers".to_string(),
        Value::Object(out),
    )]))
}

fn write_mcp_source(dir: &Path, file: &str, config_path: &Path, chosen: &[String]) -> Result<()> {
    let config = read_json(config_path)?.context("mcp config file unreadable")?;
    let filtered = filter_servers(&config, chosen);
    let mut caveats = Vec::new();
    crate::secrets::scan(&filtered, "", &mut caveats);
    fsutil::atomic_write(&dir.join(file), &serde_json::to_vec_pretty(&filtered)?)?;
    for c in &caveats {
        println!("  ! {file}: plaintext-looking secret at {c}");
    }
    if !caveats.is_empty() {
        println!("  ! {file}: keep the manifest repo private; M2 moves these to op:// references");
    }
    Ok(())
}

// --- rendering ---------------------------------------------------------------

fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn toml_str(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// Unique-ify step ids: first come first served, later collisions get -2, -3.
fn unique(base: String, seen: &mut HashSet<String>) -> String {
    let mut candidate = base.clone();
    let mut n = 2;
    while seen.contains(&candidate) {
        candidate = format!("{base}-{n}");
        n += 1;
    }
    seen.insert(candidate.clone());
    candidate
}

pub fn render(s: &Selection) -> String {
    let mut out = String::new();
    let mut seen: HashSet<String> = HashSet::new();

    out.push_str("# Generated by `tatu init` — review, prune, and version it.\n");
    out.push_str("# Personal deltas belong in an overlay file (--overlay FILE).\n");
    out.push_str("# mcp source files carry current env values: keep this repo private.\n\n");
    out.push_str("schema_version = 1\n\n");

    if !s.taps.is_empty() || !s.formulae.is_empty() || !s.casks.is_empty() {
        out.push_str("# --- brew ---\n\n");
        for tap in &s.taps {
            let id = unique(format!("tap-{}", slug(tap)), &mut seen);
            out.push_str(&format!(
                "[[step]]\nid = {}\ngroup = \"brew\"\nprovider = \"brew_tap\"\nname = {}\n\n",
                toml_str(&id),
                toml_str(tap)
            ));
        }
        for f in &s.formulae {
            let id = unique(format!("pkg-{}", slug(f)), &mut seen);
            // tap-qualified formulae depend on their tap when it was selected
            let after = match f.rfind('/').map(|pos| &f[..pos]) {
                Some(tap_candidate) if s.taps.iter().any(|t| t == tap_candidate) => {
                    format!("after = [\"tap-{}\"]\n", slug(tap_candidate))
                }
                _ => String::new(),
            };
            out.push_str(&format!(
                "[[step]]\nid = {}\ngroup = \"brew\"\nprovider = \"brew_pkg\"\nname = {}\n{after}\n",
                toml_str(&id),
                toml_str(f)
            ));
        }
        for c in &s.casks {
            let id = unique(format!("cask-{}", slug(c)), &mut seen);
            out.push_str(&format!(
                "[[step]]\nid = {}\ngroup = \"brew\"\nprovider = \"cask\"\nname = {}\n\n",
                toml_str(&id),
                toml_str(c)
            ));
        }
    }

    if !s.marketplaces.is_empty() || !s.plugins.is_empty() {
        out.push_str("# --- claude ---\n\n");
        for (name, repo) in &s.marketplaces {
            let id = unique(format!("mp-{}", slug(name)), &mut seen);
            out.push_str(&format!(
                "[[step]]\nid = {}\ngroup = \"claude\"\nprovider = \"claude_marketplace\"\nrepo = {}\nname = {}\n\n",
                toml_str(&id),
                toml_str(repo),
                toml_str(name)
            ));
        }
        for (plugin, marketplace, enabled) in &s.plugins {
            let mp_selected = s.marketplaces.iter().any(|(n, _)| n == marketplace);
            let after = if mp_selected {
                format!("after = [\"mp-{}\"]\n", slug(marketplace))
            } else {
                String::new()
            };
            let id = unique(format!("plugin-{}", slug(plugin)), &mut seen);
            out.push_str(&format!(
                "[[step]]\nid = {}\ngroup = \"claude\"\nprovider = \"claude_plugin\"\nplugin = {}\nmarketplace = {}\nenable = {}\n{after}\n",
                toml_str(&id),
                toml_str(plugin),
                toml_str(marketplace),
                enabled
            ));
        }
    }

    if !s.claude_mcp.is_empty() {
        out.push_str("# --- mcp ---\n\n");
        out.push_str(
            "[[step]]\nid = \"mcp-claude\"\ngroup = \"mcp\"\nprovider = \"json_merge\"\ntarget = \"~/.claude.json\"\nsource = \"files/claude-mcp.json\"\n\n",
        );
    }
    if !s.cursor_mcp.is_empty() {
        out.push_str(
            "[[step]]\nid = \"mcp-cursor\"\ngroup = \"mcp\"\nprovider = \"json_merge\"\ntarget = \"~/.cursor/mcp.json\"\nsource = \"files/cursor-mcp.json\"\n\n",
        );
    }

    if !s.cursor_rules.is_empty() || !s.cursor_commands.is_empty() || !s.claude_commands.is_empty()
    {
        out.push_str("# --- config: rules and commands ---\n\n");
        for (name, _) in &s.cursor_rules {
            let id = unique(format!("rule-cursor-{}", slug(name)), &mut seen);
            out.push_str(&format!(
                "[[step]]\nid = {}\ngroup = \"rules\"\nprovider = \"file\"\nsource = {}\ntarget = {}\nmode = \"whole\"\nforce = true\n\n",
                toml_str(&id),
                toml_str(&format!("files/cursor-rules/{name}")),
                toml_str(&format!("~/.cursor/rules/{name}"))
            ));
        }
        for (host, entries) in [
            ("cursor", &s.cursor_commands),
            ("claude", &s.claude_commands),
        ] {
            for (name, _) in entries {
                let id = unique(format!("command-{host}-{}", slug(name)), &mut seen);
                out.push_str(&format!(
                    "[[step]]\nid = {}\ngroup = \"commands\"\nprovider = \"file\"\nsource = {}\ntarget = {}\nmode = \"whole\"\nforce = true\n\n",
                    toml_str(&id),
                    toml_str(&format!("files/{host}-commands/{name}")),
                    toml_str(&format!("~/.{host}/commands/{name}"))
                ));
            }
        }
    }

    if !s.cursor_skills.is_empty() || !s.claude_skills.is_empty() {
        out.push_str("# --- config: personal skills ---\n\n");
        for (host, skills) in [("cursor", &s.cursor_skills), ("claude", &s.claude_skills)] {
            for (name, _) in skills {
                let id = unique(format!("skill-{host}-{}", slug(name)), &mut seen);
                out.push_str(&format!(
                    "[[step]]\nid = {}\ngroup = \"skills\"\nprovider = \"dir\"\nsource = {}\ntarget = {}\n\n",
                    toml_str(&id),
                    toml_str(&format!("files/skills/{host}/{name}")),
                    toml_str(&format!("~/.{host}/skills/{name}"))
                ));
            }
        }
    }

    if !s.cursor_hook_scripts.is_empty()
        || !s.claude_hook_scripts.is_empty()
        || s.cursor_hooks_json
        || s.claude_settings_hooks
    {
        out.push_str("# --- hooks and automations ---\n\n");
        for (host, scripts) in [
            ("cursor", &s.cursor_hook_scripts),
            ("claude", &s.claude_hook_scripts),
        ] {
            for (name, _) in scripts {
                let id = unique(format!("hook-{host}-{}", slug(name)), &mut seen);
                out.push_str(&format!(
                    "[[step]]\nid = {}\ngroup = \"hooks\"\nprovider = \"file\"\nsource = {}\ntarget = {}\nmode = \"whole\"\nforce = true\n\n",
                    toml_str(&id),
                    toml_str(&format!("files/{host}-hooks/{name}")),
                    toml_str(&format!("~/.{host}/hooks/{name}"))
                ));
            }
        }
        if s.cursor_hooks_json {
            out.push_str(
                "[[step]]\nid = \"hooks-cursor-json\"\ngroup = \"hooks\"\nprovider = \"json_merge\"\ntarget = \"~/.cursor/hooks.json\"\nsource = \"files/cursor-hooks.json\"\n\n",
            );
        }
        if s.claude_settings_hooks {
            out.push_str(
                "[[step]]\nid = \"hooks-claude-settings\"\ngroup = \"hooks\"\nprovider = \"json_merge\"\ntarget = \"~/.claude/settings.json\"\nsource = \"files/claude-settings-hooks.json\"\n\n",
            );
        }
    }

    if !s.claude_agents.is_empty() || !s.claude_instructions.is_empty() || s.claude_md {
        out.push_str(
            "# --- agents and instructions (single source; sync mirrors to cursor) ---\n\n",
        );
        let mut instruction_ids: Vec<String> = Vec::new();
        for (name, _) in &s.claude_instructions {
            let id = unique(format!("instruction-{}", slug(name)), &mut seen);
            instruction_ids.push(id.clone());
            out.push_str(&format!(
                "[[step]]\nid = {}\ngroup = \"agents\"\nprovider = \"file\"\nsource = {}\ntarget = {}\nmode = \"whole\"\nforce = true\n\n",
                toml_str(&id),
                toml_str(&format!("files/claude-instructions/{name}")),
                toml_str(&format!("~/.claude/instructions/{name}"))
            ));
        }
        let mut agent_ids: Vec<String> = Vec::new();
        for (name, _) in &s.claude_agents {
            let id = unique(format!("agent-{}", slug(name)), &mut seen);
            agent_ids.push(id.clone());
            out.push_str(&format!(
                "[[step]]\nid = {}\ngroup = \"agents\"\nprovider = \"file\"\nsource = {}\ntarget = {}\nmode = \"whole\"\nforce = true\n\n",
                toml_str(&id),
                toml_str(&format!("files/claude-agents/{name}")),
                toml_str(&format!("~/.claude/agents/{name}"))
            ));
        }
        if s.claude_md {
            let id = "claude-md".to_string();
            seen.insert(id.clone());
            let after = if instruction_ids.is_empty() {
                String::new()
            } else {
                format!(
                    "after = [{}]\n",
                    instruction_ids
                        .iter()
                        .map(|i| toml_str(i))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            out.push_str(&format!(
                "[[step]]\nid = {}\ngroup = \"agents\"\nprovider = \"file\"\nsource = \"files/claude/CLAUDE.md\"\ntarget = \"~/.claude/CLAUDE.md\"\nmode = \"whole\"\nforce = true\n{after}\n",
                toml_str(&id)
            ));
        }
        if let Some(sync) = &s.sync_script {
            let _ = sync;
            let after_all: Vec<String> = agent_ids
                .iter()
                .cloned()
                .chain(std::iter::once("script-claude-assets-sync".to_string()))
                .collect();
            out.push_str(&format!(
                "[[step]]\nid = \"script-claude-assets-sync\"\ngroup = \"agents\"\nprovider = \"file\"\nsource = \"files/cursor-scripts/sync-claude-assets.py\"\ntarget = \"~/.cursor/scripts/sync-claude-assets.py\"\nmode = \"whole\"\nforce = true\n\n[[step]]\nid = \"claude-assets-sync\"\ngroup = \"agents\"\nprovider = \"cmd\"\nrun = \"python3 ~/.cursor/scripts/sync-claude-assets.py\"\ncheck = \"python3 ~/.cursor/scripts/sync-claude-assets.py --dry-run 2>&1 | grep -q 'created=0 updated=0'\"\nfiles = [\"~/.cursor/scripts/sync-claude-assets.py\"]\nafter = [{}]\n\n",
                after_all
                    .iter()
                    .map(|i| toml_str(i))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }

    if !s.launchd_agents.is_empty() {
        out.push_str("# --- launchd agents ---\n\n");
        for (label, _) in &s.launchd_agents {
            let id = unique(format!("launchd-{}", slug(label)), &mut seen);
            out.push_str(&format!(
                "[[step]]\nid = {}\ngroup = \"launchd\"\nprovider = \"launchd\"\nlabel = {}\nsource = {}\n\n",
                toml_str(&id),
                toml_str(label),
                toml_str(&format!("files/launchd/{label}.plist"))
            ));
        }
    }

    if !s.crontab_entries.is_empty() {
        out.push_str("# --- crontab (managed inside a marked tatu block) ---\n\n");
        let entries: Vec<String> = s
            .crontab_entries
            .iter()
            .map(|e| toml_str(e))
            .collect::<Vec<_>>();
        let entries = entries.join(", ");
        out.push_str(&format!(
            "[[step]]\nid = \"cron-entries\"\ngroup = \"cron\"\nprovider = \"cron\"\nentries = [{entries}]\n\n"
        ));
    }

    out
}
