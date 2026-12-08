use tatu::manifest::{Manifest, ManifestError};

fn write(dir: &std::path::Path, name: &str, content: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, content).unwrap();
    p
}

const BASE: &str = r#"
schema_version = 1

[[step]]
id = "a"
group = "g1"
provider = "cask"
name = "x"

[[step]]
id = "b"
group = "g2"
provider = "cask"
name = "y"

[[step]]
id = "c"
group = "g3"
provider = "cask"
name = "z"
"#;

#[test]
fn layers_replace_add_and_remove() {
    let dir = tempfile::tempdir().unwrap();
    let base = write(dir.path(), "base.toml", BASE);
    let overlay = write(
        dir.path(),
        "mine.toml",
        r#"
schema_version = 1

remove = ["c"]

[[step]]
id = "a"
group = "g1"
provider = "brew_pkg"
name = "replaced-pkg"
upgrade = true

[[step]]
id = "d"
group = "personal"
provider = "cask"
name = "w"
"#,
    );

    let (merged, summary) = Manifest::load_layers(&base, &[overlay]).unwrap();
    let ids: Vec<&str> = merged.steps.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["a", "b", "d"]);

    // a was replaced with the overlay's version
    let a = merged.steps.iter().find(|s| s.id == "a").unwrap();
    match &a.provider {
        tatu::manifest::Provider::BrewPkg { name, upgrade } => {
            assert_eq!(name, "replaced-pkg");
            assert!(*upgrade);
        }
        other => panic!("expected BrewPkg, got {other:?}"),
    }
    assert_eq!(a.group, "g1");

    assert_eq!(summary.base_steps, 3);
    assert_eq!(summary.layers.len(), 1);
    let r = &summary.layers[0];
    assert_eq!((r.added, r.replaced, r.removed), (1, 1, 1));
    assert_eq!(r.name, "mine.toml");
}

#[test]
fn layers_chain_two_overlays() {
    let dir = tempfile::tempdir().unwrap();
    let base = write(dir.path(), "base.toml", BASE);
    let o1 = write(
        dir.path(),
        "o1.toml",
        "schema_version = 1\n[[step]]\nid = \"a\"\ngroup = \"g1\"\nprovider = \"cask\"\nname = \"x2\"\n",
    );
    let o2 = write(
        dir.path(),
        "o2.toml",
        "schema_version = 1\nremove = [\"a\"]\n[[step]]\nid = \"e\"\ngroup = \"g4\"\nprovider = \"cask\"\nname = \"v\"\n",
    );

    let (merged, summary) = Manifest::load_layers(&base, &[o1, o2]).unwrap();
    let ids: Vec<&str> = merged.steps.iter().map(|s| s.id.as_str()).collect();
    // o1 replaced a; o2 removed a again and added e
    assert_eq!(ids, vec!["b", "c", "e"]);
    assert_eq!(summary.layers.len(), 2);
    assert_eq!(summary.layers[1].removed, 1);
}

#[test]
fn layers_reject_remove_of_unknown_id() {
    let dir = tempfile::tempdir().unwrap();
    let base = write(dir.path(), "base.toml", BASE);
    let overlay = write(
        dir.path(),
        "bad.toml",
        "schema_version = 1\nremove = [\"ghost\"]\n",
    );
    let err = Manifest::load_layers(&base, &[overlay]).unwrap_err();
    assert!(
        matches!(err, ManifestError::UnknownRemove { .. }),
        "got {err:?}"
    );
}

#[test]
fn layers_reject_schema_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let base = write(dir.path(), "base.toml", BASE);
    let overlay = write(
        dir.path(),
        "future.toml",
        "schema_version = 2\n[[step]]\nid = \"a\"\ngroup = \"g1\"\nprovider = \"cask\"\nname = \"x\"\n",
    );
    let err = Manifest::load_layers(&base, &[overlay]).unwrap_err();
    assert!(
        matches!(err, ManifestError::OverlaySchema { .. }),
        "got {err:?}"
    );
}

#[test]
fn layers_reject_duplicate_id_inside_overlay() {
    let dir = tempfile::tempdir().unwrap();
    let base = write(dir.path(), "base.toml", BASE);
    let overlay = write(
        dir.path(),
        "dup.toml",
        "schema_version = 1\n[[step]]\nid = \"n\"\ngroup = \"g\"\nprovider = \"cask\"\nname = \"p\"\n[[step]]\nid = \"n\"\ngroup = \"g\"\nprovider = \"cask\"\nname = \"q\"\n",
    );
    let err = Manifest::load_layers(&base, &[overlay]).unwrap_err();
    assert!(matches!(err, ManifestError::DuplicateId(_)), "got {err:?}");
}

#[test]
fn no_overlays_keeps_base_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let base = write(dir.path(), "base.toml", BASE);
    let (merged, summary) = Manifest::load_layers(&base, &[]).unwrap();
    assert_eq!(merged.steps.len(), 3);
    assert_eq!(summary.base_steps, 3);
    assert!(summary.layers.is_empty());
}
