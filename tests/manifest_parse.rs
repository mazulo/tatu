use tatu::journal::{Journal, input_hash};
use tatu::manifest::{Manifest, ManifestError, Provider};
use tatu::plan;
use tatu::provider::{CheckStatus, Provider as P};

const GOOD: &str = r#"
schema_version = 1

[[step]]
id = "tap-commure"
group = "brew"
provider = "brew_tap"
name = "commure/packages"

[[step]]
id = "pkg-gh"
group = "brew"
after = ["tap-commure"]
provider = "brew_pkg"
name = "gh"
upgrade = true

[[step]]
id = "cask-maccy"
group = "brew"
provider = "cask"
name = "maccy"

[[step]]
id = "demo-echo"
group = "demo"
provider = "cmd"
run = "echo hi > /tmp/tatu-demo"
check = "test -f /tmp/tatu-demo"
files = ["~/.zshrc"]
"#;

fn parse(text: &str) -> Manifest {
    toml::from_str(text).expect("manifest should parse")
}

#[test]
fn parses_good_manifest() {
    let m = parse(GOOD);
    assert_eq!(m.schema_version, 1);
    assert_eq!(m.steps.len(), 4);
    assert_eq!(m.steps[0].provider.kind(), "brew_tap");
    match &m.steps[1].provider {
        Provider::BrewPkg { name, upgrade } => {
            assert_eq!(name, "gh");
            assert!(*upgrade);
        }
        other => panic!("expected BrewPkg, got {other:?}"),
    }
    assert_eq!(m.steps[1].after, vec!["tap-commure"]);
}

#[test]
fn rejects_unknown_schema_version() {
    let text = "schema_version = 99\n[[step]]\nid = \"a\"\ngroup = \"g\"\nprovider = \"cask\"\nname = \"x\"\n";
    let path = write_temp(text);
    let err = Manifest::load(&path).unwrap_err();
    assert!(
        matches!(err, ManifestError::Schema { found: 99, .. }),
        "got {err:?}"
    );
}

#[test]
fn rejects_duplicate_ids() {
    let text = "schema_version = 1\n[[step]]\nid = \"a\"\ngroup = \"g\"\nprovider = \"cask\"\nname = \"x\"\n[[step]]\nid = \"a\"\ngroup = \"g\"\nprovider = \"cask\"\nname = \"y\"\n";
    let path = write_temp(text);
    let err = Manifest::load(&path).unwrap_err();
    assert!(matches!(err, ManifestError::DuplicateId(_)), "got {err:?}");
}

#[test]
fn rejects_unknown_dependency() {
    let text = "schema_version = 1\n[[step]]\nid = \"a\"\ngroup = \"g\"\nafter = [\"ghost\"]\nprovider = \"cask\"\nname = \"x\"\n";
    let path = write_temp(text);
    let err = Manifest::load(&path).unwrap_err();
    assert!(matches!(err, ManifestError::UnknownDep(..)), "got {err:?}");
}

#[test]
fn rejects_dependency_cycle() {
    let text = "schema_version = 1\n[[step]]\nid = \"a\"\ngroup = \"g\"\nafter = [\"b\"]\nprovider = \"cask\"\nname = \"x\"\n[[step]]\nid = \"b\"\ngroup = \"g\"\nafter = [\"a\"]\nprovider = \"cask\"\nname = \"y\"\n";
    let m = parse(text);
    let err = plan::resolve(&m, std::path::Path::new("."), None, None).unwrap_err();
    assert!(matches!(err, ManifestError::Cycle(_)), "got {err:?}");
}

#[test]
fn resolve_orders_and_filters_by_group() {
    let m = parse(GOOD);
    let all = plan::resolve(&m, std::path::Path::new("."), None, None).unwrap();
    let ids: Vec<&str> = all.iter().map(|p| p.step.id.as_str()).collect();
    // tap-commure must come before pkg-gh despite declaration order allowing it
    assert!(
        ids.iter().position(|x| *x == "tap-commure").unwrap()
            < ids.iter().position(|x| *x == "pkg-gh").unwrap()
    );
    assert_eq!(all.len(), 4);

    let only = plan::resolve(
        &m,
        std::path::Path::new("."),
        Some(&["demo".to_string()]),
        None,
    )
    .unwrap();
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].step.id, "demo-echo");

    let skip = plan::resolve(
        &m,
        std::path::Path::new("."),
        None,
        Some(&["brew".to_string()]),
    )
    .unwrap();
    assert_eq!(skip.len(), 1);
    assert_eq!(skip[0].step.id, "demo-echo");
}

#[test]
fn journal_roundtrip_and_failure_semantics() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    let mut jr = Journal::load(&path);
    assert!(!jr.is_ok("s", "h1"));
    assert!(!jr.failed("s"));

    jr.record("s", "h1", true).unwrap();
    assert!(jr.is_ok("s", "h1"));
    assert!(!jr.failed("s"));

    // same id, new hash -> no longer ok (inputs changed, must re-run)
    jr.record("s", "h2", true).unwrap();
    assert!(!jr.is_ok("s", "h1"));
    assert!(jr.is_ok("s", "h2"));

    // failure always re-runs
    jr.record("s", "h2", false).unwrap();
    assert!(jr.failed("s"));
    assert!(!jr.is_ok("s", "h2"));

    // reload from disk
    let jr2 = Journal::load(&path);
    assert!(jr2.failed("s"));

    // corrupt state loads as empty, never panics
    std::fs::write(&path, "not json").unwrap();
    assert!(Journal::load(&path).entries_count() == 0);
}

#[test]
fn input_hash_changes_with_referenced_file_content() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("script.txt");
    std::fs::write(&f, "v1").unwrap();
    let p_str = f.to_str().unwrap().to_string();

    let h1 = input_hash("run", "check", std::slice::from_ref(&p_str));
    assert_eq!(h1, input_hash("run", "check", std::slice::from_ref(&p_str)));

    std::fs::write(&f, "v2").unwrap();
    let h2 = input_hash("run", "check", &[p_str]);
    assert_ne!(h1, h2);
}

#[test]
fn cmd_check_tests_effect() {
    let ok = tatu::providers::cmd::Cmd {
        run: "true".into(),
        check: "true".into(),
        files: vec![],
    };
    let missing = tatu::providers::cmd::Cmd {
        run: "true".into(),
        check: "false".into(),
        files: vec![],
    };
    assert_eq!(ok.check().unwrap(), CheckStatus::Ok);
    assert_eq!(missing.check().unwrap(), CheckStatus::Missing);
    assert!(!ok.convergent());
    assert!(ok.journal_key().is_some());
}

#[test]
fn provider_kind_reported() {
    let c = tatu::providers::cmd::Cmd {
        run: "true".into(),
        check: "true".into(),
        files: vec![],
    };
    assert_eq!(P::kind(&c), "cmd");
    assert_eq!(P::describe(&c), "true");
}

fn write_temp(text: &str) -> std::path::PathBuf {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tatu.toml");
    std::fs::write(&path, text).unwrap();
    // keep the tempdir alive for the call duration by leaking it; tests are short-lived
    std::mem::forget(dir);
    path
}
