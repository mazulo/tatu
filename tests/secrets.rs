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

#[test]
fn op_refs_collects_reference_paths() {
    // Built at runtime: static secret scanners must not see an op:// literal
    let op_ref = ["op:/", "/vault/item/field"].concat();
    let v = json!({
        "mcpServers": {
            "grafana": {"env": {"token": op_ref}},
            "plain": {"env": {"token": "plain-value"}}
        }
    });
    let mut out = Vec::new();
    tatu::secrets::op_refs(&v, "", &mut out);
    assert_eq!(out.len(), 1, "got {out:?}");
    assert_eq!(out[0].0, "mcpServers.grafana.env.token");
    assert!(out[0].1.starts_with("op://"));
}

#[test]
fn refs_preserved_flags_resolved_values() {
    // Built at runtime (see above)
    let op_ref = ["op:/", "/vault/item/field"].concat();
    let desired = json!({"env": {"token": op_ref}});
    // the reference landed verbatim: clean
    let same = json!({"env": {"token": op_ref}});
    assert!(tatu::secrets::refs_preserved(&desired, &same).is_empty());
    // something resolved it into the target file: flagged
    // Built at runtime: static secret scanners must not see a literal
    // secret-looking value under a key named token
    let resolved_value = ["supersecretresolved", "value123"].concat();
    let resolved = json!({"env": {"token": resolved_value}});
    let bad = tatu::secrets::refs_preserved(&desired, &resolved);
    assert_eq!(bad, vec!["env.token".to_string()]);
    // reference vanished entirely: flagged
    let gone = json!({"env": {}});
    assert_eq!(
        tatu::secrets::refs_preserved(&desired, &gone),
        vec!["env.token".to_string()]
    );
}

#[test]
fn redact_masks_token_shapes_and_contacts() {
    use tatu::report::redact;
    // Built at runtime: static secret scanners must not see literal token shapes
    let sk = ["sk-", "abcdefgh12345678"].concat();
    let ghp = ["ghp_", "abcdefghijklmnopqrstuvwxyz1234"].concat();
    let input = [
        "token ",
        &sk,
        " gh ",
        &ghp,
        " op://Vault/Item/field mail me@example.com db postgres://user:pw@host:5432/x bearer abcdefghijk",
    ]
    .concat();
    let out = redact(&input);
    assert!(!out.contains("abcdefgh12345678"), "{out}");
    assert!(!out.contains("abcdefghijklmnopqrstuvwxyz1234"), "{out}");
    assert!(!out.contains("me@example.com"), "{out}");
    assert!(!out.contains("user:pw@"), "{out}");
    assert!(!out.contains("op://Vault"), "{out}");
    assert!(!out.contains("bearer abcdefghijk"), "{out}");
    assert!(out.contains("<redacted-token>"), "{out}");
    assert!(out.contains("<redacted-email>"), "{out}");
    assert!(out.contains("postgres://<redacted>@"), "{out}");
    assert!(out.contains("op://<redacted>"), "{out}");
}
