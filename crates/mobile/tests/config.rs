use serde_json::{Value, json};

#[test]
fn only_the_local_launcher_is_bundled_and_no_webview_gets_a_permission() {
    let config: Value =
        serde_json::from_str(&std::fs::read_to_string("tauri.conf.json").unwrap()).unwrap();
    assert_eq!(config["build"]["frontendDist"], "ui");
    assert_eq!(config["build"]["features"], json!(["app"]));
    assert!(config["build"]["devUrl"].is_null());
    assert!(config["bundle"]["resources"].is_null());
    assert!(config["bundle"]["externalBin"].is_null());
    assert_eq!(config["app"]["windows"], json!([]));
    assert_eq!(config["app"]["withGlobalTauri"], false);
    // An empty capabilities *array* would implicitly enable capability files.
    assert_eq!(
        config["app"]["security"]["capabilities"],
        json!([
            {"identifier":"no-ipc", "local":false, "permissions":[]}
        ])
    );
    assert!(config["plugins"].is_null());
    let csp = config["app"]["security"]["csp"].as_str().unwrap();
    for directive in [
        "default-src 'none'",
        "form-action 'none'",
        "base-uri 'none'",
        "script-src 'self'",
    ] {
        assert!(csp.split("; ").any(|entry| entry == directive));
    }
}
