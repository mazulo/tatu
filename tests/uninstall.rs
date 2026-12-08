//! `tatu uninstall` tests: ownership is derived from live state, diverged
//! content is kept, brew stays installed unless --packages.

use std::process::Command;
use tatu::provider::{Provider, RemoveOptions};
use tatu::providers::file::FileProvider;
use tatu::providers::jsonmerge::JsonMerge;

fn w(path: &std::path::Path, content: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, content).unwrap();
}

fn execute() -> RemoveOptions {
    RemoveOptions {
        execute: true,
        packages: false,
    }
}

fn plan_only() -> RemoveOptions {
    RemoveOptions {
        execute: false,
        packages: false,
    }
}

#[test]
fn file_block_remove_strips_only_the_managed_block() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("block.src");
    let target = dir.path().join("rc");
    w(&source, "managed-line\n");
    w(
        &target,
        "personal line\n# >>> tatu:s1 >>>\nmanaged-line\n# <<< tatu:s1 <<<\ntail line\n",
    );
    let f = FileProvider {
        source: source.clone(),
        target: target.clone(),
        mode: tatu::manifest::FileMode::Block,
        force: false,
        step_id: "s1".into(),
    };
    // plan pass changes nothing
    assert!(matches!(
        f.remove(&plan_only()).unwrap(),
        tatu::provider::RemoveOutcome::Removed(_)
    ));
    assert!(target.exists());
    assert!(matches!(
        f.remove(&execute()).unwrap(),
        tatu::provider::RemoveOutcome::Removed(_)
    ));
    let left = std::fs::read_to_string(&target).unwrap();
    assert_eq!(left, "personal line\ntail line\n", "{left}");
    // second run: nothing left to remove
    assert!(matches!(
        f.remove(&execute()).unwrap(),
        tatu::provider::RemoveOutcome::Missing(_)
    ));
}

#[test]
fn file_whole_remove_deletes_only_untouched_targets() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("whole.src");
    let same = dir.path().join("same");
    let diverged = dir.path().join("diverged");
    w(&source, "content\n");
    w(&same, "content\n");
    w(&diverged, "dev edits\n");
    for (target, expect_removed) in [(&same, true), (&diverged, false)] {
        let f = FileProvider {
            source: source.clone(),
            target: target.clone(),
            mode: tatu::manifest::FileMode::Whole,
            force: true,
            step_id: "s2".into(),
        };
        let out = f.remove(&execute()).unwrap();
        assert_eq!(
            expect_removed,
            matches!(out, tatu::provider::RemoveOutcome::Removed(_))
        );
    }
    assert!(!same.exists());
    assert!(diverged.exists(), "diverged target must be kept");
}

#[test]
fn json_merge_remove_strips_only_shipped_values() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("mcp.json");
    w(&source, r#"{"mcpServers":{"grafana":{"command":"npx"}}}"#);
    let target = dir.path().join("target.json");
    w(
        &target,
        r#"{"mcpServers":{"grafana":{"command":"npx","env":{"dev":"mine"}},"personal":{"command":"keep"}}}"#,
    );
    let jm = JsonMerge {
        target: target.clone(),
        source,
    };
    let out = jm.remove(&execute()).unwrap();
    assert!(matches!(out, tatu::provider::RemoveOutcome::Removed(_)));
    let after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
    // grafana had dev edits (env.dev) so its subtree no longer matches and
    // only the matching leaf inside is NOT removed... the top-level value
    // differs, so grafana stays; the personal server was never tatu's
    assert!(
        after.pointer("/mcpServers/personal").is_some(),
        "personal server must stay"
    );
}

#[test]
fn json_merge_remove_deletes_unchanged_subtree() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("mcp.json");
    w(&source, r#"{"mcpServers":{"grafana":{"command":"npx"}}}"#);
    let target = dir.path().join("target.json");
    w(
        &target,
        r#"{"mcpServers":{"grafana":{"command":"npx"},"personal":{"command":"keep"}}}"#,
    );
    let jm = JsonMerge {
        target: target.clone(),
        source,
    };
    assert!(matches!(
        jm.remove(&execute()).unwrap(),
        tatu::provider::RemoveOutcome::Removed(_)
    ));
    let after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
    assert!(after.pointer("/mcpServers/grafana").is_none());
    assert!(after.pointer("/mcpServers/personal").is_some());
}

#[test]
fn cli_uninstall_is_plan_only_without_yes() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("files/f.txt");
    let target = dir.path().join("shipped.txt");
    w(&source, "content\n");
    w(&target, "content\n");
    let manifest = dir.path().join("tatu.toml");
    w(
        &manifest,
        &format!(
            r#"
schema_version = 1

[[step]]
id = "s"
group = "g"
provider = "file"
source = "files/f.txt"
target = "{}"
mode = "whole"
force = true
"#,
            target.display()
        ),
    );
    // plan pass: prints, changes nothing
    let out = Command::new(env!("CARGO_BIN_EXE_tatu"))
        .arg("uninstall")
        .arg("--manifest")
        .arg(&manifest)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("plan only; pass --yes to remove"), "{text}");
    assert!(text.contains("would      s (file)"), "{text}");
    assert!(target.exists(), "plan pass must not delete");

    // execute pass removes the file it shipped verbatim
    let out = Command::new(env!("CARGO_BIN_EXE_tatu"))
        .arg("uninstall")
        .arg("--yes")
        .arg("--manifest")
        .arg(&manifest)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("removed    s (file)"), "{text}");
    assert!(!target.exists());
}

#[test]
fn cli_uninstall_keeps_diverged_whole_files() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("files/f.txt");
    let target = dir.path().join("dev-edited.txt");
    w(&source, "content\n");
    w(&target, "my own edits\n");
    let manifest = dir.path().join("tatu.toml");
    w(
        &manifest,
        &format!(
            r#"
schema_version = 1

[[step]]
id = "s"
group = "g"
provider = "file"
source = "files/f.txt"
target = "{}"
mode = "whole"
force = true
"#,
            target.display()
        ),
    );
    let out = Command::new(env!("CARGO_BIN_EXE_tatu"))
        .arg("uninstall")
        .arg("--yes")
        .arg("--manifest")
        .arg(&manifest)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("kept     s (file)"), "{text}");
    assert!(target.exists());
}
