use serde_json::json;
use tatu::secrets::scan;

#[test]
fn scan_flags_plaintext_secrets_with_exact_paths() {
    let v = json!({
        "mcpServers": {
            "grafana": {
                "env": {
                    "GRAFANA_SERVICE_ACCOUNT_TOKEN": "glsa_realtoken123",
                    "REGION": "us-central1"
                }
            },
            "sentry": {
                "env": {
                    "SENTRY_TOKEN": "op://Private/sentry/token",
                    "OTHER_TOKEN": "${SENTRY_TOKEN}",
                    "DOLLAR_TOKEN": "$MY_TOKEN",
                    "FLAG": "true",
                    "EMPTY_TOKEN": ""
                }
            }
        }
    });
    let mut out = Vec::new();
    scan(&v, "", &mut out);
    assert_eq!(out.len(), 1, "got {out:?}");
    assert_eq!(
        out[0],
        "mcpServers.grafana.env.GRAFANA_SERVICE_ACCOUNT_TOKEN"
    );
}

#[test]
fn scan_descends_into_arrays_and_nested_keys() {
    let v = json!({
        "servers": [
            {"name": "a", "password": "hunter2"},
            {"name": "b", "password": ""}
        ]
    });
    let mut out = Vec::new();
    scan(&v, "", &mut out);
    assert_eq!(out, vec!["servers[0].password".to_string()]);
}

#[test]
fn json_merge_caveats_flag_the_secret_paths() {
    use tatu::provider::Provider;
    use tatu::providers::jsonmerge::JsonMerge;

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("desired.json");
    std::fs::write(
        &source,
        r#"{"mcpServers": {"g": {"env": {"TOKEN_X": "abc123"}}}}"#,
    )
    .unwrap();
    let jm = JsonMerge {
        target: dir.path().join("target.json"),
        source,
    };
    let caveats = jm.caveats();
    assert!(caveats[0].contains("mcpServers.g.env.TOKEN_X"));
    assert!(
        caveats
            .iter()
            .any(|c| c.contains("keep the manifest repo private"))
    );
}
