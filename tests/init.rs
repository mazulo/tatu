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
    }
}

#[test]
fn rendered_manifest_parses_and_models_the_selection() {
    let s = sel();
    let text = render(&s);
    let m: Manifest = toml::from_str(&text).unwrap();
    assert_eq!(m.schema_version, 1);
    // 2 taps + 3 formulae + 1 cask + 1 marketplace + 2 plugins + 1 mcp
    assert_eq!(m.steps.len(), 10);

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
