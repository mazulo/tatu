//! End-to-end tests for `tatu submit` through the real binary with a
//! fake `gh` (TATU_GH_BIN override). Never runs the real CLI.

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

fn tatu_bin() -> &'static str {
    env!("CARGO_BIN_EXE_tatu")
}

fn make_executable(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(p).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(p, perms).unwrap();
}

/// Fake `gh`: records argv one arg per line, answers `api user`, captures
/// gist stdin, and can be told to fail the gist call.
fn write_fake_gh(dir: &Path) -> PathBuf {
    let script = dir.join("gh");
    std::fs::write(
        &script,
        concat!(
            "#!/bin/sh\n",
            "printf '%s\\n' \"$@\" >> \"$FAKE_GH_CALLS\"\n",
            "if [ \"$1\" = api ]; then echo testuser; exit 0; fi\n",
            "if [ \"$FAKE_GH_FAIL\" = 1 ] && [ \"$1\" = gist ]; then\n",
            "  echo \"boom: quota exceeded\" >&2; exit 1\n",
            "fi\n",
            "if [ \"$1\" = gist ]; then\n",
            "  cat > \"$FAKE_GH_STDIN\"; echo https://gist.github.com/abc123; exit 0\n",
            "fi\n",
            "exit 1\n",
        ),
    )
    .unwrap();
    make_executable(&script);
    script
}

/// Valid minimal manifest (shape from example/tatu.toml; `group` is
/// required by the Step struct).
const MANIFEST: &str = r#"schema_version = 1

[[step]]
id = "pkg-gh"
group = "brew"
provider = "brew_pkg"
name = "gh"
"#;

struct Fixture {
    dir: TempDir,
    manifest: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let manifest = dir.path().join("tatu.toml");
        std::fs::write(&manifest, MANIFEST).unwrap();
        Fixture { dir, manifest }
    }

    fn gh_envs(&self) -> (PathBuf, PathBuf) {
        let calls = self.dir.path().join("calls.txt");
        let stdin_capture = self.dir.path().join("stdin.txt");
        (calls, stdin_capture)
    }

    fn run(&self, extra: &[&str]) -> std::process::Output {
        let gh = write_fake_gh(self.dir.path());
        let (calls, stdin_capture) = self.gh_envs();
        let mut cmd = Command::new(tatu_bin());
        cmd.env("TATU_GH_BIN", &gh)
            .env("FAKE_GH_CALLS", &calls)
            .env("FAKE_GH_STDIN", &stdin_capture);
        for arg in extra {
            cmd.arg(arg);
        }
        cmd.output().unwrap()
    }

    fn run_env(&self, extra: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
        let gh = write_fake_gh(self.dir.path());
        let (calls, stdin_capture) = self.gh_envs();
        let mut cmd = Command::new(tatu_bin());
        cmd.env("TATU_GH_BIN", &gh)
            .env("FAKE_GH_CALLS", &calls)
            .env("FAKE_GH_STDIN", &stdin_capture);
        for (k, v) in envs {
            cmd.env(k, v);
        }
        for arg in extra {
            cmd.arg(arg);
        }
        cmd.output().unwrap()
    }
}

fn calls_lines(fx: &Fixture) -> Vec<String> {
    std::fs::read_to_string(fx.dir.path().join("calls.txt"))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn submit_ships_manifest_as_secret_gist_and_prints_link() {
    let fx = Fixture::new();
    let out = fx.run(&[
        "submit",
        "--manifest",
        fx.manifest.to_str().unwrap(),
        "--yes",
    ]);

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("https://gist.github.com/abc123"));
    assert!(stdout.contains("secret gist"));

    let (_calls, stdin_capture) = fx.gh_envs();
    let gist = std::fs::read_to_string(&stdin_capture).unwrap();
    assert!(gist.contains("schema_version = 1"));
    assert!(gist.contains("pkg-gh"));

    let lines = calls_lines(&fx);
    // argv recorded one arg per line: --filename must be followed by
    // exactly tatu.toml (printf per-arg recording catches concatenation).
    let idx = lines
        .iter()
        .position(|l| l == "--filename")
        .expect("gist create must pass --filename");
    assert_eq!(lines[idx + 1], "tatu.toml");
    assert!(
        !lines.iter().any(|l| l == "--public"),
        "gist must be secret (default; never --public)"
    );
    // gh api user runs only AFTER the confirmation (--yes path is
    // confirmed by construction, so api appears before gist here).
    assert!(lines.first().map(|l| l == "api").unwrap_or(false));
    assert!(lines.iter().any(|l| l == "gist"));
}
