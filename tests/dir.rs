use tatu::provider::{CheckStatus, Provider};
use tatu::providers::dir::DirProvider;

fn make_tree(root: &std::path::Path, files: &[(&str, &str)]) {
    for (rel, content) in files {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }
}

#[test]
fn dir_check_missing_ok_drift_and_apply_with_backup() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    make_tree(
        &src,
        &[("SKILL.md", "hello"), ("scripts/run.py", "print(1)\n")],
    );

    let target = dir.path().join("dst");
    let d = DirProvider::new(src.clone(), target.to_string_lossy().into_owned());

    // missing target
    assert_eq!(d.check().unwrap(), CheckStatus::Missing);
    d.apply(&CheckStatus::Missing).unwrap();
    assert_eq!(d.check().unwrap(), CheckStatus::Ok);

    // drift: one file edited inside the skill
    std::fs::write(target.join("SKILL.md"), "edited").unwrap();
    match d.check().unwrap() {
        CheckStatus::Drift(p) => assert!(p[0].contains("SKILL.md")),
        other => panic!("expected drift, got {other:?}"),
    }

    // apply replaces with a one-shot backup
    d.apply(&CheckStatus::Drift(vec![])).unwrap();
    assert_eq!(
        std::fs::read_to_string(target.join("SKILL.md")).unwrap(),
        "hello"
    );
    assert_eq!(
        std::fs::read_to_string(target.with_extension("tatu-bak").join("SKILL.md")).unwrap(),
        "edited"
    );
    assert_eq!(d.check().unwrap(), CheckStatus::Ok);

    // extra file in the target is drift too
    std::fs::write(target.join("extra.txt"), "junk").unwrap();
    match d.check().unwrap() {
        CheckStatus::Drift(p) => assert!(p.iter().any(|x| x.contains("extra"))),
        other => panic!("expected drift, got {other:?}"),
    }
}
