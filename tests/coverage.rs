//! The coverage test: the catalog in docs/surfaces.md drives everything.
//! A fixture home gets ONE item of every covered FILESYSTEM surface;
//! `collect_from` must find each and report the planted symlinks with
//! reasons. Catalog, coverage specs, spec targets and collector must stay
//! in sync — this test is the anti-blind-spot guard from docs/surfaces.md.

use std::os::unix::fs::symlink;
use tatu::coverage::{
    CATALOG_MD, CoverageError, PROVIDER_KINDS, SPECS, Status, parse_catalog, spec, step_covers,
};
use tatu::init::{Inventory, collect_from};
use tatu::journal::expand_home;
use tatu::manifest::Manifest;

fn w(path: &std::path::Path, content: &str) -> std::path::PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
    path.to_path_buf()
}

/// One fixture item per covered filesystem surface; returns the paths it
/// created so a test can check them against the spec targets. A covered
/// row added to docs/surfaces.md without an arm here fails the test.
fn fixture_item(entry_key: &str, home: &std::path::Path) -> Vec<std::path::PathBuf> {
    match entry_key {
        "cursor.rules" => vec![w(&home.join(".cursor/rules/token-stack.mdc"), "---\n---\n")],
        "cursor.commands" => vec![w(&home.join(".cursor/commands/start.md"), "start")],
        "cursor.skills" => vec![w(&home.join(".cursor/skills/draft/SKILL.md"), "skill")],
        "cursor.hooks-json" => vec![w(&home.join(".cursor/hooks.json"), r#"{"hooks":{}}"#)],
        "cursor.hook-scripts" => {
            vec![w(&home.join(".cursor/hooks/route.py"), "#!/bin/sh\n")]
        }
        "cursor.mcp" => vec![w(
            &home.join(".cursor/mcp.json"),
            r#"{"mcpServers":{"grafana":{}}}"#,
        )],
        "claude.commands" => vec![w(&home.join(".claude/commands/build.md"), "build")],
        "claude.skills" => vec![w(&home.join(".claude/skills/draft/SKILL.md"), "skill")],
        "claude.hook-scripts" => vec![w(&home.join(".claude/hooks/memory.sh"), "#!/bin/sh\n")],
        "claude.settings-hooks" => vec![w(
            &home.join(".claude/settings.json"),
            r#"{"hooks":{"Stop":[]},"enabledPlugins":{}}"#,
        )],
        "claude.mcp" => vec![w(
            &home.join(".claude.json"),
            r#"{"mcpServers":{"semble":{}}}"#,
        )],
        "claude.agents" => vec![w(&home.join(".claude/agents/deep-planner.md"), "agent")],
        "claude.md" => vec![
            w(&home.join(".claude/instructions/sql-usage.md"), "sql"),
            w(&home.join(".claude/CLAUDE.md"), "# memory"),
        ],
        "claude.launchd" => vec![w(
            &home.join("Library/LaunchAgents/com.example.watcher.plist"),
            "<plist/>",
        )],
        other => panic!("no fixture item for covered surface {other} — add one"),
    }
}

/// The collector proof per covered filesystem surface.
fn assert_collected(entry_key: &str, inv: &Inventory) {
    let ok = match entry_key {
        "cursor.rules" => inv.cursor_rules.len() == 1,
        "cursor.commands" => inv.cursor_commands.len() == 1,
        "cursor.skills" => inv.cursor_skills.len() == 1,
        "cursor.hooks-json" => inv.cursor_hooks_json.is_some(),
        "cursor.hook-scripts" => inv.cursor_hook_scripts.len() == 1,
        "cursor.mcp" => inv.cursor_mcp == vec!["grafana"],
        "claude.commands" => inv.claude_commands.len() == 1,
        "claude.skills" => inv.claude_skills.len() == 1,
        "claude.hook-scripts" => inv.claude_hook_scripts.len() == 1,
        "claude.settings-hooks" => inv.claude_settings_hooks.is_some(),
        "claude.mcp" => inv.claude_mcp == vec!["semble"],
        "claude.agents" => inv.claude_agents.len() == 1,
        "claude.md" => inv.claude_md && inv.claude_instructions.len() == 1,
        "claude.launchd" => {
            inv.launchd_agents.len() == 1 && inv.launchd_agents[0].0 == "com.example.watcher"
        }
        other => panic!("no collector proof for covered surface {other} — add one"),
    };
    assert!(ok, "collector missed covered surface {entry_key}");
}

#[test]
fn catalog_matches_every_table_row_in_surfaces_md() {
    let entries = tatu::coverage::catalog().unwrap();
    let pipe_rows = CATALOG_MD.lines().filter(|l| l.starts_with('|')).count();
    // 3 tables, each with a header row and a separator row
    assert_eq!(
        entries.len() + 6,
        pipe_rows,
        "every | row must be a catalog entry, a header or a separator"
    );
    let mut keys: Vec<&str> = entries.iter().map(|e| e.key.as_str()).collect();
    keys.sort_unstable();
    let unique = keys.iter().collect::<std::collections::HashSet<_>>().len();
    assert_eq!(keys.len(), unique, "duplicate catalog keys");
    assert!(
        entries
            .iter()
            .all(|e| !e.surface.is_empty() && !e.section.is_empty())
    );
}

#[test]
fn parse_catalog_rejects_malformed_rows() {
    let good = "## S (~/.x)\n\n| Key | Surface | Status | Mechanism |\n|---|---|---|---|\n| `a.b` | `x` | ✅ | file |\n";
    assert_eq!(parse_catalog(good).unwrap().len(), 1);
    // alignment markers in the separator are fine
    let align =
        "| Key | Surface | Status | Mechanism |\n|:---|---|:---:|---|\n| a.b | x | 🚫 | m |\n";
    assert_eq!(parse_catalog(align).unwrap().len(), 1);
    // empty key
    assert!(matches!(
        parse_catalog("| | `x` | 🔜 | m |\n").unwrap_err(),
        CoverageError::BadKey { .. }
    ));
    // bad key characters
    assert!(matches!(
        parse_catalog("| A B | `x` | 🔜 | m |\n").unwrap_err(),
        CoverageError::BadKey { .. }
    ));
    // short row (missing the mechanism cell)
    assert!(matches!(
        parse_catalog("| a.b | x | ✅ |\n").unwrap_err(),
        CoverageError::BadKey { .. }
    ));
    // pipe inside a cell shifts the columns
    assert!(matches!(
        parse_catalog("| a.b | x | ✅ | m | extra |\n").unwrap_err(),
        CoverageError::BadKey { .. }
    ));
    // no status marker
    assert!(matches!(
        parse_catalog("| a.b | x | ??? | m |\n").unwrap_err(),
        CoverageError::BadStatus { .. }
    ));
}

#[test]
fn specs_match_the_covered_catalog_exactly() {
    let entries = tatu::coverage::catalog().unwrap();
    let covered: Vec<&str> = entries
        .iter()
        .filter(|e| e.status == Status::Covered)
        .map(|e| e.key.as_str())
        .collect();
    let spec_keys: Vec<&str> = SPECS.iter().map(|s| s.key).collect();
    assert!(!covered.is_empty());
    for key in &covered {
        assert!(
            spec_keys.contains(key),
            "covered surface {key} has no SurfaceSpec — add one in src/coverage.rs"
        );
    }
    for key in &spec_keys {
        assert!(
            covered.contains(key),
            "spec {key} is not a covered catalog row in docs/surfaces.md"
        );
    }
    for s in SPECS {
        assert!(
            s.providers.iter().all(|p| PROVIDER_KINDS.contains(p)),
            "{}: unknown provider kind",
            s.key
        );
        assert!(
            s.targets.iter().all(|t| t.starts_with("~/")),
            "{}: targets must be ~-rooted",
            s.key
        );
    }
}

#[test]
fn every_covered_filesystem_surface_is_inventoried() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();

    let fs_keys: Vec<&str> = SPECS
        .iter()
        .filter(|s| s.filesystem)
        .map(|s| s.key)
        .collect();
    let mut created: Vec<std::path::PathBuf> = Vec::new();
    for key in &fs_keys {
        created.extend(fixture_item(key, h));
    }

    // the fixture paths must sit inside the spec targets: a typo in a
    // target (or in a fixture path) fails here. Targets are ~-rooted and
    // the fixture lives under its own tempdir home, so expand there.
    let expand_in = |t: &str| -> std::path::PathBuf { h.join(t.strip_prefix("~/").unwrap_or(t)) };
    for s in SPECS.iter().filter(|s| s.filesystem) {
        for t in s.targets {
            let inside = if let Some(prefix) = t.strip_suffix('/') {
                created.iter().any(|p| p.starts_with(expand_in(prefix)))
            } else {
                created.iter().any(|p| *p == expand_in(t))
            };
            assert!(inside, "no fixture path for {} target {t}", s.key);
        }
    }

    // plugin noise: a symlink in every skipped-scan dir must be reported
    // with a reason, never silently dropped
    w(&h.join(".cursor/real-target.md"), "x");
    std::fs::create_dir_all(h.join(".cursor/real-skill/SKILL.md")).unwrap();
    symlink(
        h.join(".cursor/real-target.md"),
        h.join(".cursor/commands/pc-command.md"),
    )
    .unwrap();
    symlink(
        h.join(".cursor/real-target.md"),
        h.join(".cursor/rules/pc-rule.mdc"),
    )
    .unwrap();
    symlink(
        h.join(".cursor/real-target.md"),
        h.join(".cursor/hooks/pc-hook.sh"),
    )
    .unwrap();
    symlink(
        h.join(".cursor/real-skill"),
        h.join(".cursor/skills/pc-skill"),
    )
    .unwrap();
    symlink(
        h.join(".cursor/real-target.md"),
        h.join(".claude/commands/pl-command.md"),
    )
    .unwrap();
    symlink(
        h.join(".cursor/real-target.md"),
        h.join(".claude/hooks/pl-hook.sh"),
    )
    .unwrap();
    symlink(
        h.join(".cursor/real-target.md"),
        h.join(".claude/agents/pl-agent.md"),
    )
    .unwrap();
    symlink(
        h.join(".cursor/real-target.md"),
        h.join(".claude/instructions/pl-note.md"),
    )
    .unwrap();
    symlink(
        h.join(".cursor/real-skill"),
        h.join(".claude/skills/pl-skill"),
    )
    .unwrap();

    let inv = collect_from(h).unwrap();

    for key in &fs_keys {
        assert_collected(key, &inv);
    }

    // every planted symlink is reported as skipped with a non-empty reason
    for planted in [
        "pc-command.md",
        "pc-rule.mdc",
        "pc-hook.sh",
        "pc-skill",
        "pl-command.md",
        "pl-hook.sh",
        "pl-agent.md",
        "pl-note.md",
        "pl-skill",
    ] {
        let hits: Vec<&(String, String)> = inv
            .skipped
            .iter()
            .filter(|(p, _)| p.ends_with(planted))
            .collect();
        assert!(
            !hits.is_empty(),
            "symlink {planted} not reported as skipped"
        );
        assert!(
            hits.iter().all(|(_, r)| !r.is_empty()),
            "skipped entry {planted} has no reason"
        );
    }
}

#[test]
fn missing_surfaces_yield_empty_inventory_without_errors() {
    let home = tempfile::tempdir().unwrap();
    let inv = collect_from(home.path()).unwrap();
    assert!(inv.cursor_rules.is_empty());
    assert!(!inv.claude_md);
    assert!(inv.skipped.is_empty());
}

#[test]
fn step_covers_matches_targets_and_providers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tatu.toml");
    let abs_hook = expand_home("~/.cursor/hooks/abs.sh").display().to_string();
    std::fs::write(
        &path,
        format!(
            r#"
schema_version = 1

[[step]]
id = "rule-1"
group = "cursor"
provider = "file"
source = "files/rule.mdc"
target = "~/.cursor/rules/rule.mdc"
mode = "whole"
force = true

[[step]]
id = "rule-decoy"
group = "cursor"
provider = "file"
source = "files/decoy.mdc"
target = "~/.cursor/rules-old/decoy.mdc"
mode = "whole"
force = true

[[step]]
id = "cmd-1"
group = "post"
provider = "cmd"
run = "echo hi"
check = "true"

[[step]]
id = "block-command"
group = "cursor"
provider = "file"
source = "files/block.md"
target = "~/.cursor/commands/block.md"

[[step]]
id = "abs-hook"
group = "cursor"
provider = "file"
source = "files/abs.sh"
target = "{abs_hook}"
mode = "whole"
force = true

[[step]]
id = "settings-hooks"
group = "mcp"
provider = "json_merge"
target = "~/.claude/settings.json"
source = "files/settings.json"

[[step]]
id = "skill-1"
group = "skills"
provider = "dir"
source = "files/skill"
target = "~/.cursor/skills/draft"

[[step]]
id = "skills-repo"
group = "skills"
provider = "git_repo"
url = "https://github.com/getathelas/agent-skills"
path = "~/.claude/skills/org"

[[step]]
id = "pkg-gh"
group = "brew"
provider = "brew_pkg"
name = "gh"

[[step]]
id = "cron-entries"
group = "cron"
provider = "cron"
entries = ["*/5 * * * * run-agent-cost-watchdog"]

[[step]]
id = "watcher"
group = "launchd"
provider = "launchd"
label = "com.example.watcher"
source = "files/watcher.plist"

[[step]]
id = "plugin-chisle"
group = "claude"
provider = "claude_plugin"
plugin = "chisle"
marketplace = "claude-plugins"

[[step]]
id = "wrong-provider"
group = "mcp"
provider = "file"
source = "files/mcp.json"
target = "~/.cursor/mcp.json"
mode = "whole"
force = true

[[step]]
id = "claude-md"
group = "claude"
provider = "file"
source = "files/CLAUDE.md"
target = "~/.claude/CLAUDE.md"

[[step]]
id = "instruction-sql"
group = "claude"
provider = "file"
source = "files/sql-usage.md"
target = "~/.claude/instructions/sql-usage.md"
mode = "whole"
force = true
"#
        ),
    )
    .unwrap();
    let m = Manifest::load(&path).unwrap();
    let find = |id: &str| m.steps.iter().find(|s| s.id == id).unwrap();

    // provider kind + path match
    assert!(step_covers(find("rule-1"), spec("cursor.rules").unwrap()));
    // boundary: a sibling directory must not match
    assert!(!step_covers(
        find("rule-decoy"),
        spec("cursor.rules").unwrap()
    ));
    // cmd never counts, whatever the spec
    assert!(SPECS.iter().all(|s| !step_covers(find("cmd-1"), s)));
    // a block-mode file step does not replicate a whole surface
    assert!(!step_covers(
        find("block-command"),
        spec("cursor.commands").unwrap()
    ));
    // absolute paths normalize against ~-rooted targets
    assert!(step_covers(
        find("abs-hook"),
        spec("cursor.hook-scripts").unwrap()
    ));
    assert!(step_covers(
        find("settings-hooks"),
        spec("claude.settings-hooks").unwrap()
    ));
    assert!(step_covers(find("skill-1"), spec("cursor.skills").unwrap()));
    // git_repo counts for skills
    assert!(step_covers(
        find("skills-repo"),
        spec("claude.skills").unwrap()
    ));
    assert!(step_covers(find("pkg-gh"), spec("cross.brew").unwrap()));
    assert!(step_covers(
        find("cron-entries"),
        spec("claude.crontab").unwrap()
    ));
    assert!(step_covers(
        find("watcher"),
        spec("claude.launchd").unwrap()
    ));
    assert!(step_covers(
        find("plugin-chisle"),
        spec("claude.plugins").unwrap()
    ));
    // a file step never covers a json_merge surface, even whole+force
    assert!(!step_covers(
        find("wrong-provider"),
        spec("cursor.mcp").unwrap()
    ));
    // claude.md accepts block mode
    assert!(step_covers(find("claude-md"), spec("claude.md").unwrap()));

    // the full report: covered keys backed by steps, missing keys flagged
    let rows = tatu::coverage::report(&m).unwrap();
    let find_row = |key: &str| rows.iter().find(|r| r.entry.key == key).unwrap();
    let ids = |key: &str| find_row(key).covering.clone();
    assert_eq!(ids("cursor.rules"), vec!["rule-1"]);
    assert_eq!(ids("claude.settings-hooks"), vec!["settings-hooks"]);
    assert_eq!(ids("cursor.skills"), vec!["skill-1"]);
    assert_eq!(ids("claude.skills"), vec!["skills-repo"]);
    assert_eq!(ids("cross.brew"), vec!["pkg-gh"]);
    assert_eq!(ids("claude.crontab"), vec!["cron-entries"]);
    assert_eq!(ids("claude.launchd"), vec!["watcher"]);
    assert_eq!(ids("claude.plugins"), vec!["plugin-chisle"]);
    assert!(ids("cursor.mcp").is_empty() && !find_row("cursor.mcp").covered);
    assert!(!find_row("cursor.commands").covered);
    // claude.md needs BOTH targets: CLAUDE.md and an instruction file
    assert!(find_row("claude.md").covered);
    assert_eq!(find_row("claude.md").covering.len(), 2);
}

#[test]
fn claude_md_with_only_one_target_is_not_covered() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tatu.toml");
    std::fs::write(
        &path,
        r#"
schema_version = 1

[[step]]
id = "claude-md"
group = "claude"
provider = "file"
source = "files/CLAUDE.md"
target = "~/.claude/CLAUDE.md"
"#,
    )
    .unwrap();
    let m = Manifest::load(&path).unwrap();
    let rows = tatu::coverage::report(&m).unwrap();
    let row = rows.iter().find(|r| r.entry.key == "claude.md").unwrap();
    // shipping CLAUDE.md alone breaks its imports: not covered
    assert!(!row.covered);
    assert_eq!(row.covering, vec!["claude-md"]);
}

#[test]
fn waivers_flag_uncovered_surfaces_and_reject_typos() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tatu.toml");
    std::fs::write(
        &path,
        r#"
schema_version = 1

[coverage]
waive = ["claude.crontab", "cross.brew"]
"#,
    )
    .unwrap();
    let m = Manifest::load(&path).unwrap();
    let rows = tatu::coverage::report(&m).unwrap();
    let row = |key: &str| rows.iter().find(|r| r.entry.key == key).unwrap();
    // no cron or brew steps exist, but both are waived: not covered, not
    // missing either
    assert!(!row("claude.crontab").covered);
    assert!(row("claude.crontab").waived);
    assert!(row("cross.brew").waived);
    // a surface that is neither covered nor waived stays missing
    assert!(!row("cursor.rules").covered && !row("cursor.rules").waived);

    // waiving an unknown key must error, not pass silently
    let bad = dir.path().join("bad.toml");
    std::fs::write(
        &bad,
        r#"
schema_version = 1

[coverage]
waive = ["claude.cr0ntab"]
"#,
    )
    .unwrap();
    let m = Manifest::load(&bad).unwrap();
    assert!(matches!(
        tatu::coverage::report(&m).unwrap_err(),
        tatu::coverage::CoverageError::UnknownWaiver(_)
    ));
}

#[test]
fn drift_lists_machine_items_no_step_targets() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    // two machine rules, one shipped by a manifest step
    std::fs::create_dir_all(h.join(".cursor/rules")).unwrap();
    std::fs::write(h.join(".cursor/rules/shipped.mdc"), "x").unwrap();
    std::fs::write(h.join(".cursor/rules/orphan.mdc"), "x").unwrap();
    std::fs::create_dir_all(h.join(".claude/skills/personal")).unwrap();
    std::fs::write(h.join(".claude/skills/personal/SKILL.md"), "x").unwrap();
    // an unmanaged personal skill dir covered by a dir step
    std::fs::create_dir_all(h.join(".cursor/skills/owned")).unwrap();
    std::fs::write(h.join(".cursor/skills/owned/SKILL.md"), "x").unwrap();

    let path = dir.path().join("tatu.toml");
    std::fs::write(
        &path,
        r#"
schema_version = 1

[[step]]
id = "rule-shipped"
group = "cursor"
provider = "file"
source = "files/shipped.mdc"
target = "~/.cursor/rules/shipped.mdc"
mode = "whole"
force = true

[[step]]
id = "skill-owned"
group = "skills"
provider = "dir"
source = "files/owned"
target = "~/.cursor/skills/owned"

[[step]]
id = "watcher"
group = "launchd"
provider = "launchd"
label = "com.example.watcher"
source = "files/watcher.plist"
"#,
    )
    .unwrap();
    let m = Manifest::load(&path).unwrap();
    let rows = tatu::coverage::drift(&m, h).unwrap();
    let row = |key: &str| rows.iter().find(|(k, _)| k == key);
    let cursor_rules = row("cursor.rules").expect("cursor.rules drift");
    assert_eq!(cursor_rules.1, vec!["~/.cursor/rules/orphan.mdc"]);
    let skills = row("claude.skills").expect("claude.skills drift");
    assert_eq!(skills.1, vec!["~/.claude/skills/personal"]);
    // the shipped rule and the dir-covered skill do not appear
    assert!(row("cursor.skills").is_none());
}

#[test]
fn drift_counts_launchd_managed_plists_as_covered() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    // one plist managed by a launchd step, one orphan
    std::fs::create_dir_all(h.join("Library/LaunchAgents")).unwrap();
    std::fs::write(
        h.join("Library/LaunchAgents/com.example.watcher.plist"),
        "<plist/>",
    )
    .unwrap();
    std::fs::write(
        h.join("Library/LaunchAgents/com.example.orphan.plist"),
        "<plist/>",
    )
    .unwrap();
    let path = dir.path().join("tatu.toml");
    std::fs::write(
        &path,
        r#"
schema_version = 1

[[step]]
id = "watcher"
group = "launchd"
provider = "launchd"
label = "com.example.watcher"
source = "files/watcher.plist"
"#,
    )
    .unwrap();
    let m = Manifest::load(&path).unwrap();
    let rows = tatu::coverage::drift(&m, h).unwrap();
    let launchd = rows
        .iter()
        .find(|(k, _)| k == "claude.launchd")
        .expect("claude.launchd drift row");
    // the managed plist is covered via the label-derived path; only the
    // orphan shows up
    assert_eq!(
        launchd.1,
        vec!["~/Library/LaunchAgents/com.example.orphan.plist".to_string()]
    );
}
