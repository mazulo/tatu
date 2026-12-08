//! The coverage test: a fixture home with ONE item of every filesystem
//! config surface; `collect_from` must find each and report the skipped
//! symlinks. Adding a surface to the map without collector support fails
//! here — this test is the anti-blind-spot guard from docs/surfaces.md.

use std::os::unix::fs::symlink;
use tatu::init::collect_from;

fn w(path: &std::path::Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

#[test]
fn every_surface_in_the_fixture_is_inventoried() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();

    // cursor surfaces
    w(&h.join(".cursor/rules/token-stack.mdc"), "---\n---\n");
    w(&h.join(".cursor/commands/start.md"), "start");
    w(&h.join(".cursor/skills/draft/SKILL.md"), "skill");
    w(&h.join(".cursor/hooks/route.py"), "#!/bin/sh\n");
    w(&h.join(".cursor/hooks.json"), r#"{"hooks":{}}"#);
    w(
        &h.join(".cursor/mcp.json"),
        r#"{"mcpServers":{"grafana":{}}}"#,
    );
    // claude surfaces
    w(&h.join(".claude.json"), r#"{"mcpServers":{"semble":{}}}"#);
    w(&h.join(".claude/commands/build.md"), "build");
    w(&h.join(".claude/skills/draft/SKILL.md"), "skill");
    w(&h.join(".claude/hooks/memory.sh"), "#!/bin/sh\n");
    w(
        &h.join(".claude/settings.json"),
        r#"{"hooks":{"Stop":[]},"enabledPlugins":{}}"#,
    );
    w(&h.join(".claude/agents/deep-planner.md"), "agent");
    w(&h.join(".claude/instructions/sql-usage.md"), "sql");
    w(&h.join(".claude/CLAUDE.md"), "# memory");
    // launchd
    w(
        &h.join("Library/LaunchAgents/com.example.watcher.plist"),
        "<plist/>",
    );
    // skipped entries: plugin symlinked command + sync symlinked skill
    w(&h.join(".cursor/real-target.md"), "x");
    symlink(
        h.join(".cursor/real-target.md"),
        h.join(".cursor/commands/plugin-command.md"),
    )
    .unwrap();
    std::fs::create_dir_all(h.join(".cursor/skills/claude-plugins")).unwrap();
    symlink(
        h.join(".cursor/skills/claude-plugins"),
        h.join(".cursor/skills/plugin-skill"),
    )
    .unwrap();

    let inv = collect_from(h).unwrap();

    assert_eq!(inv.cursor_rules.len(), 1, "cursor rules");
    assert_eq!(inv.cursor_commands.len(), 1, "cursor real commands");
    assert_eq!(inv.cursor_skills.len(), 1, "cursor personal skills");
    assert_eq!(inv.cursor_hook_scripts.len(), 1, "cursor hook scripts");
    assert!(inv.cursor_hooks_json.is_some(), "cursor hooks.json");
    assert_eq!(inv.cursor_mcp, vec!["grafana"], "cursor mcp servers");
    assert_eq!(inv.claude_mcp, vec!["semble"], "claude mcp servers");
    assert_eq!(inv.claude_commands.len(), 1, "claude commands");
    assert_eq!(inv.claude_skills.len(), 1, "claude personal skills");
    assert_eq!(inv.claude_hook_scripts.len(), 1, "claude hook scripts");
    assert!(inv.claude_settings_hooks.is_some(), "claude settings hooks");
    assert_eq!(inv.claude_agents.len(), 1, "claude agents");
    assert_eq!(inv.claude_instructions.len(), 1, "claude instructions");
    assert!(inv.claude_md, "CLAUDE.md");
    assert_eq!(inv.launchd_agents.len(), 1, "launchd agents");
    assert_eq!(inv.launchd_agents[0].0, "com.example.watcher");

    // skips are reported, never silent
    assert!(
        inv.skipped
            .iter()
            .any(|(p, r)| p.contains("plugin-command.md") && r.contains("symlinked"))
    );
    assert!(
        inv.skipped
            .iter()
            .any(|(p, _)| p.contains(".cursor/skills/plugin-skill"))
    );
}

#[test]
fn missing_surfaces_yield_empty_inventory_without_errors() {
    let home = tempfile::tempdir().unwrap();
    let inv = collect_from(home.path()).unwrap();
    assert!(inv.cursor_rules.is_empty());
    assert!(!inv.claude_md);
    assert!(inv.skipped.is_empty());
}
