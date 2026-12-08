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
use dialoguer::MultiSelect;
use serde_json::Value;
use std::collections::HashSet;
use std::io::IsTerminal;
use std::path::Path;
use std::time::Duration;

/// Everything findable on this machine that tatu can express as steps.
#[derive(Debug, Default)]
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
}

/// The user's checkbox selections, normalized for rendering.
#[derive(Debug, Default)]
pub struct Selection {
    pub taps: Vec<String>,
    pub formulae: Vec<String>,
    pub casks: Vec<String>,
    pub marketplaces: Vec<(String, String)>,
    pub plugins: Vec<(String, String, bool)>,
    pub claude_mcp: Vec<String>,
    pub cursor_mcp: Vec<String>,
}

pub fn collect() -> Result<Inventory> {
    let taps: Vec<String> = exec::run("brew", &["tap"], Duration::from_secs(60))?
        .stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let formulae: Vec<String> = exec::run("brew", &["leaves", "-r"], Duration::from_secs(60))?
        .stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let casks: Vec<String> = exec::run("brew", &["list", "--cask", "-1"], Duration::from_secs(60))?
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

    let claude_mcp = server_names(&expand_home("~/.claude.json"));
    let cursor_mcp = server_names(&expand_home("~/.cursor/mcp.json"));

    Ok(Inventory {
        taps,
        formulae,
        casks,
        marketplaces,
        plugins,
        claude_mcp,
        cursor_mcp,
    })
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
    let sel = MultiSelect::new()
        .with_prompt(prompt)
        .items(items)
        .defaults(defaults)
        .interact()
        .context("multi-select failed (need a terminal; use --all to skip prompts)")?;
    Ok(sel)
}

pub fn run_init(manifest: &Path, force: bool, all: bool) -> Result<()> {
    if manifest.exists() && !force {
        bail!(
            "{} already exists; pass --force to overwrite it",
            manifest.display()
        );
    }
    let inv = collect()?;
    println!(
        "inventory: {} taps, {} formulae, {} casks, {} marketplaces, {} plugins, {} claude mcp servers, {} cursor mcp servers",
        inv.taps.len(),
        inv.formulae.len(),
        inv.casks.len(),
        inv.marketplaces.len(),
        inv.plugins.len(),
        inv.claude_mcp.len(),
        inv.cursor_mcp.len()
    );

    let sel = if all {
        Selection {
            taps: inv.taps.clone(),
            formulae: inv.formulae.clone(),
            casks: inv.casks.clone(),
            marketplaces: inv.marketplaces.clone(),
            plugins: inv.plugins.clone(),
            claude_mcp: inv.claude_mcp.clone(),
            cursor_mcp: inv.cursor_mcp.clone(),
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
        Selection {
            taps,
            formulae,
            casks,
            marketplaces,
            plugins,
            claude_mcp,
            cursor_mcp,
        }
    };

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

fn pick_indices(all: &[String], chosen: &[usize]) -> Vec<String> {
    chosen.iter().map(|&i| all[i].clone()).collect()
}
fn pick_pairs(all: &[(String, String)], chosen: &[usize]) -> Vec<(String, String)> {
    chosen.iter().map(|&i| all[i].clone()).collect()
}
fn pick_triples(all: &[(String, String, bool)], chosen: &[usize]) -> Vec<(String, String, bool)> {
    chosen.iter().map(|&i| all[i].clone()).collect()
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
        out.push_str(&format!(
            "[[step]]\nid = \"mcp-claude\"\ngroup = \"mcp\"\nprovider = \"json_merge\"\ntarget = \"~/.claude.json\"\nsource = \"files/claude-mcp.json\"\n\n"
        ));
    }
    if !s.cursor_mcp.is_empty() {
        out.push_str(
            "[[step]]\nid = \"mcp-cursor\"\ngroup = \"mcp\"\nprovider = \"json_merge\"\ntarget = \"~/.cursor/mcp.json\"\nsource = \"files/cursor-mcp.json\"\n\n",
        );
    }

    out
}
