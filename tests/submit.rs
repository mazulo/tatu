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
/// gist stdin, handles `repo create`, and can be told to fail gist calls.
fn write_fake_gh(dir: &Path) -> PathBuf {
    let script = dir.join("gh");
    std::fs::write(
        &script,
        concat!(
            "#!/bin/sh\n",
            "printf '%s\\n' \"$@\" >> \"$FAKE_GH_CALLS\"\n",
            "if [ \"$1\" = api ]; then echo testuser; exit 0; fi\n",
            "if [ \"$FAKE_GH_REPO_EXISTS\" = 1 ] && [ \"$1\" = repo ]; then\n",
            "  echo \"GraphQL: Name already exists\" >&2; exit 1\n",
            "fi\n",
            "if [ \"$1\" = repo ]; then echo \"https://github.com/testuser/$3\"; exit 0; fi\n",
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

/// Fake `git`: records its CWD and argv one arg per line, always
/// succeeds unless a mode env var says otherwise.
fn write_fake_git(dir: &Path) -> PathBuf {
    let script = dir.join("git");
    std::fs::write(
        &script,
        concat!(
            "#!/bin/sh\n",
            "printf 'PWD:%s\\n' \"$PWD\" >> \"$FAKE_GIT_CALLS\"\n",
            "printf '%s\\n' \"$@\" >> \"$FAKE_GIT_CALLS\"\n",
            "printf -- '----\\n' >> \"$FAKE_GIT_CALLS\"\n",
            "if [ \"$FAKE_GIT_NOTHING_TO_COMMIT\" = 1 ]; then\n",
            "  case \"$*\" in *commit*)\n",
            "    echo \"nothing to commit, working tree clean\"\n",
            "    exit 1\n",
            "  ;; esac\n",
            "fi\n",
            "exit 0\n",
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

#[test]
fn submit_masks_secrets_before_shipping() {
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join("tatu.toml");
    // Signature built at runtime: secret scanners must not see a
    // contiguous token prefix in this source file.
    let sig = String::from("g") + "hp_";
    let token = format!("{sig}{}", "1".repeat(40));
    let body = format!("# comment carrying a fake token: {token}\n{MANIFEST}");
    std::fs::write(&manifest, body).unwrap();

    let gh = write_fake_gh(dir.path());
    let calls = dir.path().join("calls.txt");
    let stdin_capture = dir.path().join("stdin.txt");
    let out = Command::new(tatu_bin())
        .args(["submit", "--manifest", manifest.to_str().unwrap(), "--yes"])
        .env("TATU_GH_BIN", &gh)
        .env("FAKE_GH_CALLS", &calls)
        .env("FAKE_GH_STDIN", &stdin_capture)
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("MASKED"), "masking must be visible");
    let gist = std::fs::read_to_string(&stdin_capture).unwrap();
    assert!(
        !gist.contains(&token),
        "raw token must never leave the machine"
    );
}

#[test]
fn submit_redacts_the_note_in_the_gist_description() {
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join("tatu.toml");
    std::fs::write(&manifest, MANIFEST).unwrap();
    let sig = String::from("g") + "hp_";
    let token = format!("{sig}{}", "1".repeat(40));
    let note = format!("ping {token}");

    let gh = write_fake_gh(dir.path());
    let calls = dir.path().join("calls.txt");
    let stdin_capture = dir.path().join("stdin.txt");
    let out = Command::new(tatu_bin())
        .args([
            "submit",
            "--manifest",
            manifest.to_str().unwrap(),
            "--note",
            &note,
            "--yes",
        ])
        .env("TATU_GH_BIN", &gh)
        .env("FAKE_GH_CALLS", &calls)
        .env("FAKE_GH_STDIN", &stdin_capture)
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = std::fs::read_to_string(&calls).unwrap();
    let desc_line = calls
        .lines()
        .find(|l| l.starts_with("tatu manifest"))
        .expect("description argv must be recorded");
    assert!(
        !desc_line.contains(&token),
        "note token must be masked in the gist description"
    );
}

#[test]
fn submit_flags_cmd_steps_in_the_summary() {
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join("tatu.toml");
    let body = format!(
        "{MANIFEST}\n[[step]]\nid = \"demo-cmd\"\ngroup = \"demo\"\nprovider = \"cmd\"\nrun = \"echo hi\"\ncheck = \"true\"\n"
    );
    std::fs::write(&manifest, body).unwrap();

    let gh = write_fake_gh(dir.path());
    let calls = dir.path().join("calls.txt");
    let stdin_capture = dir.path().join("stdin.txt");
    let out = Command::new(tatu_bin())
        .args(["submit", "--manifest", manifest.to_str().unwrap(), "--yes"])
        .env("TATU_GH_BIN", &gh)
        .env("FAKE_GH_CALLS", &calls)
        .env("FAKE_GH_STDIN", &stdin_capture)
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("cmd steps") && stdout.contains("demo-cmd"),
        "cmd step ids must be listed: {stdout}"
    );
}

#[test]
fn submit_shows_masked_ssh_git_url_before_shipping() {
    // git@github.com is email-shaped: the redacted copy ships with the
    // url masked, and the user must SEE that line before it goes.
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join("tatu.toml");
    let body = format!(
        "{MANIFEST}\n[[step]]\nid = \"repo-tatu\"\ngroup = \"repos\"\nprovider = \"git_repo\"\nurl = \"git@github.com:mazulo/tatu.git\"\npath = \"~/dev/tatu\"\n"
    );
    std::fs::write(&manifest, body).unwrap();

    let gh = write_fake_gh(dir.path());
    let calls = dir.path().join("calls.txt");
    let stdin_capture = dir.path().join("stdin.txt");
    let out = Command::new(tatu_bin())
        .args(["submit", "--manifest", manifest.to_str().unwrap(), "--yes"])
        .env("TATU_GH_BIN", &gh)
        .env("FAKE_GH_CALLS", &calls)
        .env("FAKE_GH_STDIN", &stdin_capture)
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("MASKED"),
        "the masked git url must be listed before shipping: {stdout}"
    );
    let gist = std::fs::read_to_string(&stdin_capture).unwrap();
    assert!(
        !gist.contains("git@github.com"),
        "the ssh url must ship masked"
    );
}

#[test]
fn submit_aborts_when_redaction_changes_step_ids() {
    // An email-shaped step id gets masked → ids differ → hard abort,
    // nothing leaves the machine.
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join("tatu.toml");
    let body = format!(
        "{MANIFEST}\n[[step]]\nid = \"dev@example.com\"\ngroup = \"brew\"\nprovider = \"brew_pkg\"\nname = \"jq\"\n"
    );
    std::fs::write(&manifest, body).unwrap();

    let gh = write_fake_gh(dir.path());
    let calls = dir.path().join("calls.txt");
    let stdin_capture = dir.path().join("stdin.txt");
    let out = Command::new(tatu_bin())
        .args(["submit", "--manifest", manifest.to_str().unwrap(), "--yes"])
        .env("TATU_GH_BIN", &gh)
        .env("FAKE_GH_CALLS", &calls)
        .env("FAKE_GH_STDIN", &stdin_capture)
        .output()
        .unwrap();

    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("redaction changed the manifest steps"),
        "stderr: {stderr}"
    );
    assert!(
        !calls.exists(),
        "gh must not be called when refusing to ship"
    );
}

#[test]
fn submit_fails_loud_on_invalid_manifest_without_calling_gh() {
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join("tatu.toml");
    std::fs::write(&manifest, "schema_version = 999\n").unwrap();

    let gh = write_fake_gh(dir.path());
    let calls = dir.path().join("calls.txt");
    let out = Command::new(tatu_bin())
        .args(["submit", "--manifest", manifest.to_str().unwrap(), "--yes"])
        .env("TATU_GH_BIN", &gh)
        .env("FAKE_GH_CALLS", &calls)
        .output()
        .unwrap();

    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("invalid manifest"), "stderr: {stderr}");
    assert!(
        !calls.exists(),
        "gh must not be called when the manifest is invalid"
    );
}

#[test]
fn submit_reports_gh_failure_with_stderr_tail() {
    let fx = Fixture::new();
    let out = fx.run_env(
        &[
            "submit",
            "--manifest",
            fx.manifest.to_str().unwrap(),
            "--yes",
        ],
        &[("FAKE_GH_FAIL", "1")],
    );

    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("gh gist create failed"), "stderr: {stderr}");
    assert!(stderr.contains("quota exceeded"), "stderr: {stderr}");
}

#[test]
fn submit_rejects_overlay_layers() {
    let fx = Fixture::new();
    let overlay = fx.dir.path().join("overlay.toml");
    std::fs::write(&overlay, "schema_version = 1\n").unwrap();
    let out = fx.run(&[
        "submit",
        "--manifest",
        fx.manifest.to_str().unwrap(),
        "--overlay",
        overlay.to_str().unwrap(),
        "--yes",
    ]);

    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("overlay layers are not supported"),
        "stderr: {stderr}"
    );
    assert!(
        !fx.dir.path().join("calls.txt").exists(),
        "gh must not be called"
    );
}

#[test]
fn submit_without_yes_fails_cleanly_when_not_a_tty() {
    // nextest pipes stdin: the inquire prompt errors instead of hanging;
    // the user gets the --yes hint and nothing is sent.
    let fx = Fixture::new();
    let out = fx.run(&["submit", "--manifest", fx.manifest.to_str().unwrap()]);

    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("confirmation failed"), "stderr: {stderr}");
    assert!(
        !fx.dir.path().join("calls.txt").exists(),
        "nothing may be sent before confirmation"
    );
}

/// Manifest with a file-backed step + a files/ tree, for the repo channel.
struct RepoFixture {
    dir: TempDir,
    manifest: PathBuf,
}

impl RepoFixture {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let manifest = dir.path().join("tatu.toml");
        std::fs::create_dir_all(dir.path().join("files").join("rules")).unwrap();
        std::fs::write(
            &manifest,
            concat!(
                "schema_version = 1\n\n",
                "[[step]]\n",
                "id = \"pkg-gh\"\n",
                "group = \"brew\"\n",
                "provider = \"brew_pkg\"\n",
                "name = \"gh\"\n\n",
                "[[step]]\n",
                "id = \"rule-x\"\n",
                "group = \"files\"\n",
                "provider = \"file\"\n",
                "source = \"files/rules/x.mdc\"\n",
                "target = \"~/.cursor/rules/x.mdc\"\n",
                "mode = \"whole\"\n",
            ),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("files/rules/x.mdc"),
            "rule content, nothing secret\n",
        )
        .unwrap();
        RepoFixture { dir, manifest }
    }

    fn run(&self, extra: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
        let gh = write_fake_gh(self.dir.path());
        let git = write_fake_git(self.dir.path());
        let gh_calls = self.dir.path().join("gh-calls.txt");
        let git_calls = self.dir.path().join("git-calls.txt");
        let stdin_capture = self.dir.path().join("stdin.txt");
        let mut cmd = Command::new(tatu_bin());
        cmd.env("TATU_GH_BIN", &gh)
            .env("TATU_GIT_BIN", &git)
            .env("FAKE_GH_CALLS", &gh_calls)
            .env("FAKE_GIT_CALLS", &git_calls)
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

fn lines_of(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

/// The fake git records one block per invocation: `PWD:<dir>` followed
/// by argv, separated by `----`.
fn git_invocations(path: &Path) -> Vec<Vec<String>> {
    let mut invocations: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for line in lines_of(path) {
        if line == "----" {
            if !current.is_empty() {
                invocations.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        invocations.push(current);
    }
    invocations
}

#[test]
fn submit_repo_ships_manifest_and_files_to_a_private_repo() {
    let fx = RepoFixture::new();
    let out = fx.run(
        &[
            "submit",
            "--manifest",
            fx.manifest.to_str().unwrap(),
            "--repo",
            "test-setup",
            "--yes",
        ],
        &[],
    );

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("https://github.com/testuser/test-setup"));

    let gh = lines_of(&fx.dir.path().join("gh-calls.txt"));
    let create_idx = gh
        .iter()
        .position(|l| l == "create")
        .expect("gh repo create must be called");
    assert_eq!(gh[create_idx - 1], "repo");
    assert!(gh.contains(&"--private".to_string()));

    let git = lines_of(&fx.dir.path().join("git-calls.txt"));
    assert!(git.contains(&"init".to_string()));
    assert!(git.contains(&"add".to_string()));
    assert!(git.contains(&"push".to_string()));
    let remote_idx = git
        .iter()
        .position(|l| l == "origin")
        .expect("remote add must name origin");
    assert_eq!(
        git[remote_idx + 1],
        "git@github.com:testuser/test-setup.git"
    );
}

#[test]
fn submit_repo_blocks_maskable_files_shipped_with_yes() {
    // files/ carrying a token must not silently ship with --yes: the
    // user has to review. Runtime-built signature, never a literal.
    let fx = RepoFixture::new();
    let sig = String::from("g") + "hp_";
    let token = format!("{sig}{}", "1".repeat(40));
    std::fs::write(
        fx.dir.path().join("files/rules/x.mdc"),
        format!("rule content\nsecret: {token}\n"),
    )
    .unwrap();

    let out = fx.run(
        &[
            "submit",
            "--manifest",
            fx.manifest.to_str().unwrap(),
            "--repo",
            "test-setup",
            "--yes",
        ],
        &[],
    );

    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("re-run without --yes"), "stderr: {stderr}");
    assert!(
        !fx.dir.path().join("gh-calls.txt").exists(),
        "gh must not be called when maskable content is refused"
    );
}

#[test]
fn submit_repo_updates_an_existing_repo() {
    let fx = RepoFixture::new();
    let out = fx.run(
        &[
            "submit",
            "--manifest",
            fx.manifest.to_str().unwrap(),
            "--repo",
            "test-setup",
            "--yes",
        ],
        &[("FAKE_GH_REPO_EXISTS", "1")],
    );

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("already exists"),
        "existing repo should be handled as an update: {stdout}"
    );
    let git = git_invocations(&fx.dir.path().join("git-calls.txt"));
    assert!(
        git.iter().any(|c| c[3] == "push"),
        "an existing repo must still get the push"
    );
    // Update mode: align to the remote tip so the push fast-forwards
    // instead of dying on non-fast-forward.
    assert!(
        git.iter().any(|c| c[3] == "fetch"),
        "update mode must fetch the remote tip"
    );
    assert!(
        git.iter().any(|c| c[3] == "reset"),
        "update mode must reset to the remote tip"
    );
}

#[test]
fn submit_repo_tolerates_a_clean_re_run() {
    // Re-submitting with nothing new: git commit prints "nothing to
    // commit" on STDOUT and exits 1; that is a happy no-op, not a
    // failure.
    let fx = RepoFixture::new();
    let out = fx.run(
        &[
            "submit",
            "--manifest",
            fx.manifest.to_str().unwrap(),
            "--repo",
            "test-setup",
            "--yes",
        ],
        &[("FAKE_GIT_NOTHING_TO_COMMIT", "1")],
    );

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let git = git_invocations(&fx.dir.path().join("git-calls.txt"));
    assert!(
        git.iter().any(|c| c[3] == "push"),
        "a clean re-run must still push"
    );
}

#[test]
fn submit_gist_warns_when_steps_reference_files() {
    let fx = RepoFixture::new();
    let gh = write_fake_gh(fx.dir.path());
    let calls = fx.dir.path().join("calls.txt");
    let stdin_capture = fx.dir.path().join("stdin.txt");
    let out = Command::new(tatu_bin())
        .args([
            "submit",
            "--manifest",
            fx.manifest.to_str().unwrap(),
            "--yes",
        ])
        .env("TATU_GH_BIN", &gh)
        .env("FAKE_GH_CALLS", &calls)
        .env("FAKE_GH_STDIN", &stdin_capture)
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("use --repo to include them"),
        "gist mode must warn about file-backed steps: {stdout}"
    );
    let gist = std::fs::read_to_string(&stdin_capture).unwrap();
    assert!(gist.contains("schema_version = 1"));
}
