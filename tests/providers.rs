//! Provider behavior tests: fixture-driven, no network, no real ~/.claude,
//! no real brew. Paths are injected into the provider structs directly.

use tatu::flags;
use tatu::manifest::FileMode;
use tatu::provider::{CheckStatus, Provider};
use tatu::providers::claude::{ClaudeMarketplace, ClaudePaths, ClaudePlugin};
use tatu::providers::file::FileProvider;
use tatu::providers::gitrepo::GitRepo;
use tatu::providers::jsonmerge::JsonMerge;

fn write(path: &std::path::Path, content: &str) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(path, content).unwrap();
}

/// A fake `claude` CLI that always succeeds.
fn fake_claude(dir: &std::path::Path) -> String {
    let p = dir.join("fake-claude");
    write(&p, "#!/bin/sh\nexit 0\n");
    make_exec(&p);
    p.to_string_lossy().into_owned()
}

fn make_exec(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).unwrap();
}

/// Fixture ~/.claude with settings.json + installed_plugins.json.
struct ClaudeFixture {
    _dir: tempfile::TempDir,
    paths: ClaudePaths,
}

fn claude_fixture(settings: &str, installed: &str, payload_exists: bool) -> ClaudeFixture {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().to_path_buf();
    let settings_path = base.join("settings.json");
    let installed_path = base.join("plugins/installed_plugins.json");
    write(&settings_path, settings);
    let payload = base.join("plugins/cache/m/p/1.0.0");
    if payload_exists {
        std::fs::create_dir_all(&payload).unwrap();
        write(&payload.join("plugin.json"), "{}");
    }
    let payload_str = payload.to_string_lossy().into_owned();
    let installed = installed.replace("__PAYLOAD__", &payload_str);
    write(&installed_path, &installed);
    ClaudeFixture {
        _dir: dir,
        paths: ClaudePaths {
            settings: settings_path,
            installed: installed_path,
        },
    }
}

// --- claude_marketplace -----------------------------------------------------

#[test]
fn marketplace_check_ok_and_missing() {
    let ok = claude_fixture(
        r#"{"extraKnownMarketplaces": {"m1": {"source": {"source": "github", "repo": "o/r"}}}}"#,
        "{}",
        false,
    );
    let mp = ClaudeMarketplace {
        repo: "o/r".into(),
        name: Some("m1".into()),
        paths: ok.paths.clone(),
        claude_bin: "false".into(),
    };
    assert_eq!(mp.check().unwrap(), CheckStatus::Ok);

    let empty = claude_fixture("{}", "{}", false);
    let mp = ClaudeMarketplace {
        repo: "o/r".into(),
        name: None,
        paths: empty.paths.clone(),
        claude_bin: "false".into(),
    };
    assert_eq!(mp.check().unwrap(), CheckStatus::Missing);
}

#[test]
fn marketplace_check_drift_when_name_points_elsewhere() {
    let fx = claude_fixture(
        r#"{"extraKnownMarketplaces": {"m1": {"source": {"source": "github", "repo": "someone/else"}}}}"#,
        "{}",
        false,
    );
    let mp = ClaudeMarketplace {
        repo: "o/r".into(),
        name: Some("m1".into()),
        paths: fx.paths.clone(),
        claude_bin: "false".into(),
    };
    match mp.check().unwrap() {
        CheckStatus::Drift(d) => assert!(d[0].contains("someone/else")),
        other => panic!("expected drift, got {other:?}"),
    }
}

#[test]
fn marketplace_apply_runs_claude_cli() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_claude(dir.path());
    let fx = claude_fixture("{}", "{}", false);
    let mp = ClaudeMarketplace {
        repo: "o/r".into(),
        name: None,
        paths: fx.paths.clone(),
        claude_bin: bin,
    };
    mp.apply(&CheckStatus::Missing).unwrap();
}

// --- claude_plugin ----------------------------------------------------------

#[test]
fn plugin_check_states() {
    let settings = r#"{"enabledPlugins": {"p@m": true}}"#;
    let installed = r#"{"version": 2, "plugins": {"p@m": [{"scope": "user", "installPath": "__PAYLOAD__", "version": "1.0.1"}]}}"#;

    // ok: installed + payload on disk + enabled matches
    let ok = claude_fixture(settings, installed, true);
    let plugin = ClaudePlugin {
        plugin: "p".into(),
        marketplace: "m".into(),
        enable: true,
        paths: ok.paths.clone(),
        claude_bin: "false".into(),
    };
    assert_eq!(plugin.check().unwrap(), CheckStatus::Ok);

    // payload missing -> drift (registry lies; re-install repairs)
    let broken = claude_fixture(settings, installed, false);
    let plugin = ClaudePlugin {
        plugin: "p".into(),
        marketplace: "m".into(),
        enable: true,
        paths: broken.paths.clone(),
        claude_bin: "false".into(),
    };
    match plugin.check().unwrap() {
        CheckStatus::Drift(d) => assert!(d[0].contains("payload")),
        other => panic!("expected drift, got {other:?}"),
    }

    // enable flag differs -> drift
    let dis = claude_fixture(r#"{"enabledPlugins": {"p@m": false}}"#, installed, true);
    let plugin = ClaudePlugin {
        plugin: "p".into(),
        marketplace: "m".into(),
        enable: true,
        paths: dis.paths.clone(),
        claude_bin: "false".into(),
    };
    match plugin.check().unwrap() {
        CheckStatus::Drift(d) => assert!(d[0].contains("wanted true")),
        other => panic!("expected drift, got {other:?}"),
    }

    // not in installed_plugins.json -> missing
    let none = claude_fixture("{}", "{}", true);
    let plugin = ClaudePlugin {
        plugin: "p".into(),
        marketplace: "m".into(),
        enable: true,
        paths: none.paths.clone(),
        claude_bin: "false".into(),
    };
    assert_eq!(plugin.check().unwrap(), CheckStatus::Missing);
}

#[test]
fn plugin_apply_installs_and_converges_enable() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_claude(dir.path());
    let fx = claude_fixture("{}", "{}", false);
    let plugin = ClaudePlugin {
        plugin: "p".into(),
        marketplace: "m".into(),
        enable: true,
        paths: fx.paths.clone(),
        claude_bin: bin,
    };
    plugin.apply(&CheckStatus::Missing).unwrap();
}

// --- json_merge -------------------------------------------------------------

fn json_pair(target_content: Option<&str>, desired: &str) -> (tempfile::TempDir, JsonMerge) {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.json");
    if let Some(t) = target_content {
        write(&target, t);
    }
    let source = dir.path().join("desired.json");
    write(&source, desired);
    let jm = JsonMerge { target, source };
    (dir, jm)
}

#[test]
fn json_merge_check_ok_drift_paths_missing() {
    let (_d, jm) = json_pair(
        Some(r#"{"a": 1, "nested": {"x": 1}}"#),
        r#"{"a": 1, "nested": {"x": 1}}"#,
    );
    assert_eq!(jm.check().unwrap(), CheckStatus::Ok);

    let (_d, jm) = json_pair(
        Some(r#"{"a": 1, "nested": {"x": 1}}"#),
        r#"{"a": 2, "nested": {"x": 1}, "new": 3}"#,
    );
    match jm.check().unwrap() {
        CheckStatus::Drift(d) => {
            assert!(d.contains(&"a".to_string()));
            assert!(d.contains(&"new".to_string()));
            assert!(!d.contains(&"nested.x".to_string()));
        }
        other => panic!("expected drift, got {other:?}"),
    }

    let (_d, jm) = json_pair(None, r#"{"a": 1}"#);
    assert_eq!(jm.check().unwrap(), CheckStatus::Missing);
}

#[test]
fn json_merge_apply_is_additive_and_atomic_with_backup() {
    flags::set_force(true); // the running-app guard must not trip in tests
    let (_d, jm) = json_pair(
        Some(r#"{"mcpServers": {"existing": {"keep": 1}}}"#),
        r#"{"mcpServers": {"new": {"cmd": 2}}}"#,
    );
    jm.apply(&CheckStatus::Drift(vec!["mcpServers.new".into()]))
        .unwrap();
    let after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&jm.target).unwrap()).unwrap();
    assert_eq!(
        after.pointer("/mcpServers/existing/keep"),
        Some(&serde_json::json!(1))
    );
    assert_eq!(
        after.pointer("/mcpServers/new/cmd"),
        Some(&serde_json::json!(2))
    );
    // backup of the original was kept
    let bak = jm.target.with_extension("json.tatu-bak");
    let backup: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&bak).unwrap()).unwrap();
    assert!(backup.pointer("/mcpServers/existing").is_some());
    assert!(backup.pointer("/mcpServers/new").is_none());
    // converged now
    assert_eq!(jm.check().unwrap(), CheckStatus::Ok);
}

#[test]
fn json_merge_apply_creates_missing_target() {
    flags::set_force(true);
    let (_d, jm) = json_pair(None, r#"{"a": 1}"#);
    jm.apply(&CheckStatus::Missing).unwrap();
    assert_eq!(jm.check().unwrap(), CheckStatus::Ok);
}

#[test]
fn json_merge_rejects_unparseable_target() {
    let (_d, jm) = json_pair(Some("not json {"), r#"{"a": 1}"#);
    assert!(jm.check().is_err());
}

#[test]
fn json_merge_rejects_non_object_source() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("desired.json");
    write(&source, r#"[1, 2]"#);
    let jm = JsonMerge {
        target: dir.path().join("target.json"),
        source,
    };
    assert!(jm.check().is_err());
}

// --- file -------------------------------------------------------------------

#[test]
fn file_block_insert_converge_and_preserves_outside() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("block.txt");
    write(&source, "export PATH=\"$HOME/.local/bin:$PATH\"\n");
    let target = dir.path().join("zshrc");
    write(&target, "# my own zshrc\nexport EDITOR=vim\n");

    let f = FileProvider::new(
        source.clone(),
        target.to_string_lossy().into_owned(),
        FileMode::Block,
        false,
        "zsh-local-bin".into(),
    );
    assert_eq!(f.check().unwrap(), CheckStatus::Missing);
    f.apply(&CheckStatus::Missing).unwrap();
    assert_eq!(f.check().unwrap(), CheckStatus::Ok);

    let text = std::fs::read_to_string(&target).unwrap();
    assert!(text.contains("# my own zshrc"));
    assert!(text.contains("# >>> tatu:zsh-local-bin >>>"));
    assert!(text.contains(".local/bin"));

    // dev content outside the block survives a re-apply after inner drift
    write(
        &target,
        "# my own zshrc\nexport EDITOR=nano\n# >>> tatu:zsh-local-bin >>>\nWRONG\n# <<< tatu:zsh-local-bin <<<\n",
    );
    match f.check().unwrap() {
        CheckStatus::Drift(_) => {}
        other => panic!("expected drift, got {other:?}"),
    }
    f.apply(&CheckStatus::Drift(vec![])).unwrap();
    let text = std::fs::read_to_string(&target).unwrap();
    assert!(text.contains("export EDITOR=nano"));
    assert!(text.contains(".local/bin"));
    assert_eq!(f.check().unwrap(), CheckStatus::Ok);
}

#[test]
fn file_whole_needs_force_to_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("whole.txt");
    write(&source, "v2\n");
    let target = dir.path().join("file.txt");
    write(&target, "v1\n");

    let strict = FileProvider::new(
        source.clone(),
        target.to_string_lossy().into_owned(),
        FileMode::Whole,
        false,
        "f-strict".into(),
    );
    match strict.check().unwrap() {
        CheckStatus::Drift(_) => {}
        other => panic!("expected drift, got {other:?}"),
    }
    assert!(strict.apply(&CheckStatus::Drift(vec![])).is_err());

    let forced = FileProvider::new(
        source,
        target.to_string_lossy().into_owned(),
        FileMode::Whole,
        true,
        "f-forced".into(),
    );
    forced.apply(&CheckStatus::Drift(vec![])).unwrap();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "v2\n");
    assert_eq!(forced.check().unwrap(), CheckStatus::Ok);
}

// --- git_repo ---------------------------------------------------------------

#[test]
fn git_repo_check_ok_drift_missing() {
    let dir = tempfile::tempdir().unwrap();

    // missing path
    let absent = GitRepo::new(
        "https://github.com/o/r.git".into(),
        dir.path().join("absent").to_string_lossy().into_owned(),
    );
    assert_eq!(absent.check().unwrap(), CheckStatus::Missing);

    // plain directory: exists but not a checkout — refuse
    let plain_path = dir.path().join("plain");
    std::fs::create_dir_all(&plain_path).unwrap();
    let plain = GitRepo::new(
        "https://github.com/o/r.git".into(),
        plain_path.to_string_lossy().into_owned(),
    );
    match plain.check().unwrap() {
        CheckStatus::Drift(d) => assert!(d[0].contains("not a git checkout")),
        other => panic!("expected drift, got {other:?}"),
    }

    // real checkout with matching origin
    let repo_path = dir.path().join("repo");
    std::fs::create_dir_all(&repo_path).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo_path)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args(["remote", "add", "origin", "https://github.com/o/r.git"])
            .current_dir(&repo_path)
            .status()
            .unwrap()
            .success()
    );
    let ok = GitRepo::new(
        "https://github.com/o/r.git".into(),
        repo_path.to_string_lossy().into_owned(),
    );
    assert_eq!(ok.check().unwrap(), CheckStatus::Ok);

    let other_url = GitRepo::new(
        "https://github.com/x/y.git".into(),
        repo_path.to_string_lossy().into_owned(),
    );
    match other_url.check().unwrap() {
        CheckStatus::Drift(d) => assert!(d[0].contains("github.com/o/r.git")),
        other => panic!("expected drift, got {other:?}"),
    }
}
