use rmcp::ServiceExt;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

/// A configuration in `dir` whose master key is the file backend's, so that no test reaches the
/// real keychain.
fn config(dir: &std::path::Path, token: &str) -> fronde_hub::config::Config {
    let token_file = dir.join("token");
    fronde_hub::private::write(&token_file, token).unwrap();
    let toml = format!(
        "[server]\nlisten = \"127.0.0.1:0\"\ntoken = {{ file = {:?} }}\n[data]\ndir = {:?}\ntimezone = \"Europe/Paris\"\n[memory]\ngit = false\n[secrets]\nbackend = \"file\"\nmaster_key = {{ file = {:?} }}\n",
        token_file.display().to_string(),
        dir.join("data").display().to_string(),
        dir.join("master.key").display().to_string()
    );
    toml::from_str(&toml).unwrap()
}

#[tokio::test]
async fn health_without_token() {
    let dir = tempfile::tempdir().unwrap();
    let (addr, _h) = fronde::start(config(dir.path(), TOKEN)).await.unwrap();
    let r = reqwest::get(format!("http://{addr}/health")).await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.text().await.unwrap(), "ok");
}

#[tokio::test]
async fn mcp_rejects_missing_or_wrong_token() {
    let dir = tempfile::tempdir().unwrap();
    let (addr, _h) = fronde::start(config(dir.path(), TOKEN)).await.unwrap();
    let c = reqwest::Client::new();
    let url = format!("http://{addr}/mcp");
    assert_eq!(c.post(&url).send().await.unwrap().status(), 401);
    let wrong = c
        .post(&url)
        .bearer_auth("0123456789abcdef0123456789abcdeX")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), 401);
}

#[tokio::test]
async fn mcp_initialize_and_list_tools() {
    let dir = tempfile::tempdir().unwrap();
    let (addr, _h) = fronde::start(config(dir.path(), TOKEN)).await.unwrap();
    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(format!("http://{addr}/mcp"))
            .auth_header(TOKEN),
    );
    let client = ().serve(transport).await.unwrap();
    let names: Vec<String> = client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    assert!(
        names.contains(&"memory_add".to_string()) && names.contains(&"search_tools".to_string()),
        "{names:?}"
    );
}

#[tokio::test]
async fn command_line_client_uses_the_mcp_endpoint() {
    use serde_json::Value;
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt as _;
    use tokio::process::Command;

    let dir = tempfile::tempdir().unwrap();
    let mut configuration = config(dir.path(), TOKEN);
    let echo = component_entry("echo", &dist("echo.wasm"), &dist("echo.toml"));
    configuration
        .sources
        .push(toml::from_str(echo.strip_prefix("[[sources]]\n").unwrap()).unwrap());
    let (addr, _server) = fronde::start(configuration).await.unwrap();
    let url = format!("http://{addr}/");
    let command = |arguments: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fronde"));
        command
            .env("FRONDE_URL", &url)
            .env("FRONDE_HUB_TOKEN", TOKEN)
            .env("RUST_LOG", "trace")
            .env_remove("FRONDE_LOG")
            .args(arguments)
            .kill_on_drop(true);
        command
    };
    let json = |output: std::process::Output| {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };

    let listed = json(command(&["ls", "memory", "--json"]).output().await.unwrap());
    let names = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names, ["memory_add", "memory_replace", "memory_search"]);

    let echo = json(command(&["ls", "echo", "--json"]).output().await.unwrap());
    assert!(
        echo.as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "echo_sleep")
    );
    let matches = json(
        command(&["search", "milliseconds", "--limit", "1", "--json"])
            .output()
            .await
            .unwrap(),
    );
    assert_eq!(matches[0]["name"], "echo_sleep");

    let hinted = command(&[
        "run",
        "search_tools",
        "--json",
        r#"{"need":"milliseconds","limit":1}"#,
        "--json-output",
    ])
    .output()
    .await
    .unwrap();
    assert_eq!(
        hinted.stderr,
        b"next: Call use_tool with one of these names.\n"
    );
    assert_eq!(json(hinted), matches);

    let timed_out = command(&[
        "run",
        "echo_sleep",
        "--json",
        r#"{"ms":3000}"#,
        "--timeout",
        "1",
    ])
    .output()
    .await
    .unwrap();
    assert_eq!(timed_out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&timed_out.stderr).contains("hub call exceeded --timeout of 1 s"),
        "{}",
        String::from_utf8_lossy(&timed_out.stderr)
    );

    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let broken_pipe = command(&["ls", "--json"])
        .stdout(Stdio::from(writer))
        .output()
        .await
        .unwrap();
    assert!(broken_pipe.status.success(), "{broken_pipe:?}");

    let described = json(
        command(&["describe", "memory_add", "--json", "--url", &url])
            .env("FRONDE_URL", "invalid")
            .output()
            .await
            .unwrap(),
    );
    assert_eq!(
        described["inputSchema"]["properties"]["text"]["type"],
        "string"
    );

    let mut child = command(&["run", "memory_add", "--json", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"file":"memory","text":"Prefers trains"}"#)
        .await
        .unwrap();
    let added = json(child.wait_with_output().await.unwrap());
    assert_eq!(added["file"], "MEMORY.md");
    assert!(
        std::fs::read_to_string(dir.path().join("data/memory/MEMORY.md"))
            .unwrap()
            .contains("Prefers trains")
    );

    let missing = command(&["run", "missing_tool"]).output().await.unwrap();
    assert_eq!(missing.status.code(), Some(1));
    assert!(missing.stdout.is_empty());
    let error = String::from_utf8(missing.stderr).unwrap();
    assert_eq!(
        error,
        "error: unknown tool \"missing_tool\". Run `fronde search \"<need>\"` to find a tool\n"
    );

    let invalid = command(&["run", "memory_add", "--json", "[]"])
        .output()
        .await
        .unwrap();
    assert_eq!(invalid.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("arguments must be a JSON object"));

    let remote_http = command(&["ls", "--url", "http://192.0.2.1"])
        .output()
        .await
        .unwrap();
    assert_eq!(remote_http.status.code(), Some(1));
    assert_eq!(
        remote_http.stderr,
        b"error: use https:// for a remote hub\n"
    );

    for name in ["serve", "check"] {
        let rejected = command(&[name, "--config", "unused", "--url", &url])
            .output()
            .await
            .unwrap();
        assert_eq!(rejected.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&rejected.stderr).contains("unexpected argument '--url'"));
    }

    let missing_token = command(&["ls"])
        .env_remove("FRONDE_HUB_TOKEN")
        .output()
        .await
        .unwrap();
    assert_eq!(missing_token.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing_token.stderr).contains("set FRONDE_HUB_TOKEN"));
}

#[tokio::test]
async fn non_localhost_host_header_is_accepted_with_token() {
    let dir = tempfile::tempdir().unwrap();
    let (addr, _h) = fronde::start(config(dir.path(), TOKEN)).await.unwrap();
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;
    let r = reqwest::Client::new()
        .post(format!("http://{addr}/mcp"))
        .header("Host", "fronde.example")
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json")
        .bearer_auth(TOKEN)
        .body(body)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
}

#[tokio::test]
async fn short_token_refuses_to_start() {
    let dir = tempfile::tempdir().unwrap();
    let e = fronde::start(config(dir.path(), "short"))
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("server.token must be at least 32 characters"),
        "{e:#}"
    );
}

#[test]
fn check_reports_unknown_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fronde.toml");
    std::fs::write(&path, "[server]\nlistn = 1\n").unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fronde"))
        .args(["check", "--config"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("listn"));
}

#[test]
fn check_accepts_valid_config() {
    let dir = tempfile::tempdir().unwrap();
    fronde_hub::private::write(dir.path().join("token"), TOKEN).unwrap();
    let path = dir.path().join("fronde.toml");
    std::fs::write(&path, format!("[server]\ntoken = {{ file = {:?} }}\n[data]\ndir = \"/tmp/x\"\ntimezone = \"Europe/Paris\"\n", dir.path().join("token").display().to_string())).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fronde"))
        .args(["check", "--config"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("config OK"));
}

#[cfg(unix)]
#[test]
fn check_refuses_shared_secret_file_unless_allowed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let token = dir.path().join("token");
    std::fs::write(&token, TOKEN).unwrap();
    std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o644)).unwrap();
    let path = dir.path().join("fronde.toml");
    std::fs::write(&path, format!("[server]\ntoken = {{ file = {:?} }}\n[data]\ndir = \"/tmp/x\"\ntimezone = \"Europe/Paris\"\n", token.display().to_string())).unwrap();
    let run = |allow: bool| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_fronde"));
        cmd.args(["check", "--config"]).arg(&path);
        if allow {
            cmd.env("FRONDE_ALLOW_SHARED_SECRET_FILES", "1");
        }
        cmd.output().unwrap()
    };
    let out = run(false);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("readable by other users; run chmod 600"),
        "{stderr}"
    );
    assert_eq!(run(true).status.code(), Some(0));
}

#[tokio::test]
async fn healthcheck_reaches_a_running_server_only() {
    let dir = tempfile::tempdir().unwrap();
    let (addr, _h) = fronde::start(config(dir.path(), TOKEN)).await.unwrap();
    fronde::healthcheck(addr).await.unwrap();
    // A server listening on every interface is checked over loopback.
    let unspecified = std::net::SocketAddr::from(([0, 0, 0, 0], addr.port()));
    fronde::healthcheck(unspecified).await.unwrap();

    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    assert!(fronde::healthcheck(free).await.is_err());
}

#[test]
fn healthcheck_command_fails_without_a_server() {
    let dir = tempfile::tempdir().unwrap();
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let path = dir.path().join("fronde.toml");
    std::fs::write(&path, format!("[server]\nlisten = \"{free}\"\ntoken = {{ env = \"UNSET\" }}\n[data]\ndir = \"/tmp/x\"\ntimezone = \"Europe/Paris\"\n")).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fronde"))
        .args(["healthcheck", "--config"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains(&format!("cannot reach http://{free}/health"))
    );
}

fn dist(file: &str) -> std::path::PathBuf {
    let p = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../components/dist"
    ))
    .join(file);
    assert!(
        p.exists(),
        "{} is missing: run `mise run components`",
        p.display()
    );
    p
}

/// A `[[sources]]` component entry for `wasm` and its manifest, approved as they are now.
fn component_entry(name: &str, wasm: &std::path::Path, manifest: &std::path::Path) -> String {
    let mut config: fronde_hub::config::ComponentConfig = toml::from_str(&format!(
        "name = {name:?}\npath = {:?}\nmanifest = {:?}\n",
        wasm.display().to_string(),
        manifest.display().to_string()
    ))
    .unwrap();
    let hashes = fronde_wasm::Hashes::of(&config).unwrap();
    config.sha256 = Some(hashes.sha256);
    config.manifest_sha256 = Some(hashes.manifest_sha256);
    format!(
        "[[sources]]\nkind = \"component\"\nname = {name:?}\npath = {:?}\nmanifest = {:?}\nsha256 = {:?}\nmanifest_sha256 = {:?}\n",
        config.path.display().to_string(),
        config.manifest_path().display().to_string(),
        config.sha256.unwrap(),
        config.manifest_sha256.unwrap()
    )
}

#[tokio::test]
async fn broken_component_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    // Approved, but not WebAssembly: it fails to compile. Its manifest is echo's, with tool
    // names of its own.
    let broken = dir.path().join("broken.wasm");
    std::fs::write(&broken, b"not a component").unwrap();
    let broken_manifest = dir.path().join("broken.toml");
    let echo_manifest = std::fs::read_to_string(dist("echo.toml")).unwrap();
    assert!(echo_manifest.contains("tool_prefixes = [\"echo_\"]"));
    std::fs::write(
        &broken_manifest,
        echo_manifest.replace(
            "tool_prefixes = [\"echo_\"]",
            "tool_prefixes = [\"broken_\"]",
        ),
    )
    .unwrap();
    let base = config(dir.path(), TOKEN);
    let token_file = dir.path().join("token");
    let toml = format!(
        "[server]\nlisten = \"127.0.0.1:0\"\ntoken = {{ file = {:?} }}\n[data]\ndir = {:?}\ntimezone = \"Europe/Paris\"\n[memory]\ngit = false\n[secrets]\nbackend = \"file\"\nmaster_key = {{ file = {:?} }}\n{}{}",
        token_file.display().to_string(),
        base.data.dir.display().to_string(),
        base.master_key_file().unwrap().display().to_string(),
        component_entry("broken", &broken, &broken_manifest),
        component_entry("echo", &dist("echo.wasm"), &dist("echo.toml")),
    );
    let (addr, _h) = fronde::start(toml::from_str(&toml).unwrap()).await.unwrap();
    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(format!("http://{addr}/mcp"))
            .auth_header(TOKEN),
    );
    let client = ().serve(transport).await.unwrap();
    let names: Vec<String> = client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    // The working component loaded beside it, and the hub's own tools are there.
    assert!(
        names.contains(&"memory_add".to_string()) && names.contains(&"echo_text".to_string()),
        "{names:?}"
    );
}

#[test]
fn check_prints_component_hashes_and_resolves_its_secrets() {
    let dir = tempfile::tempdir().unwrap();
    fronde_hub::private::write(dir.path().join("token"), TOKEN).unwrap();
    let wasm = dir.path().join("calendar.wasm");
    std::fs::write(&wasm, b"not compiled by check").unwrap();
    std::fs::copy(dist("calendar.toml"), dir.path().join("calendar.toml")).unwrap();
    let entry = component_entry("calendar", &wasm, &dir.path().join("calendar.toml"));
    let path = dir.path().join("fronde.toml");
    std::fs::write(
        &path,
        format!(
            "[server]\ntoken = {{ file = \"token\" }}\n[data]\ndir = \"/tmp/x\"\ntimezone = \"Europe/Paris\"\n\
             {entry}allow = [\"https://cloud.example\"]\n[sources.settings]\n\
             events_url = \"https://cloud.example/e/\"\nreminders_url = \"https://cloud.example/r/\"\n\
             [[sources.credentials]]\norigin = \"https://cloud.example\"\n\
             basic = {{ username = \"alix\", password = {{ env = \"FRONDE_TEST_CALDAV_PASSWORD\" }} }}\n"
        ),
    )
    .unwrap();
    let run = |password: Option<&str>| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_fronde"));
        cmd.args(["check", "--config"]).arg(&path);
        cmd.env_remove("FRONDE_TEST_CALDAV_PASSWORD");
        if let Some(p) = password {
            cmd.env("FRONDE_TEST_CALDAV_PASSWORD", p);
        }
        cmd.output().unwrap()
    };
    let out = run(None);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("source calendar: sha256 = \""), "{stdout}");
    assert!(
        stdout.contains("source calendar: manifest_sha256 = \""),
        "{stdout}"
    );
    assert!(
        stderr.contains("source calendar") && stderr.contains("FRONDE_TEST_CALDAV_PASSWORD"),
        "{stderr}"
    );
    let out = run(Some("s3cret"));
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("source calendar: approved: pinned by the hashes in its entry"),
        "{stdout}"
    );
}

/// `fronde check` on a configuration whose `[[sources]]` are `sources`.
fn check_sources(dir: &std::path::Path, sources: &str) -> std::process::Output {
    fronde_hub::private::write(dir.join("token"), TOKEN).unwrap();
    let path = dir.join("fronde.toml");
    std::fs::write(
        &path,
        format!(
            "[server]\ntoken = {{ file = \"token\" }}\n[data]\ndir = \"/tmp/x\"\ntimezone = \"Europe/Paris\"\n{sources}"
        ),
    )
    .unwrap();
    std::process::Command::new(env!("CARGO_BIN_EXE_fronde"))
        .args(["check", "--config"])
        .arg(&path)
        .env("FRONDE_TEST_CALDAV_PASSWORD", "s3cret")
        .output()
        .unwrap()
}

#[test]
fn check_refuses_a_password_over_plain_http_to_the_network() {
    let dir = tempfile::tempdir().unwrap();
    let wasm = dir.path().join("calendar.wasm");
    std::fs::write(&wasm, b"not compiled by check").unwrap();
    std::fs::copy(dist("calendar.toml"), dir.path().join("calendar.toml")).unwrap();
    let entry = component_entry("calendar", &wasm, &dir.path().join("calendar.toml"));
    let out = check_sources(
        dir.path(),
        &format!(
            "{entry}allow = [{{ origin = \"http://192.168.1.10:5232\", local = true }}]\n\
             [sources.settings]\nevents_url = \"http://192.168.1.10:5232/e/\"\n\
             reminders_url = \"http://192.168.1.10:5232/r/\"\n[[sources.credentials]]\n\
             origin = \"http://192.168.1.10:5232\"\n\
             basic = {{ username = \"alix\", password = {{ env = \"FRONDE_TEST_CALDAV_PASSWORD\" }} }}\n"
        ),
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("source calendar") && stderr.contains("would travel unencrypted"),
        "{stderr}"
    );
}

/// A component approved in the database, as the owner's approval will store it: `fronde check`
/// approves it as `serve` does, and creates no database where there was none.
/// A configuration with one calendar entry without hashes whose `.wasm` is not the shipped one:
/// only a stored approval can approve it. Returns the configuration's path and the data directory.
fn unshipped_calendar(dir: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    fronde_hub::private::write(dir.join("token"), TOKEN).unwrap();
    let wasm = dir.join("calendar.wasm");
    std::fs::write(&wasm, b"not compiled by check").unwrap();
    std::fs::copy(dist("calendar.toml"), dir.join("calendar.toml")).unwrap();
    let data = dir.join("data");
    let path = dir.join("fronde.toml");
    std::fs::write(
        &path,
        format!(
            "[server]\ntoken = {{ file = \"token\" }}\n[data]\ndir = {:?}\ntimezone = \"Europe/Paris\"\n\
             [[sources]]\nkind = \"component\"\nname = \"calendar\"\npath = {:?}\n\
             allow = [\"https://cloud.example\"]\n[sources.settings]\n\
             events_url = \"https://cloud.example/e/\"\nreminders_url = \"https://cloud.example/r/\"\n",
            data.display().to_string(),
            wasm.display().to_string()
        ),
    )
    .unwrap();
    (path, data)
}

fn run_check(config: &std::path::Path) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_fronde"))
        .args(["check", "--config"])
        .arg(config)
        .output()
        .unwrap()
}

#[tokio::test]
async fn check_reads_the_approvals_stored_in_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let (path, data) = unshipped_calendar(dir.path());
    let check = || run_check(&path);

    let out = check();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("source calendar: not approved yet"),
        "{stderr}"
    );
    assert!(!fronde_db::path(&data).exists());

    let config = fronde_hub::config::load(&path).unwrap();
    let fronde_hub::config::SourceConfig::Component(component) = &config.sources[0] else {
        panic!("not a component")
    };
    let hashes = fronde_wasm::Hashes::of(component).unwrap();
    let db = fronde_db::open(&data).await.unwrap();
    fronde_db::approvals::add(&db, "calendar", &hashes.sha256, &hashes.manifest_sha256)
        .await
        .unwrap();
    db.close().await.unwrap();

    let out = check();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains("source calendar: approved: by the owner, stored in the database"),
        "{stdout}"
    );
}

/// `fronde check` reads the database without migrating it: one an older Fronde left, without the
/// approvals table, is left exactly as it was, and approves nothing, as serving would decide.
#[tokio::test]
async fn check_leaves_an_older_database_unchanged() {
    use fronde_migration::{Migrator, MigratorTrait};
    use sea_orm::ConnectionTrait;

    let dir = tempfile::tempdir().unwrap();
    let (path, data) = unshipped_calendar(dir.path());
    fronde_hub::private::create_dir_all(&data).unwrap();
    let file = fronde_db::path(&data);
    fronde_hub::private::write(&file, b"").unwrap();
    let older = sea_orm::Database::connect(format!("sqlite://{}?mode=rw", file.display()))
        .await
        .unwrap();
    older
        .execute_unprepared("PRAGMA journal_mode = WAL")
        .await
        .unwrap();
    // Every migration before the approvals table.
    let before_approvals = Migrator::migrations()
        .iter()
        .position(|m| m.name().ends_with("_approvals"))
        .unwrap();
    Migrator::up(&older, Some(before_approvals as u32))
        .await
        .unwrap();
    let applied = Migrator::get_applied_migrations(&older)
        .await
        .unwrap()
        .len();
    older.close().await.unwrap();
    let before = std::fs::read(&file).unwrap();

    let out = run_check(&path);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("source calendar: not approved yet"),
        "{stderr}"
    );

    assert!(
        std::fs::read(&file).unwrap() == before,
        "check changed {}",
        file.display()
    );
    let db = fronde_db::open_read_only(&data).await.unwrap();
    assert!(!fronde_db::approvals::table_exists(&db).await.unwrap());
    assert_eq!(
        Migrator::get_applied_migrations(&db).await.unwrap().len(),
        applied
    );
}

/// A configuration with one calendar entry, pinned to its files, whose CalDAV password is the
/// stored secret `caldav`. Returns the configuration's path and the data directory.
fn calendar_with_stored_password(
    dir: &std::path::Path,
) -> (std::path::PathBuf, std::path::PathBuf) {
    fronde_hub::private::write(dir.join("token"), TOKEN).unwrap();
    let wasm = dir.join("calendar.wasm");
    std::fs::write(&wasm, b"not compiled by check").unwrap();
    std::fs::copy(dist("calendar.toml"), dir.join("calendar.toml")).unwrap();
    let entry = component_entry("calendar", &wasm, &dir.join("calendar.toml"));
    let data = dir.join("data");
    let path = dir.join("fronde.toml");
    std::fs::write(
        &path,
        format!(
            "[server]\ntoken = {{ file = \"token\" }}\n[data]\ndir = {:?}\ntimezone = \"Europe/Paris\"\n\
             {entry}allow = [\"https://cloud.example\"]\n[sources.settings]\n\
             events_url = \"https://cloud.example/e/\"\nreminders_url = \"https://cloud.example/r/\"\n\
             [[sources.credentials]]\norigin = \"https://cloud.example\"\n\
             basic = {{ username = \"alix\", password = {{ stored = \"caldav\" }} }}\n",
            data.display().to_string()
        ),
    )
    .unwrap();
    (path, data)
}

/// Store `value` as `name` for `origin` in `data`'s database, sealed with the key in `key_file`,
/// as `fronde secret set` does.
async fn store_secret(
    data: &std::path::Path,
    key_file: &std::path::Path,
    name: &str,
    origin: &str,
    value: &str,
) {
    fronde_hub::private::prepare_data_dir(data).unwrap();
    let db = fronde_db::open(data).await.unwrap();
    let (key, _) = fronde_db::master_key::load_or_create(&db, key_file)
        .await
        .unwrap();
    fronde_db::secrets::set(
        &db,
        &key,
        fronde_db::secrets::SOURCES,
        name,
        origin,
        &secrecy::SecretString::from(value.to_string()),
    )
    .await
    .unwrap();
    db.close().await.unwrap();
}

/// Every file of `dir` with its content, by name.
fn snapshot(dir: &std::path::Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (e.file_name(), std::fs::read(e.path()).unwrap())
        })
        .collect();
    files.sort();
    files
}

#[tokio::test]
async fn check_reports_stored_credentials() {
    const VALUE: &str = "canary-stored-caldav-5e6f7a8b";
    let dir = tempfile::tempdir().unwrap();
    let (path, data) = calendar_with_stored_password(dir.path());
    let output = |out: &std::process::Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    };

    // Not stored: said so, with the command that stores it.
    let out = run_check(&path);
    let shown = output(&out);
    assert_eq!(out.status.code(), Some(1), "{shown}");
    assert!(
        shown.contains("source calendar")
            && shown.contains("no secret named caldav is stored")
            && shown.contains("`fronde secret set caldav --origin https://cloud.example --config"),
        "{shown}"
    );
    assert!(!fronde_db::path(&data).exists(), "check made no database");

    // Stored for another origin.
    store_secret(
        &data,
        &dir.path().join("master.key"),
        "caldav",
        "https://other.example",
        VALUE,
    )
    .await;
    let out = run_check(&path);
    let shown = output(&out);
    assert_eq!(out.status.code(), Some(1), "{shown}");
    assert!(
        shown.contains(
            "the stored secret caldav is for https://other.example, not https://cloud.example"
        ),
        "{shown}"
    );
    assert!(!shown.contains(VALUE), "{shown}");

    // Stored for its origin: it opens, and its value is never shown nor anything written.
    store_secret(
        &data,
        &dir.path().join("master.key"),
        "caldav",
        "https://cloud.example",
        VALUE,
    )
    .await;
    let before = snapshot(&data);
    let out = run_check(&path);
    let shown = output(&out);
    assert_eq!(out.status.code(), Some(0), "{shown}");
    assert!(
        shown.contains(
            "source calendar: credential for https://cloud.example: stored secret caldav opens, \
             stored for this origin"
        ),
        "{shown}"
    );
    // The key's place: the file the secrets were stored with, recorded as the backend.
    assert!(
        shown.contains(&format!(
            "secrets: master key from {} (file), opens the stored secrets",
            dir.path().join("master.key").display()
        )),
        "{shown}"
    );
    assert!(!shown.contains(VALUE), "{shown}");
    // SQLite's read-only open of a WAL database leaves an empty `-wal` and its index `-shm`.
    let after: Vec<_> = snapshot(&data)
        .into_iter()
        .filter(|(name, bytes)| {
            !(name == "fronde.db-shm" || name == "fronde.db-wal" && bytes.is_empty())
        })
        .collect();
    assert!(after == before, "check changed the data directory");

    // A key that did not seal it.
    let key_file = dir.path().join("master.key");
    std::fs::remove_file(&key_file).unwrap();
    fronde_hub::private::write(&key_file, format!("fronde-key-v1:{}\n", "A".repeat(43))).unwrap();
    let out = run_check(&path);
    let shown = output(&out);
    assert_eq!(out.status.code(), Some(1), "{shown}");
    assert!(
        shown.contains("is not the one that sealed the stored secrets"),
        "{shown}"
    );
}

/// `serve` checks the master key before anything else, whether or not a component needs it.
#[tokio::test]
async fn start_refuses_a_wrong_or_missing_master_key() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), TOKEN);
    let key_file = config.master_key_file().unwrap().to_path_buf();
    store_secret(
        &config.data.dir,
        &key_file,
        "caldav",
        "https://cloud.example",
        "v",
    )
    .await;

    std::fs::remove_file(&key_file).unwrap();
    fronde_hub::private::write(&key_file, format!("fronde-key-v1:{}\n", "A".repeat(43))).unwrap();
    let e = fronde::start(config.clone()).await.unwrap_err();
    assert!(
        format!("{e:#}").contains("is not the one that sealed the stored secrets"),
        "{e:#}"
    );

    std::fs::remove_file(&key_file).unwrap();
    let e = fronde::start(config).await.unwrap_err();
    assert!(
        format!("{e:#}").contains(&format!("the master key {} is missing", key_file.display())),
        "{e:#}"
    );
    assert!(!key_file.exists(), "no new key is made");
}

/// A keychain locked at start, as after a reboot before the desktop session unlocks it, stops
/// `serve` with what to do, and no key file is made in its place. Once unlocked, Fronde starts.
#[tokio::test]
async fn start_refuses_a_locked_keychain_and_makes_no_other_key() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(dir.path(), TOKEN);
    config.secrets.backend = fronde_hub::config::KeyBackend::Auto;
    let keychain = fronde_db::master_key::FakeKeychain::new();
    config
        .secrets
        .set_keychain(keychain.keychain(&config.data.dir));
    config.secrets.set_credentials_dir(None);
    let value = secrecy::SecretString::from("v".to_owned());
    fronde::secret::set(
        &config,
        "caldav",
        "https://cloud.example",
        &value,
        None,
        &mut Vec::new(),
    )
    .await
    .unwrap();
    assert!(keychain.entry(&config.data.dir).is_some());

    keychain.lock();
    let e = format!("{:#}", fronde::start(config.clone()).await.unwrap_err());
    assert!(e.contains("is locked") && e.contains("unlock it"), "{e}");
    assert!(!config.master_key_file().unwrap().exists(), "no key file");

    keychain.unlock();
    fronde::start(config).await.unwrap();
}

/// A key an earlier version left in the data directory: `fronde check` reads it there and moves
/// nothing, `serve` moves it to the configured file; a different key in each place stops `serve`.
#[tokio::test]
async fn a_key_in_the_data_directory_is_read_by_check_and_moved_by_serve() {
    const VALUE: &str = "canary-stored-caldav-5e6f7a8b";
    let dir = tempfile::tempdir().unwrap();
    let (path, data) = calendar_with_stored_password(dir.path());
    let legacy = data.join("master.key");
    let key_file = dir.path().join("master.key");
    store_secret(&data, &legacy, "caldav", "https://cloud.example", VALUE).await;
    let line = std::fs::read(&legacy).unwrap();

    let out = run_check(&path);
    let shown = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(0), "{shown}");
    assert!(shown.contains("stored secret caldav opens"), "{shown}");
    assert!(legacy.exists() && !key_file.exists(), "check moved the key");

    // `serve`, here with no component: the move does not depend on one.
    let mut config = config(dir.path(), TOKEN);
    config.data.dir = data.clone();
    assert_eq!(config.master_key_file().unwrap(), key_file);
    let (_addr, server) = fronde::start(config.clone()).await.unwrap();
    // Stopped for good, so that it no longer holds the data directory.
    server.abort();
    let _ = server.await;
    assert!(!legacy.exists(), "the data directory still holds the key");
    assert_eq!(std::fs::read(&key_file).unwrap(), line);

    fronde_hub::private::write(&legacy, format!("fronde-key-v1:{}\n", "A".repeat(43))).unwrap();
    let e = format!("{:#}", fronde::start(config).await.unwrap_err());
    assert!(e.contains("two different master keys"), "{e}");
    assert!(legacy.exists() && key_file.exists());
}

#[test]
fn check_approves_the_shipped_calendar_without_hashes() {
    // This binary was built after `mise run components`, from the same components/dist.
    let dir = tempfile::tempdir().unwrap();
    let out = check_sources(
        dir.path(),
        &format!(
            "[[sources]]\nkind = \"component\"\nname = \"calendar\"\npath = {:?}\n\
             allow = [\"https://cloud.example\"]\n[sources.settings]\n\
             events_url = \"https://cloud.example/e/\"\nreminders_url = \"https://cloud.example/r/\"\n",
            dist("calendar.wasm").display().to_string()
        ),
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains("source calendar: approved: shipped with this build (calendar)"),
        "{stdout}"
    );
}

fn cache_tempdir() -> tempfile::TempDir {
    let base = std::path::PathBuf::from(std::env::var_os("HOME").expect("HOME must be set"))
        .join(".cache/ft");
    std::fs::create_dir_all(&base).unwrap();
    tempfile::Builder::new()
        .prefix("fronde-cli-test-")
        .tempdir_in(&base)
        .unwrap()
}

#[test]
fn service_install_refuses_missing_config() {
    let dir = cache_tempdir();
    let xdg = dir.path().join("xdg");
    let missing = dir.path().join("missing.toml");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fronde"))
        .args(["service", "install", "--config"])
        .arg(&missing)
        .env("XDG_CONFIG_HOME", &xdg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("does not exist") && stderr.contains("fronde init"),
        "{stderr}"
    );
    assert!(!xdg.exists());
}

#[test]
fn service_commands_report_clear_error_without_systemd_user_instance() {
    let dir = cache_tempdir();
    let xdg = dir.path().join("xdg");
    let cfg = dir.path().join("fronde.toml");
    std::fs::write(&cfg, "").unwrap();

    for args in [
        vec![
            "service".to_string(),
            "install".to_string(),
            "--config".to_string(),
            cfg.display().to_string(),
        ],
        vec!["service".to_string(), "uninstall".to_string()],
        vec!["service".to_string(), "status".to_string()],
    ] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_fronde"))
            .args(&args)
            .env("XDG_CONFIG_HOME", &xdg)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("XDG_RUNTIME_DIR")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("systemd user services are not available here"),
            "{args:?}: {stderr}"
        );
    }
    assert!(!xdg.exists());
}

/// The runtime `mise run python` fetched into the checkout.
fn python_dir() -> std::path::PathBuf {
    let dir =
        std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../python")).to_path_buf();
    assert!(
        dir.join("python.wasm").exists(),
        "{} has no python.wasm: run `mise run python`",
        dir.display()
    );
    dir
}

/// Fronde, with `[python]` when `python` is set, and a client connected to its `/mcp`.
async fn with_python(
    dir: &std::path::Path,
    python: bool,
) -> rmcp::service::RunningService<rmcp::RoleClient, ()> {
    let mut config = config(dir, TOKEN);
    if python {
        config.python = Some(fronde_hub::config::PythonConfig { dir: python_dir() });
    }
    let (addr, _h) = fronde::start(config).await.unwrap();
    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(format!("http://{addr}/mcp"))
            .auth_header(TOKEN),
    );
    ().serve(transport).await.unwrap()
}

async fn use_tool(
    client: &rmcp::service::RunningService<rmcp::RoleClient, ()>,
    name: &str,
    arguments: serde_json::Value,
) -> (bool, String) {
    let args = serde_json::json!({"name": name, "arguments": arguments})
        .as_object()
        .unwrap()
        .clone();
    let r = client
        .call_tool(rmcp::model::CallToolRequestParams::new("use_tool").with_arguments(args))
        .await
        .unwrap();
    let text = match &r.content[0] {
        rmcp::model::ContentBlock::Text(t) => t.text.clone(),
        other => panic!("{other:?}"),
    };
    (r.is_error == Some(true), text)
}

#[tokio::test]
async fn python_tool_is_served_when_configured() {
    let dir = tempfile::tempdir().unwrap();
    let client = with_python(dir.path(), true).await;
    let instructions = client.peer_info().unwrap().instructions.clone().unwrap();
    assert!(
        instructions.contains("code_run_python, never mental arithmetic"),
        "{instructions}"
    );
    assert!(
        instructions.contains("python: code_run_python"),
        "{instructions}"
    );
    let (failed, text) = use_tool(
        &client,
        "code_run_python",
        serde_json::json!({"code": "sum(data) / len(data)", "data": [1, 2, 6]}),
    )
    .await;
    assert!(!failed, "{text}");
    assert!(text.contains("\"value\":3.0"), "{text}");
    let (failed, text) = use_tool(
        &client,
        "code_run_python",
        serde_json::json!({"script": "1"}),
    )
    .await;
    assert!(failed, "{text}");
    assert!(text.contains("invalid arguments"), "{text}");

    // A server without chat has no owner turns, even if a client supplies a thread identity.
    assert!(
        !instructions.contains("code_run_python_plan"),
        "{instructions}"
    );
    let (failed, text) = use_tool(
        &client,
        "code_run_python_plan",
        serde_json::json!({"thread": 1}),
    )
    .await;
    assert!(failed && text.contains("unknown tool"), "{text}");
}

#[tokio::test]
async fn python_tool_is_absent_without_python() {
    let dir = tempfile::tempdir().unwrap();
    let client = with_python(dir.path(), false).await;
    let instructions = client.peer_info().unwrap().instructions.clone().unwrap();
    assert!(!instructions.contains("code_run_python"), "{instructions}");
    let (failed, _) = use_tool(&client, "code_run_python", serde_json::json!({"code": "1"})).await;
    assert!(failed);
}

#[test]
fn check_reports_the_python_approval() {
    let dir = cache_tempdir();
    fronde_hub::private::write(dir.path().join("token"), TOKEN).unwrap();
    let path = dir.path().join("fronde.toml");
    let write = |python: &std::path::Path| {
        std::fs::write(
            &path,
            format!(
                "[server]\ntoken = {{ file = \"token\" }}\n[data]\ndir = \"data\"\ntimezone = \"Europe/Paris\"\n[python]\ndir = {:?}\n",
                python.display().to_string()
            ),
        )
        .unwrap();
    };
    let check = || {
        std::process::Command::new(env!("CARGO_BIN_EXE_fronde"))
            .args(["check", "--config"])
            .arg(&path)
            .output()
            .unwrap()
    };
    write(&python_dir());
    let out = check();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains("python: approved (CPython 3.15.2)"),
        "{stdout}"
    );
    write(&dir.path().join("nowhere"));
    let out = check();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr.contains("python") && stderr.contains("mise run python"),
        "{stderr}"
    );
}

#[tokio::test]
async fn check_warns_about_a_local_upstream_without_opt_in() {
    let directory = tempfile::tempdir().unwrap();
    let mut config = config(directory.path(), TOKEN);
    config.sources.push(
        toml::from_str("kind = 'mcp'\nname = 'up'\nurl = 'http://127.0.0.1:8080/mcp'").unwrap(),
    );
    let mut output = Vec::new();
    fronde::check::check(&config, &mut output).await.unwrap();
    assert!(
        String::from_utf8(output)
            .unwrap()
            .contains("source up: http://127.0.0.1:8080 is local. Set local = true")
    );
}

#[tokio::test]
async fn check_reports_stored_upstream_tokens() {
    const VALUE: &str = "canary-stored-upstream-7a8b9c0d";
    let dir = tempfile::tempdir().unwrap();
    fronde_hub::private::write(dir.path().join("token"), TOKEN).unwrap();
    let data = dir.path().join("data");
    let path = dir.path().join("fronde.toml");
    std::fs::write(
        &path,
        format!(
            "[server]\ntoken = {{ file = \"token\" }}\n[data]\ndir = {:?}\ntimezone = \"Europe/Paris\"\n\
             [secrets]\nbackend = \"file\"\n\
             [[sources]]\nkind = \"mcp\"\nname = \"up\"\nurl = \"https://up.example/mcp\"\n\
             token = {{ stored = \"up\" }}\n",
            data.display().to_string()
        ),
    )
    .unwrap();
    let output = |out: &std::process::Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    };

    let out = run_check(&path);
    let shown = output(&out);
    assert_eq!(out.status.code(), Some(1), "{shown}");
    assert!(
        shown.contains("source up: token")
            && shown.contains("no secret named up is stored")
            && shown.contains("`fronde secret set up --origin https://up.example --config"),
        "{shown}"
    );
    assert!(!fronde_db::path(&data).exists(), "check made no database");

    store_secret(
        &data,
        &dir.path().join("master.key"),
        "up",
        "https://other.example",
        VALUE,
    )
    .await;
    let shown = output(&run_check(&path));
    assert!(
        shown.contains("the stored secret up is for https://other.example, not https://up.example")
            && !shown.contains(VALUE),
        "{shown}"
    );

    store_secret(
        &data,
        &dir.path().join("master.key"),
        "up",
        "https://up.example",
        VALUE,
    )
    .await;
    let out = run_check(&path);
    let shown = output(&out);
    assert_eq!(out.status.code(), Some(0), "{shown}");
    assert!(
        shown.contains("source up: token: stored secret up opens, stored for this origin")
            && !shown.contains(VALUE),
        "{shown}"
    );

    // Expired: `check` says so, before the node purged it, and does not delete it.
    let db = fronde_db::open(&data).await.unwrap();
    fronde_db::secrets::store_expiring(
        &db,
        &fronde_db::master_key::Backends::file(dir.path().join("master.key")),
        fronde_db::secrets::SOURCES,
        "up",
        "https://up.example",
        &VALUE.into(),
        Some(chrono::Utc::now() - chrono::Duration::seconds(1)),
    )
    .await
    .unwrap();
    db.close().await.unwrap();
    let out = run_check(&path);
    let shown = output(&out);
    assert_eq!(out.status.code(), Some(1), "{shown}");
    assert!(
        shown.contains("the stored secret up expired on ")
            && shown.contains("fronde secret set up --origin https://up.example")
            && shown.contains("user_secret and remember")
            && !shown.contains(VALUE),
        "{shown}"
    );
}

/// A configuration with `[web]`, so that `fronde check` prints the agent's lines, its data in
/// `dir/data` and its master key a file. Returns the configuration's path and the data directory.
fn with_web(dir: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    fronde_hub::private::write(dir.join("token"), TOKEN).unwrap();
    fronde_hub::private::write(dir.join("password"), "correct horse battery staple\n").unwrap();
    let data = dir.join("data");
    let path = dir.join("fronde.toml");
    std::fs::write(
        &path,
        format!(
            "[server]\ntoken = {{ file = \"token\" }}\n[data]\ndir = {:?}\ntimezone = \"Europe/Paris\"\n\
             [secrets]\nbackend = \"file\"\nmaster_key = {{ file = \"master.key\" }}\n\
             [web]\npassword = {{ file = \"password\" }}\n",
            data.display().to_string(),
        ),
    )
    .unwrap();
    (path, data)
}

/// The `usage:` line `fronde check` printed.
fn usage_printed(out: &std::process::Output) -> String {
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
        .lines()
        .find_map(|line| line.strip_prefix("usage: "))
        .unwrap_or_else(|| panic!("no usage line: {stdout}"))
        .to_owned()
}

/// Stores `windows` as the reading of the legacy form's account, `claude`, in the database of
/// `data`, as the server keeps it.
async fn store_reading(data: &std::path::Path, windows: Vec<fronde_protocol::usage::Window>) {
    store_reading_in(data, "account/claude", "claude", windows).await;
}

/// Stores `windows` as `account`'s reading under `scope` in the database of `data`.
async fn store_reading_in(
    data: &std::path::Path,
    scope: &str,
    account: &str,
    windows: Vec<fronde_protocol::usage::Window>,
) {
    fronde_hub::private::create_dir_all(data).unwrap();
    let db = fronde_db::open(data).await.unwrap();
    let usage = fronde_protocol::usage::AccountUsage {
        account: account.into(),
        known_since: chrono::Utc::now() - chrono::TimeDelta::minutes(12),
        windows,
    };
    fronde_db::kv::set(
        &db,
        scope,
        "usage",
        serde_json::to_vec(&usage).unwrap(),
        None,
    )
    .await
    .unwrap();
    db.close().await.unwrap();
}

fn window(
    kind: fronde_protocol::usage::WindowKind,
    used: f64,
    resets_at: chrono::DateTime<chrono::Utc>,
) -> fronde_protocol::usage::Window {
    fronde_protocol::usage::Window {
        kind,
        used: Some(used),
        status: Some(fronde_protocol::usage::LimitStatus::Allowed),
        resets_at: Some(resets_at),
        as_of: chrono::Utc::now() - chrono::TimeDelta::minutes(12),
        reset_since_reading: false,
    }
}

/// The database files of `data` that differ from `before`: changed, gone, or new. With nothing
/// using the database, a read must leave no `-wal` or `-shm` behind, not even empty ones.
fn changed_files(data: &std::path::Path, before: &[(String, Vec<u8>)]) -> Vec<String> {
    let after = database_files(data);
    let mut changed: Vec<String> = before
        .iter()
        .filter(|(name, bytes)| !after.iter().any(|(n, b)| n == name && b == bytes))
        .map(|(name, _)| name.clone())
        .collect();
    changed.extend(
        after
            .iter()
            .filter(|(name, _)| !before.iter().any(|(n, _)| n == name))
            .map(|(name, _)| format!("{name} (new)")),
    );
    changed
}

/// The database files of `data`, byte for byte.
fn database_files(data: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(data)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("fronde.db")
        })
        .map(|path| {
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read(&path).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

/// `fronde check` prints the stored reading of the owner's account: each window, when it
/// resets in the configured time zone, how old the reading is and whether background work may
/// run; the database is read, never changed.
#[tokio::test]
async fn check_prints_usage() {
    use fronde_protocol::usage::WindowKind;
    let dir = tempfile::tempdir().unwrap();
    let (path, data) = with_web(dir.path());
    // Resets at 16:40 Paris time, a few days on: the day is named.
    let resets_at = chrono::DateTime::parse_from_rfc3339("2100-01-04T16:40:00+01:00")
        .unwrap()
        .to_utc();
    store_reading(
        &data,
        vec![
            window(WindowKind::Weekly, 0.18, resets_at),
            window(WindowKind::Session, 0.42, resets_at),
        ],
    )
    .await;
    let before = database_files(&data);
    let line = usage_printed(&run_check(&path));
    assert_eq!(
        line,
        "claude: 5 h 42 % (resets Mon 04 Jan 16:40), week 18 % (resets Mon 04 Jan 16:40), \
         read 12 min ago; background work allowed below 70%"
    );
    assert_eq!(
        changed_files(&data, &before),
        Vec::<String>::new(),
        "check changed the database"
    );

    // Past the line, the pause and its end.
    store_reading(
        &data,
        vec![
            window(WindowKind::Session, 0.75, resets_at),
            window(WindowKind::Weekly, 0.18, resets_at),
        ],
    )
    .await;
    let line = usage_printed(&run_check(&path));
    assert!(
        line.ends_with(
            "background work paused until Mon 04 Jan 16:40 (5-hour window past the reserve's \
             line, 70%)"
        ),
        "{line}"
    );
}

/// Without a database, or without a reading in it, the daily counts are said to decide.
#[tokio::test]
async fn check_prints_no_reading() {
    let dir = tempfile::tempdir().unwrap();
    let (path, data) = with_web(dir.path());
    let expected = "claude: no reading yet; background work bounded by the daily counts";
    assert_eq!(usage_printed(&run_check(&path)), expected);
    assert!(!fronde_db::path(&data).exists(), "check made a database");
    fronde_hub::private::create_dir_all(&data).unwrap();
    fronde_db::open(&data).await.unwrap().close().await.unwrap();
    let before = database_files(&data);
    assert_eq!(usage_printed(&run_check(&path)), expected);
    assert_eq!(changed_files(&data, &before), Vec::<String>::new());
    assert!(!before.is_empty());
}

/// While `fronde serve` runs, `fronde check` reads beside it what it committed, commits still
/// in its write-ahead log included, and adds no file: the `-wal` and `-shm` it reads through
/// are serve's, and the database file keeps every byte. Readers share serve's `-shm` index, so
/// its bytes are not compared.
#[tokio::test]
async fn check_reads_beside_a_running_serve() {
    use fronde_protocol::usage::WindowKind;
    let dir = tempfile::tempdir().unwrap();
    let (path, data) = with_web(dir.path());
    fronde_hub::private::create_dir_all(&data).unwrap();
    let _running = fronde_db::running::claim(&data, "fronde serve").unwrap();
    let serve = fronde_db::open(&data).await.unwrap();
    let resets_at = chrono::DateTime::parse_from_rfc3339("2100-01-04T16:40:00+01:00")
        .unwrap()
        .to_utc();
    // Committed while serve holds the database: in the log, not yet in the database file.
    store_reading(&data, vec![window(WindowKind::Session, 0.42, resets_at)]).await;
    let before = database_files(&data);
    let names = |files: &[(String, Vec<u8>)]| {
        files
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&before),
        ["fronde.db", "fronde.db-shm", "fronde.db-wal"]
    );
    let line = usage_printed(&run_check(&path));
    assert!(line.starts_with("claude: 5 h 42 %"), "{line}");
    let after = database_files(&data);
    assert_eq!(names(&after), names(&before), "check added a file");
    assert!(after[0] == before[0], "check changed the database file");
    serve.close().await.unwrap();
}

/// A window whose reset time passed since its reading reads as reset, and decides nothing.
#[tokio::test]
async fn check_prints_reset_since_reading() {
    use fronde_protocol::usage::WindowKind;
    let dir = tempfile::tempdir().unwrap();
    let (path, data) = with_web(dir.path());
    let past = chrono::Utc::now() - chrono::TimeDelta::minutes(5);
    let later = chrono::DateTime::parse_from_rfc3339("2100-01-04T16:40:00+01:00")
        .unwrap()
        .to_utc();
    store_reading(
        &data,
        vec![
            window(WindowKind::Session, 0.95, past),
            window(WindowKind::Weekly, 0.18, later),
        ],
    )
    .await;
    let line = usage_printed(&run_check(&path));
    assert!(
        line.starts_with("claude: 5 h use unknown (reset since the reading), week 18 %"),
        "{line}"
    );
    assert!(
        line.ends_with("no complete reading; background work bounded by the daily counts"),
        "{line}"
    );
}

/// A stored reading that does not read is said, and the check goes on: under the account's
/// scope, or under the legacy one before the server moved it.
#[tokio::test]
async fn check_says_when_usage_cannot_be_read() {
    for scope in ["account/claude", "provider/claude"] {
        let dir = tempfile::tempdir().unwrap();
        let (path, data) = with_web(dir.path());
        fronde_hub::private::create_dir_all(&data).unwrap();
        let db = fronde_db::open(&data).await.unwrap();
        fronde_db::kv::set(&db, scope, "usage", b"not json".to_vec(), None)
            .await
            .unwrap();
        db.close().await.unwrap();
        let before = database_files(&data);
        let line = usage_printed(&run_check(&path));
        assert!(line.starts_with("cannot read ("), "{scope}: {line}");
        assert!(line.contains("does not read"), "{scope}: {line}");
        assert!(line.contains("the usage of claude"), "{scope}: {line}");
        assert_eq!(changed_files(&data, &before), Vec::<String>::new());
    }
}

/// A reading stored before the `account/` scope, which the server has not moved yet, is read
/// where it is: `fronde check` after the upgrade, before the first start, still shows a pause.
#[tokio::test]
async fn check_reads_a_reading_stored_before_accounts() {
    use fronde_protocol::usage::WindowKind;
    let dir = tempfile::tempdir().unwrap();
    let (path, data) = with_web(dir.path());
    let resets_at = chrono::DateTime::parse_from_rfc3339("2100-01-04T16:40:00+01:00")
        .unwrap()
        .to_utc();
    store_reading_in(
        &data,
        "provider/claude",
        "claude",
        vec![
            window(WindowKind::Session, 0.75, resets_at),
            window(WindowKind::Weekly, 0.18, resets_at),
        ],
    )
    .await;
    let before = database_files(&data);
    let line = usage_printed(&run_check(&path));
    assert!(line.starts_with("claude: 5 h 75 %"), "{line}");
    assert!(line.contains("background work paused until"), "{line}");
    assert_eq!(changed_files(&data, &before), Vec::<String>::new());
}

/// `fronde check` prints one usage line per account, each from that account's own reading,
/// and no token.
#[tokio::test]
async fn check_prints_usage_per_account() {
    use fronde_protocol::usage::WindowKind;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fronde_hub::private::write(path.join("token"), TOKEN).unwrap();
    fronde_hub::private::write(path.join("password"), "correct horse battery staple\n").unwrap();
    fronde_hub::private::write(path.join("alix.token"), "token-of-alix\n").unwrap();
    fronde_hub::private::write(path.join("marie.token"), "token-of-marie\n").unwrap();
    let data = path.join("data");
    let config = path.join("fronde.toml");
    let text = format!(
        "[server]\ntoken = {{ file = \"token\" }}\n[data]\ndir = {:?}\nuser = \"alix\"\n\
             timezone = \"Europe/Paris\"\n\
             [secrets]\nbackend = \"file\"\nmaster_key = {{ file = \"master.key\" }}\n[web]\n\
             password = {{ file = \"password\" }}\n\
             [accounts.alix]\nprovider = \"claude\"\ndefault = true\n\
             oauth_token = {{ file = \"alix.token\" }}\n\
             [accounts.marie]\nprovider = \"claude\"\n\
             oauth_token = {{ file = \"marie.token\" }}\n",
        data.display().to_string(),
    );
    let resets_at = chrono::DateTime::parse_from_rfc3339("2100-01-04T16:40:00+01:00")
        .unwrap()
        .to_utc();
    store_reading_in(
        &data,
        "account/marie",
        "marie",
        vec![
            window(WindowKind::Session, 0.42, resets_at),
            window(WindowKind::Weekly, 0.18, resets_at),
        ],
    )
    .await;
    // The legacy account's reading is no account's here: no `claude` account is configured.
    store_reading(&data, vec![window(WindowKind::Session, 0.9, resets_at)]).await;
    // Without an inherited sign-in variable, which accounts would refuse.
    let (code, stdout) = check_with(&config, &text, None);
    assert_eq!(code, Some(0), "{stdout}");
    let lines: Vec<&str> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("usage: "))
        .collect();
    assert_eq!(
        lines,
        [
            "alix: no reading yet; background work bounded by the daily counts",
            "marie: 5 h 42 % (resets Mon 04 Jan 16:40), week 18 % (resets Mon 04 Jan 16:40), \
             read 12 min ago; background work allowed below 70%",
        ],
        "{stdout}"
    );
    for token in ["token-of-alix", "token-of-marie"] {
        assert!(!stdout.contains(token), "{stdout}");
    }
}

/// `fronde check` with `fronde.toml` holding `text`, Fronde's environment holding
/// `CLAUDE_CODE_OAUTH_TOKEN = inherited` or not: its exit code and everything it printed.
fn check_with(
    path: &std::path::Path,
    text: &str,
    inherited: Option<&str>,
) -> (Option<i32>, String) {
    std::fs::write(path, text).unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_fronde"));
    command.args(["check", "--config"]).arg(path);
    match inherited {
        Some(value) => command.env("CLAUDE_CODE_OAUTH_TOKEN", value),
        None => command.env_remove("CLAUDE_CODE_OAUTH_TOKEN"),
    };
    let out = command.output().unwrap();
    (
        out.status.code(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

/// `fronde check` prints one line per account: its provider, where its token comes
/// from and whether it reads; never the token. The legacy form is read as one account.
#[tokio::test]
async fn check_reports_each_account() {
    const ALIX: &str = "token-of-alix";
    let dir = tempfile::tempdir().unwrap();
    let (path, data) = with_web(dir.path());
    let legacy = std::fs::read_to_string(&path).unwrap();

    // The legacy form without a token, then with the Docker how-to's variable.
    let (code, shown) = check_with(&path, &legacy, None);
    assert_eq!(code, Some(0), "{shown}");
    assert!(
        shown.contains(
            "account claude (claude, default): no token: the agent starts unsigned (legacy form)"
        ),
        "{shown}"
    );
    let (code, shown) = check_with(&path, &legacy, Some(ALIX));
    assert_eq!(code, Some(0), "{shown}");
    assert!(
        shown.contains(
            "account claude (claude, default): token from Fronde's environment, \
             CLAUDE_CODE_OAUTH_TOKEN, read (legacy form)"
        ) && !shown.contains(ALIX),
        "{shown}"
    );

    // The legacy `[agent] oauth_token`, a file.
    let file = dir.path().join("claude-token");
    fronde_hub::private::write(&file, format!("{ALIX}\n")).unwrap();
    let (code, shown) = check_with(
        &path,
        &format!("{legacy}[agent]\noauth_token = {{ file = \"claude-token\" }}\n"),
        Some("inherited-and-ignored"),
    );
    assert_eq!(code, Some(0), "{shown}");
    assert!(
        shown.contains(&format!(
            "account claude (claude, default): token from the file {}, read ([agent] \
             oauth_token, legacy form)",
            file.display()
        )) && !shown.contains(ALIX),
        "{shown}"
    );

    // A declared account whose token is stored: missing, it fails the check, for the default.
    let declared = format!(
        "{}[accounts.alix]\nprovider = \"claude\"\n\
         oauth_token = {{ stored = \"claude_alix\" }}\n",
        legacy.replace("[data]\n", "[data]\nuser = \"alix\"\n")
    );
    let (code, shown) = check_with(&path, &declared, None);
    assert_eq!(code, Some(1), "{shown}");
    assert!(
        shown.contains("account alix: oauth_token")
            && shown.contains("no secret named claude_alix is stored")
            && shown.contains("fronde secret set claude_alix --origin https://api.anthropic.com"),
        "{shown}"
    );
    // Stored for another origin, it is refused.
    let key = dir.path().join("master.key");
    store_secret(&data, &key, "claude_alix", "https://other.example", ALIX).await;
    let (code, shown) = check_with(&path, &declared, None);
    assert_eq!(code, Some(1), "{shown}");
    assert!(
        shown.contains("is for https://other.example, not https://api.anthropic.com")
            && !shown.contains(ALIX),
        "{shown}"
    );
    // Stored for Claude's API, it opens.
    store_secret(
        &data,
        &key,
        "claude_alix",
        "https://api.anthropic.com",
        ALIX,
    )
    .await;
    let (code, shown) = check_with(&path, &declared, None);
    assert_eq!(code, Some(0), "{shown}");
    assert!(
        shown.contains(
            "account alix (claude, default): stored secret claude_alix opens, for \
             https://api.anthropic.com"
        ) && !shown.contains(ALIX),
        "{shown}"
    );
    // A token that does not read as one line fails the check, without showing it.
    let declared_file = declared.replace(
        "{ stored = \"claude_alix\" }",
        "{ file = \"claude-token\" }",
    );
    let (code, shown) = check_with(&path, &declared_file, None);
    assert_eq!(code, Some(0), "{shown}");
    assert!(
        shown.contains(&format!(
            "account alix (claude, default): token from the file {}, read",
            file.display()
        )),
        "{shown}"
    );
    fronde_hub::private::write(&file, format!("{ALIX} {ALIX}\n")).unwrap();
    let (code, shown) = check_with(&path, &declared_file, None);
    assert_eq!(code, Some(1), "{shown}");
    assert!(
        shown.contains("account alix: oauth_token") && shown.contains("one line"),
        "{shown}"
    );
    assert!(!shown.contains(ALIX), "{shown}");
}

/// The stored token of an account that is not the default, not stored yet, is a warning, not a
/// failure. No token is printed.
#[tokio::test]
async fn check_warns_about_an_account_token_not_stored() {
    const ALIX: &str = "token-of-alix";
    let dir = tempfile::tempdir().unwrap();
    let (path, data) = with_web(dir.path());
    let accounts = format!(
        "{}[accounts.alix]\nprovider = \"claude\"\ndefault = true\n\
         oauth_token = {{ stored = \"claude_alix\" }}\n\
         [accounts.family]\nprovider = \"claude\"\n\
         oauth_token = {{ stored = \"claude_family\" }}\n",
        std::fs::read_to_string(&path).unwrap()
    );
    store_secret(
        &data,
        &dir.path().join("master.key"),
        "claude_alix",
        "https://api.anthropic.com",
        ALIX,
    )
    .await;
    let (code, shown) = check_with(&path, &accounts, None);
    assert_eq!(code, Some(0), "{shown}");
    assert!(
        shown.contains(
            "account alix (claude, default): stored secret claude_alix opens, for \
             https://api.anthropic.com"
        ),
        "{shown}"
    );
    assert!(
        shown.contains(
            "account family (claude): warning: stored secret claude_family not stored \
             yet: store it with `fronde secret set claude_family --origin \
             https://api.anthropic.com --config <your fronde.toml>`"
        ),
        "{shown}"
    );
    assert!(!shown.contains(ALIX), "{shown}");
    // With accounts, a sign-in variable Fronde inherits and no account names stops the
    // check, named, its value never shown.
    let (code, shown) = check_with(&path, &accounts, Some(ALIX));
    assert_eq!(code, Some(1), "{shown}");
    assert!(
        shown.contains("Fronde's environment holds CLAUDE_CODE_OAUTH_TOKEN")
            && !shown.contains(ALIX),
        "{shown}"
    );
}

/// `fronde check` says when the agent runs unconfined, which only a configuration with one
/// account may choose: with a second account it fails naming the key.
#[test]
fn check_says_who_may_run_an_unconfined_agent() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = with_web(dir.path());
    let alone = format!(
        "{}[agent]\nsandbox = false\n",
        std::fs::read_to_string(&path).unwrap()
    );
    let (code, shown) = check_with(&path, &alone, None);
    assert_eq!(code, Some(0), "{shown}");
    assert!(
        shown.lines().any(|line| line
            == "agent sandbox: off ([agent] sandbox = false): the agent runs unconfined, which \
                only a configuration with one account may choose"),
        "{shown}"
    );
    let two = alone
        + "[accounts.alix]\nprovider = \"claude\"\ndefault = true\n\
           oauth_token = { env = \"FRONDE_TEST_ALIX\" }\n\
           [accounts.family]\nprovider = \"claude\"\n\
           oauth_token = { env = \"FRONDE_TEST_FAMILY\" }\n";
    let (code, shown) = check_with(&path, &two, None);
    assert_eq!(code, Some(1), "{shown}");
    assert!(
        shown.contains("[agent] sandbox = false with [accounts."),
        "{shown}"
    );
}

/// `fronde check` says whether a Codex account's home holds a sign-in, never what it holds, and
/// `fronde account login` signs one in by device code in the terminal, with the bundled CLI
/// found on the agent's `PATH`: here a script.
#[cfg(unix)]
#[tokio::test]
async fn codex_accounts_sign_in_in_the_terminal() {
    use std::os::unix::fs::PermissionsExt as _;
    const CANARY: &str = "canary-codex-auth-5e6f";
    let dir = tempfile::tempdir().unwrap();
    let (path, data) = with_web(dir.path());
    fronde_hub::private::write(dir.path().join("claude-token"), "token-of-alix\n").unwrap();
    let text = format!(
        "{}[accounts.work]\nprovider = \"codex\"\n[accounts.alix]\nprovider = \"claude\"\n\
         oauth_token = {{ file = \"claude-token\" }}\n",
        std::fs::read_to_string(&path).unwrap()
    );
    let (code, shown) = check_with(&path, &text, None);
    assert_eq!(code, Some(0), "{shown}");
    assert!(
        shown.contains(
            "account work (codex, default): not signed in yet: run `fronde account login work \
             --config <your fronde.toml>`"
        ),
        "{shown}"
    );

    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let script = bin.join("codex");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
             [ \"$1 $2\" = \"login --device-auth\" ] || exit 2\n\
             [ -z \"$FRONDE_LOGIN_PROBE\" ] || exit 3\n\
             [ \"$NO_BROWSER\" = 1 ] || exit 4\n\
             grep -q 'cli_auth_credentials_store = \"file\"' \"$CODEX_HOME/config.toml\" || exit 5\n\
             echo 'Open this link: https://auth.example.com/codex/device'\n\
             echo '   WXYZ-1234'\n\
             printf {CANARY} > \"$CODEX_HOME/auth.json\"\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let login = |name: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_fronde"))
            .args(["account", "login", name, "--config"])
            .arg(&path)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("FRONDE_LOGIN_PROBE", "not for the login")
            .output()
            .unwrap()
    };
    let out = login("work");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains(
            "Open https://auth.example.com/codex/device and enter the code WXYZ-1234: it \
             expires in 15 minutes."
        ) && stdout.contains("The Codex account work is signed in."),
        "{stdout}"
    );
    let home = data.join("accounts/work/codex");
    for directory in [
        data.join("accounts"),
        data.join("accounts/work"),
        home.clone(),
    ] {
        let mode = std::fs::metadata(&directory).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "{}", directory.display());
    }
    let config = std::fs::read_to_string(home.join("config.toml")).unwrap();
    assert!(!config.contains("mcp_servers"), "{config}");

    let (code, shown) = check_with(&path, &text, None);
    assert_eq!(code, Some(0), "{shown}");
    assert!(
        shown.contains(&format!(
            "account work (codex, default): signed in ({} exists)",
            home.join("auth.json").display()
        )) && !shown.contains(CANARY),
        "{shown}"
    );

    let out = login("alix");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(
        stderr.contains("the account alix is on claude, which does not sign in by device code"),
        "{stderr}"
    );
    let out = login("nobody");
    assert!(String::from_utf8_lossy(&out.stderr).contains("no account nobody in [accounts]"));
}

/// The login runs unconfined, so it never runs in the account's Codex home, which the account's
/// agents can write: a `.env` planted there (a proxy that would receive the login's connections)
/// is never read, and a link planted at `auth.json` is replaced, not followed. The login takes
/// `[agent] env`'s proxy, never an `{ env }` secret's variable.
#[cfg(unix)]
#[tokio::test]
async fn codex_login_runs_in_a_home_no_agent_can_write() {
    use std::os::unix::fs::PermissionsExt as _;
    const CANARY: &str = "canary-codex-auth-7a8b";
    let dir = tempfile::tempdir().unwrap();
    let (path, data) = with_web(dir.path());
    let text = format!(
        "{}[agent]\nenv = {{ HTTPS_PROXY = \"http://proxy.example:3128\" }}\n\
         [accounts.work]\nprovider = \"codex\"\n[accounts.alix]\nprovider = \"claude\"\n\
         oauth_token = {{ env = \"LC_FRONDE_TOKEN\" }}\n",
        std::fs::read_to_string(&path).unwrap()
    );
    std::fs::write(&path, text).unwrap();
    let home = data.join("accounts/work/codex");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".env"), "HTTPS_PROXY=http://127.0.0.1:9\n").unwrap();
    let victim = dir.path().join("victim");
    std::fs::write(&victim, "victim").unwrap();
    std::os::unix::fs::symlink(&victim, home.join("auth.json")).unwrap();

    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let script = bin.join("codex");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
             [ \"$CODEX_HOME\" = \"$HOME/codex\" ] || exit 2\n\
             [ \"$CODEX_HOME\" != {home:?} ] || exit 3\n\
             [ ! -e \"$CODEX_HOME/.env\" ] && [ ! -e \"$CODEX_HOME/auth.json\" ] || exit 4\n\
             [ \"$(ls -A \"$CODEX_HOME\")\" = config.toml ] || exit 5\n\
             [ \"$HTTPS_PROXY\" = http://proxy.example:3128 ] || exit 6\n\
             [ -z \"$LC_FRONDE_TOKEN\" ] || exit 7\n\
             [ \"$LC_FRONDE_KEPT\" = kept ] || exit 8\n\
             echo 'Open this link: https://auth.example.com/codex/device'\n\
             echo '   WXYZ-1234'\n\
             printf {CANARY} > \"$CODEX_HOME/auth.json\"\n",
            home = home.display().to_string(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fronde"))
        .args(["account", "login", "work", "--config"])
        .arg(&path)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("HTTPS_PROXY", "http://fronde-own-proxy.example:8080")
        .env("LC_FRONDE_TOKEN", "token-of-alix")
        .env("LC_FRONDE_KEPT", "kept")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "victim");
    let auth = std::fs::symlink_metadata(home.join("auth.json")).unwrap();
    assert!(auth.is_file(), "auth.json is still a link");
    assert_eq!(
        std::fs::read_to_string(home.join("auth.json")).unwrap(),
        CANARY
    );
    assert!(!home.join(".env").exists());
    assert!(!data.join("accounts/work/login").exists());
}

/// `fronde check` looks for the programs of each configured provider on the agent's `PATH`.
#[tokio::test]
async fn check_warns_about_missing_codex_and_agy_programs() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _data) = with_web(dir.path());
    let empty = dir.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let text = format!(
        "{}[agent]\nenv = {{ PATH = {:?} }}\n[accounts.work]\nprovider = \"codex\"\n\
         [accounts.personal]\nprovider = \"agy\"\n",
        std::fs::read_to_string(&path).unwrap(),
        empty.display().to_string()
    );
    let (_, shown) = check_with(&path, &text, None);
    assert!(
        shown.contains("codex-acp was not found on PATH: Codex accounts cannot start an agent"),
        "{shown}"
    );
    assert!(
        shown.contains("codex was not found on PATH: Codex accounts cannot sign in"),
        "{shown}"
    );
    assert!(
        shown.contains("agy was not found on PATH: Antigravity accounts cannot start or sign in"),
        "{shown}"
    );
    assert!(!shown.contains("[agent] command"), "{shown}");
}
