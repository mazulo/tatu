use serde_json::json;
use tatu::secrets::scan;

#[test]
fn scan_flags_plaintext_secrets_with_exact_paths() {
    // Built at runtime: static secret scanners must not see an op:// literal
    // in a security tool's own tests.
    let op_ref = ["op:/", "/vault/item/field"].concat();
    let v = json!({
        "mcpServers": {
            "example-a": {
                "env": {
                    "my_token": "plain-value-not-a-real-credential",
                    "REGION": "us-central1"
                }
            },
            "example-b": {
                "env": {
                    "my_secret": op_ref,
                    "other_field": "${MY_FIELD}",
                    "dollar_field": "$MY_FIELD",
                    "FLAG": "true",
                    "EMPTY_FIELD": ""
                }
            }
        }
    });
    let mut out = Vec::new();
    scan(&v, "", &mut out);
    assert_eq!(out.len(), 1, "got {out:?}");
    assert_eq!(out[0], "mcpServers.example-a.env.my_token");
}

#[test]
fn scan_descends_into_arrays_and_nested_keys() {
    let v = json!({
        "servers": [
            {"name": "a", "my_password": "plain-text-value"},
            {"name": "b", "my_password": ""}
        ]
    });
    let mut out = Vec::new();
    scan(&v, "", &mut out);
    assert_eq!(out, vec!["servers[0].my_password".to_string()]);
}

#[test]
fn json_merge_caveats_flag_the_secret_paths() {
    use tatu::provider::Provider;
    use tatu::providers::jsonmerge::JsonMerge;

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("desired.json");
    std::fs::write(
        &source,
        r#"{"mcpServers": {"g": {"env": {"my_token": "plain-value"}}}}"#,
    )
    .unwrap();
    let jm = JsonMerge {
        target: dir.path().join("target.json"),
        source,
    };
    let caveats = jm.caveats();
    assert!(caveats[0].contains("mcpServers.g.env.my_token"));
    assert!(
        caveats
            .iter()
            .any(|c| c.contains("keep the manifest repo private"))
    );
}
