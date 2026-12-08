//! `tatu update` tests: per-policy brew upgrades and claude plugin updates.

use std::process::Command;

fn make_exec(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).unwrap();
}

fn w(path: &std::path::Path, content: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, content).unwrap();
}

/// Fake brew: knows two formulae (old, new); `outdated old` reports drift,
/// `upgrade old` records into the state file.
fn fake_brew(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("brew");
    w(
        &path,
        "#!/bin/sh\n\
case \"$1\" in\n\
  list) printf 'old\\nnew\\n';;\n\
  outdated) [ \"$2\" = old ] && printf 'old 1.0 -> 2.0' || true;;\n\
  upgrade) echo \"$2\" >> \"$BREW_STATE\";;\n\
  tap) ;;\n\
esac\n",
    );
    make_exec(&path);
    path
}

#[test]
fn update_upgrades_per_policy_and_leaves_pinned_alone() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state.txt");
    let brew = fake_brew(dir.path());
    let manifest = dir.path().join("tatu.toml");
    w(
        &manifest,
        r#"
schema_version = 1

[[step]]
id = "pkg-old"
group = "brew"
provider = "brew_pkg"
name = "old"
upgrade = true

[[step]]
id = "pkg-new"
group = "brew"
provider = "brew_pkg"
name = "new"
upgrade = true

[[step]]
id = "pkg-pinned"
group = "brew"
provider = "brew_pkg"
name = "old"
upgrade = false

[[step]]
id = "tap-x"
group = "brew"
provider = "brew_tap"
name = "example/tap"
"#,
    );
    let out = Command::new(env!("CARGO_BIN_EXE_tatu"))
        .arg("update")
        .arg("--manifest")
        .arg(&manifest)
        .env("TATU_BREW_BIN", &brew)
        .env("BREW_STATE", &state)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("tatu update — 4 steps selected"), "{text}");
    assert!(text.contains("updated   pkg-old"), "{text}");
    assert!(text.contains("latest    pkg-new"), "{text}");
    assert!(text.contains("pinned    pkg-pinned"), "{text}");
    assert!(text.contains("none      tap-x"), "{text}");
    assert!(
        text.contains("updated 1, latest 1, pinned 1, 1 without a version concept"),
        "{text}"
    );
    // exactly one upgrade ran, only for the outdated + opted-in formula
    assert_eq!(std::fs::read_to_string(&state).unwrap(), "old\n");
    assert!(out.status.success());
}

#[test]
fn update_dry_run_touches_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state.txt");
    let brew = fake_brew(dir.path());
    let manifest = dir.path().join("tatu.toml");
    w(
        &manifest,
        r#"
schema_version = 1

[[step]]
id = "pkg-old"
group = "brew"
provider = "brew_pkg"
name = "old"
upgrade = true
"#,
    );
    let out = Command::new(env!("CARGO_BIN_EXE_tatu"))
        .arg("update")
        .arg("--dry-run")
        .arg("--manifest")
        .arg(&manifest)
        .env("TATU_BREW_BIN", &brew)
        .env("BREW_STATE", &state)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("would     pkg-old"), "{text}");
    assert!(!state.exists(), "dry-run must not upgrade");
}

#[test]
fn claude_plugin_update_runs_cli_only_for_healthy_installs() {
    use tatu::provider::{Provider, UpdateOutcome};
    use tatu::providers::claude::{ClaudePaths, ClaudePlugin};

    let dir = tempfile::tempdir().unwrap();
    let claude_dir = dir.path().join("claude");
    // fake claude: records every invocation
    let claude_bin = dir.path().join("claude-cli");
    w(
        &claude_bin,
        "#!/bin/sh\necho \"$@\" >> \"$0.calls\"\nexit 0\n",
    );
    make_exec(&claude_bin);

    // healthy install: registry + payload + enabled
    let payload = claude_dir.join("plugins/chisle");
    w(&payload.join("marker"), "x");
    w(
        &claude_dir.join("settings.json"),
        r#"{"enabledPlugins":{"chisle@market":true}}"#,
    );
    w(
        &claude_dir.join("plugins/installed_plugins.json"),
        &r#"{"plugins":{"chisle@market":[{"installPath":"REPLACE","version":"1"}]}}"#
            .replace("REPLACE", &payload.display().to_string()),
    );

    let paths = ClaudePaths {
        settings: claude_dir.join("settings.json"),
        installed: claude_dir.join("plugins/installed_plugins.json"),
    };
    let plugin = ClaudePlugin {
        plugin: "chisle".into(),
        marketplace: "market".into(),
        enable: true,
        paths,
        claude_bin: claude_bin.display().to_string(),
    };
    assert!(matches!(
        plugin.check().unwrap(),
        tatu::provider::CheckStatus::Ok
    ));
    let outcome = plugin.update(false).unwrap();
    assert!(matches!(outcome, UpdateOutcome::Updated(_)));
    assert!(
        std::fs::read_to_string(format!("{}.calls", claude_bin.display()))
            .unwrap()
            .contains("plugin update chisle@market")
    );

    // broken install (payload gone): update is NotUpdatable, apply repairs
    std::fs::remove_dir_all(&payload).unwrap();
    let outcome = plugin.update(false).unwrap();
    assert_eq!(outcome, UpdateOutcome::NotUpdatable);
}
