//! End-to-end tests for the `doctor` CLI: exit codes, coverage output,
//! waivers and drift, against the real binary with a fixture manifest and
//! a fixture home. Never touches the real $HOME or the real config.

use std::process::Command;

fn tatu() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tatu"))
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn doctor_coverage_reports_missing_surfaces() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("tatu.toml");
    std::fs::write(
        &manifest,
        r#"
schema_version = 1

[[step]]
id = "pkg-gh"
group = "brew"
provider = "brew_pkg"
name = "gh"
"#,
    )
    .unwrap();
    let out = tatu()
        .arg("doctor")
        .arg("--coverage")
        .arg("--manifest")
        .arg(&manifest)
        .output()
        .unwrap();
    let text = stdout(&out);
    assert!(
        text.contains("coverage (catalog: docs/surfaces.md)"),
        "{text}"
    );
    assert!(text.contains("cross.brew"), "{text}");
    assert!(text.contains("cursor.rules"), "{text}");
    assert!(text.contains("MISSING  `rules"), "{text}");
    // the doctor probe sections are present too
    assert!(text.contains("tatu doctor"), "{text}");
}

#[test]
fn doctor_coverage_waived_surfaces_are_not_missing() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("tatu.toml");
    std::fs::write(
        &manifest,
        r#"
schema_version = 1

[[step]]
id = "pkg-gh"
group = "brew"
provider = "brew_pkg"
name = "gh"

[coverage]
waive = ["cursor.rules", "cursor.commands", "cursor.skills", "cursor.hooks-json", "cursor.hook-scripts", "cursor.mcp", "claude.commands", "claude.skills", "claude.hook-scripts", "claude.settings-hooks", "claude.mcp", "claude.agents", "claude.md", "claude.crontab", "claude.launchd", "claude.plugins"]
"#,
    )
    .unwrap();
    let out = tatu()
        .arg("doctor")
        .arg("--coverage")
        .arg("--manifest")
        .arg(&manifest)
        .output()
        .unwrap();
    let text = stdout(&out);
    assert!(text.contains("waived"), "{text}");
    assert!(text.contains("0 missing"), "{text}");
    // no coverage line reports a missing surface (bin probes may still say
    // MISSING for absent tools — different section)
    assert!(!text.contains("MISSING  `"), "{text}");
}

#[test]
fn doctor_coverage_drift_lists_orphans_from_a_fixture_home() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    std::fs::create_dir_all(h.join(".cursor/rules")).unwrap();
    std::fs::write(h.join(".cursor/rules/orphan.mdc"), "x").unwrap();

    let manifest = dir.path().join("tatu.toml");
    std::fs::write(
        &manifest,
        r#"
schema_version = 1

[[step]]
id = "pkg-gh"
group = "brew"
provider = "brew_pkg"
name = "gh"
"#,
    )
    .unwrap();
    let out = tatu()
        .arg("doctor")
        .arg("--coverage")
        .arg("--drift")
        .arg("--home")
        .arg(h)
        .arg("--manifest")
        .arg(&manifest)
        .output()
        .unwrap();
    let text = stdout(&out);
    assert!(
        text.contains("drift: machine items no step targets"),
        "{text}"
    );
    assert!(text.contains("~/.cursor/rules/orphan.mdc"), "{text}");
}

#[test]
fn doctor_drift_requires_coverage() {
    let out = tatu().arg("doctor").arg("--drift").output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    // clap rejects --drift without --coverage
    assert!(text.contains("--coverage"), "{text}");
}

#[test]
fn doctor_coverage_unknown_waive_key_fails_loudly() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("tatu.toml");
    std::fs::write(
        &manifest,
        r#"
schema_version = 1

[coverage]
waive = ["cursor.rulz"]
"#,
    )
    .unwrap();
    let out = tatu()
        .arg("doctor")
        .arg("--coverage")
        .arg("--manifest")
        .arg(&manifest)
        .output()
        .unwrap();
    let text = stdout(&out);
    assert!(
        text.contains("unknown catalog key")
            || String::from_utf8_lossy(&out.stderr).contains("unknown catalog key"),
        "stdout: {text} stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
