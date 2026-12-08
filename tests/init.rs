//! tatu init rendering tests — pure functions, no terminal, no brew.

use tatu::init::{Selection, filter_servers, render};
use tatu::manifest::Manifest;

fn sel() -> Selection {
    Selection {
        taps: vec!["commure/packages".into(), "derailed/k9s".into()],
        formulae: vec![
            "gh".into(),
            "derailed/k9s/k9s".into(),
            "hashicorp/tap/terraform".into(), // tap NOT selected
        ],
        casks: vec!["maccy".into()],
        marketplaces: vec![("chisle".into(), "JayPokale/Chisle".into())],
        plugins: vec![
            ("chisle".into(), "chisle".into(), true),
            ("other".into(), "ghost-market".into(), false),
        ],
        claude_mcp: vec!["grafana".into()],
        cursor_mcp: vec![],
        cursor_rules: vec![("token-stack.mdc".into(), "/x/rules/token-stack.mdc".into())],
        cursor_commands: vec![("start.md".into(), "/x/commands/start.md".into())],
        claude_commands: vec![],
        cursor_skills: vec![("draft".into(), "/x/skills/draft".into())],
        claude_skills: vec![("draft".into(), "/y/skills/draft".into())],
        cursor_hook_scripts: vec![(
            "route-task-model.py".into(),
            "/x/hooks/route-task-model.py".into(),
        )],
        claude_hook_scripts: vec![],
        cursor_hooks_json: true,
        claude_settings_hooks: false,
        claude_agents: vec![("deep-planner.md".into(), "/x/agents/deep-planner.md".into())],
        claude_instructions: vec![("sql-usage.md".into(), "/x/instructions/sql-usage.md".into())],
        claude_md: true,
        launchd_agents: vec![(
            "com.example.watcher".into(),
            "/x/Library/LaunchAgents/com.example.watcher.plist".into(),
        )],
        crontab_entries: vec!["*/5 * * * * /bin/bash $HOME/.claude/hooks/watchdog.sh".into()],
        sync_script: Some("/x/scripts/sync-claude-assets.py".into()),
    }
}

#[test]
fn rendered_manifest_parses_and_models_the_selection() {
    let s = sel();
    let text = render(&s);
    let m: Manifest = toml::from_str(&text).unwrap();
    assert_eq!(m.schema_version, 1);
    // 2 taps + 3 formulae + 1 cask + 1 marketplace + 2 plugins + 1 mcp
    // + 1 rule + 1 command + 2 skills + 1 hook script + 1 hooks registry
    // + 1 agent + 1 instruction + 1 CLAUDE.md + 1 sync script + 1 sync cmd
    // + 1 launchd + 1 cron
    assert_eq!(m.steps.len(), 23);

    // tap-qualified formula whose tap IS selected gets the after link
    let k9s = m
        .steps
        .iter()
        .find(|x| x.id == "pkg-derailed-k9s-k9s")
        .unwrap();
    assert_eq!(k9s.after, vec!["tap-derailed-k9s"]);
    // tap NOT selected: no after
    let tf = m
        .steps
        .iter()
        .find(|x| x.id == "pkg-hashicorp-tap-terraform")
        .unwrap();
    assert!(tf.after.is_empty());
    // plain formula: no after
    let gh = m.steps.iter().find(|x| x.id == "pkg-gh").unwrap();
    assert!(gh.after.is_empty());

    // plugin whose marketplace is selected depends on it
    let plugin = m.steps.iter().find(|x| x.id == "plugin-chisle").unwrap();
    assert_eq!(plugin.after, vec!["mp-chisle"]);
    match &plugin.provider {
        tatu::manifest::Provider::ClaudePlugin {
            plugin,
            marketplace,
            enable,
        } => {
            assert_eq!(plugin, "chisle");
            assert_eq!(marketplace, "chisle");
            assert!(*enable);
        }
        other => panic!("expected ClaudePlugin, got {other:?}"),
    }

    // mcp step generated
    let mcp = m.steps.iter().find(|x| x.id == "mcp-claude").unwrap();
    match &mcp.provider {
        tatu::manifest::Provider::JsonMerge { target, source } => {
            assert_eq!(target, "~/.claude.json");
            assert_eq!(source, "files/claude-mcp.json");
        }
        other => panic!("expected JsonMerge, got {other:?}"),
    }
    // no cursor mcp step when none selected
    assert!(m.steps.iter().all(|x| x.id != "mcp-cursor"));

    // rules and commands become whole-file steps with force
    let rule = m
        .steps
        .iter()
        .find(|x| x.id == "rule-cursor-token-stack-mdc")
        .unwrap();
    match &rule.provider {
        tatu::manifest::Provider::File {
            source,
            target,
            mode,
            force,
        } => {
            assert_eq!(source, "files/cursor-rules/token-stack.mdc");
            assert_eq!(target, "~/.cursor/rules/token-stack.mdc");
            assert_eq!(*mode, tatu::manifest::FileMode::Whole);
            assert!(*force);
        }
        other => panic!("expected File, got {other:?}"),
    }
    assert!(m.steps.iter().any(|x| x.id == "command-cursor-start-md"));

    // personal skills become dir steps, one per host copy
    let skill = m
        .steps
        .iter()
        .find(|x| x.id == "skill-cursor-draft")
        .unwrap();
    match &skill.provider {
        tatu::manifest::Provider::Dir { source, target } => {
            assert_eq!(source, "files/skills/cursor/draft");
            assert_eq!(target, "~/.cursor/skills/draft");
        }
        other => panic!("expected Dir, got {other:?}"),
    }
    let skill_claude = m
        .steps
        .iter()
        .find(|x| x.id == "skill-claude-draft")
        .unwrap();
    match &skill_claude.provider {
        tatu::manifest::Provider::Dir { target, .. } => {
            assert_eq!(target, "~/.claude/skills/draft");
        }
        other => panic!("expected Dir, got {other:?}"),
    }

    // hook scripts become file steps; the hooks registry becomes json_merge
    let hook = m
        .steps
        .iter()
        .find(|x| x.id == "hook-cursor-route-task-model-py")
        .unwrap();
    match &hook.provider {
        tatu::manifest::Provider::File { source, target, .. } => {
            assert_eq!(source, "files/cursor-hooks/route-task-model.py");
            assert_eq!(target, "~/.cursor/hooks/route-task-model.py");
        }
        other => panic!("expected File, got {other:?}"),
    }
    let registry = m
        .steps
        .iter()
        .find(|x| x.id == "hooks-cursor-json")
        .unwrap();
    match &registry.provider {
        tatu::manifest::Provider::JsonMerge { target, source } => {
            assert_eq!(target, "~/.cursor/hooks.json");
            assert_eq!(source, "files/cursor-hooks.json");
        }
        other => panic!("expected JsonMerge, got {other:?}"),
    }
    assert!(m.steps.iter().all(|x| x.id != "hooks-claude-settings"));

    // agents: source-of-truth file steps + CLAUDE.md after instructions
    let agent = m
        .steps
        .iter()
        .find(|x| x.id == "agent-deep-planner-md")
        .unwrap();
    match &agent.provider {
        tatu::manifest::Provider::File { target, .. } => {
            assert_eq!(target, "~/.claude/agents/deep-planner.md");
        }
        other => panic!("expected File, got {other:?}"),
    }
    let claude_md = m.steps.iter().find(|x| x.id == "claude-md").unwrap();
    assert_eq!(claude_md.after, vec!["instruction-sql-usage-md"]);
    // sync cmd step depends on the agents and the script
    let sync = m
        .steps
        .iter()
        .find(|x| x.id == "claude-assets-sync")
        .unwrap();
    assert!(sync.after.contains(&"agent-deep-planner-md".to_string()));
    assert!(
        sync.after
            .contains(&"script-claude-assets-sync".to_string())
    );
    match &sync.provider {
        tatu::manifest::Provider::Cmd { check, .. } => {
            assert!(check.contains("created=0 updated=0"));
        }
        other => panic!("expected Cmd, got {other:?}"),
    }

    // launchd + cron
    let launchd = m
        .steps
        .iter()
        .find(|x| x.id == "launchd-com-example-watcher")
        .unwrap();
    match &launchd.provider {
        tatu::manifest::Provider::Launchd { label, source } => {
            assert_eq!(label, "com.example.watcher");
            assert_eq!(source, "files/launchd/com.example.watcher.plist");
        }
        other => panic!("expected Launchd, got {other:?}"),
    }
    let cron = m.steps.iter().find(|x| x.id == "cron-entries").unwrap();
    match &cron.provider {
        tatu::manifest::Provider::Cron { entries } => {
            assert_eq!(entries.len(), 1);
            assert!(entries[0].contains("watchdog.sh"));
        }
        other => panic!("expected Cron, got {other:?}"),
    }
}

#[test]
fn colliding_slugs_get_unique_ids() {
    let mut s = sel();
    s.formulae = vec!["some/pkg".into(), "some:pkg".into()];
    s.taps = vec![];
    s.casks = vec![];
    s.marketplaces = vec![];
    s.plugins = vec![];
    s.claude_mcp = vec![];
    s.cursor_mcp = vec![];
    s.cursor_rules = vec![];
    s.cursor_commands = vec![];
    s.claude_commands = vec![];
    s.cursor_skills = vec![];
    s.claude_skills = vec![];
    s.cursor_hook_scripts = vec![];
    s.claude_hook_scripts = vec![];
    s.cursor_hooks_json = false;
    s.claude_settings_hooks = false;
    s.claude_agents = vec![];
    s.claude_instructions = vec![];
    s.claude_md = false;
    s.launchd_agents = vec![];
    s.crontab_entries = vec![];
    s.sync_script = None;
    let text = render(&s);
    let m: Manifest = toml::from_str(&text).unwrap();
    assert_eq!(m.steps.len(), 2);
    assert_eq!(m.steps[0].id, "pkg-some-pkg");
    assert_eq!(m.steps[1].id, "pkg-some-pkg-2");
}

#[test]
fn filter_servers_keeps_only_chosen_subtree() {
    let config: serde_json::Value = serde_json::json!({
        "mcpServers": {
            "a": {"command": "x"},
            "b": {"command": "y"}
        },
        "other": 1
    });
    let filtered = filter_servers(&config, &["b".to_string()]);
    assert_eq!(
        filtered.pointer("/mcpServers/b/command"),
        Some(&serde_json::json!("y"))
    );
    assert!(filtered.pointer("/mcpServers/a").is_none());
    assert!(filtered.get("other").is_none());
}
