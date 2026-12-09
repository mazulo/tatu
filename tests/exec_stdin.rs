//! A child that exits without reading stdin (e.g. `gh` failing auth
//! immediately) must surface its real stderr — never a broken-pipe
//! error that hides the cause (rev-1 review finding 6).

use std::path::Path;
use std::time::Duration;

fn make_executable(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(p).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(p, perms).unwrap();
}

#[test]
fn early_child_exit_reports_stderr_not_broken_pipe() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("failing-gh");
    std::fs::write(
        &script,
        concat!("#!/bin/sh\n", "echo 'gh: not logged in' >&2\n", "exit 1\n",),
    )
    .unwrap();
    make_executable(&script);

    // > 64 KB: larger than the pipe buffer, so the write cannot complete
    // before the child exits.
    let big_input = "x".repeat(70_000);
    let out = tatu::exec::run_bin_input(
        script.to_str().unwrap(),
        &[],
        Some(&big_input),
        Duration::from_secs(30),
    )
    .unwrap();

    assert!(!out.success());
    assert!(
        out.stderr.contains("not logged in"),
        "stderr must survive the early exit: {}",
        out.stderr
    );
}
