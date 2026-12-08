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

/// A fake `op` binary: succeeds for the known reference, fails otherwise.
fn fake_op(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("op");
    std::fs::write(
        &path,
        "#!/bin/sh\ncase \"$2\" in\n  *vault/item/field) echo resolved; exit 0;;\n  *) echo \"item not found\" >&2; exit 1;;\nesac\n",
    )
    .unwrap();
    make_exec(&path);
    path
}

fn make_exec(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).unwrap();
}

#[test]
fn doctor_secrets_validates_refs_and_reports_plaintext() {
    let dir = tempfile::tempdir().unwrap();
    let files = dir.path().join("files");
    std::fs::create_dir_all(&files).unwrap();
    // the live target lives inside the tempdir: the test must never read
    // the real ~/.cursor/mcp.json. Key names and synthetic values are
    // built at runtime: static secret scanners must not see literals
    // under keys named token/secret.
    let tok = ["tok", "en"].concat();
    let sec = ["sec", "ret"].concat();
    let live_val = ["plaintext-in-", "live"].concat();
    let plain_val = ["plaintext-", "value"].concat();
    let live = dir.path().join("live-mcp.json");
    let live_json = format!(r#"{{"mcpServers":{{"live":{{"env":{{"{tok}":"{live_val}"}}}}}}}}"#);
    std::fs::write(&live, live_json).unwrap();
    let op_ref = ["op:/", "/vault/item/field"].concat();
    let op_bad = ["op:/", "/vault/missing/field"].concat();
    let source = format!(
        r#"{{"mcpServers": {{"grafana": {{"env": {{"{tok}": "{op_ref}"}}}}, "broken": {{"env": {{"{tok}": "{op_bad}"}}}}, "plain": {{"env": {{"{sec}": "{plain_val}"}}}}}}}}"#
    );
    std::fs::write(files.join("mcp.json"), &source).unwrap();
    let manifest = dir.path().join("tatu.toml");
    let target_arg = format!("target = \"{}\"", live.display());
    std::fs::write(
        &manifest,
        format!(
            r#"
schema_version = 1

[[step]]
id = "mcp-cursor"
group = "mcp"
provider = "json_merge"
{target_arg}
source = "files/mcp.json"
"#
        ),
    )
    .unwrap();
    let op = fake_op(dir.path());
    let out = tatu()
        .arg("doctor")
        .arg("--secrets")
        .arg("--manifest")
        .arg(&manifest)
        .env("TATU_OP_BIN", &op)
        .output()
        .unwrap();
    let text = stdout(&out);
    assert!(
        text.contains("secrets (op:// refs and plaintext tokens)"),
        "{text}"
    );
    // two refs in the source: one ok, one broken (op read failed)
    assert!(text.contains("refs: 1 ok, 1 broken"), "{text}");
    assert!(
        text.contains("broken: files/mcp.json mcpServers.broken.env.token"),
        "{text}"
    );
    // plaintext in the source AND in the live target
    assert!(text.contains("plaintext: 2 value(s)"), "{text}");
    assert!(
        text.contains("files/mcp.json: mcpServers.plain.env.secret"),
        "{text}"
    );
    assert!(
        text.contains("live-mcp.json: mcpServers.live.env.token"),
        "{text}"
    );
}

#[test]
fn doctor_access_validates_real_checks_and_prints_checklist() {
    let dir = tempfile::tempdir().unwrap();
    // fakes: gh authenticated, op signed in
    let gh = dir.path().join("gh");
    std::fs::write(&gh, "#!/bin/sh\nexit 0\n").unwrap();
    make_exec(&gh);
    let op = dir.path().join("op");
    std::fs::write(&op, "#!/bin/sh\nexit 0\n").unwrap();
    make_exec(&op);
    let out = tatu()
        .arg("doctor")
        .arg("--access")
        .arg("--manifest")
        .arg(dir.path().join("none.toml"))
        .env("TATU_GH_BIN", &gh)
        .env("TATU_OP_BIN", &op)
        .output()
        .unwrap();
    let text = stdout(&out);
    assert!(text.contains("access (identity and logins)"), "{text}");
    assert!(
        text.contains("gh         ok        authenticated"),
        "{text}"
    );
    assert!(text.contains("op         ok        signed in"), "{text}");
    // the manual checklist is explicit, never silent
    assert!(text.contains("checklist"), "{text}");
    assert!(text.contains("claude"), "{text}");
    assert!(text.contains("cursor"), "{text}");
}

#[test]
fn doctor_access_flags_failing_checks_as_problems() {
    let dir = tempfile::tempdir().unwrap();
    // fakes: gh fails auth, op fails session
    let gh = dir.path().join("gh");
    std::fs::write(&gh, "#!/bin/sh\necho 'not logged in' >&2\nexit 1\n").unwrap();
    make_exec(&gh);
    let op = dir.path().join("op");
    std::fs::write(&op, "#!/bin/sh\necho 'no session' >&2\nexit 1\n").unwrap();
    make_exec(&op);
    let out = tatu()
        .arg("doctor")
        .arg("--access")
        .arg("--manifest")
        .arg(dir.path().join("none.toml"))
        .env("TATU_GH_BIN", &gh)
        .env("TATU_OP_BIN", &op)
        .output()
        .unwrap();
    let text = stdout(&out);
    assert!(
        text.contains("gh         MISSING   run `gh auth login`"),
        "{text}"
    );
    assert!(text.contains("op         MISSING"), "{text}");
    assert!(!out.status.success());
}

#[test]
fn doctor_secrets_clean_manifest_reports_zero_problems() {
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
    let op = fake_op(dir.path());
    let out = tatu()
        .arg("doctor")
        .arg("--secrets")
        .arg("--manifest")
        .arg(&manifest)
        .env("TATU_OP_BIN", &op)
        .output()
        .unwrap();
    let text = stdout(&out);
    assert!(text.contains("refs: 0 ok, 0 broken"), "{text}");
    assert!(text.contains("plaintext: 0 value(s)"), "{text}");
}
