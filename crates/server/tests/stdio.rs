//! A fake MCP server using the real command source and confinement helper.

#![cfg(unix)]

#[cfg(target_os = "linux")]
use fronde_agent::confine::Support;
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, ContentBlock};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

const SERVER: &str = r#"
import errno, json, os, pathlib, socket, sys

if sys.platform == 'linux':
    environment = dict(
        os.fsdecode(field).split('=', 1)
        for field in pathlib.Path('/proc/self/environ').read_bytes().split(b'\0')
        if field
    )
else:
    environment = dict(os.environ)
    environment.pop('LC_CTYPE', None)  # Python can set it during startup.
expected = {'PATH', 'HOME', 'TMPDIR', 'FROM_FILE', 'FROM_ENV', 'FROM_STORE'}
expected.update(sys.argv[5].split())
if sys.platform == 'linux':
    assert set(environment) == expected, (set(environment), expected)
else:
    # A launcher such as the macOS python3 shim may add variables of its own.
    assert expected <= set(environment), (set(environment), expected)
    assert 'FRONDE_KEYCHAIN' not in environment, set(environment)
assert environment['FROM_FILE'] == 'file-value'
assert environment['FROM_ENV'] == 'off'
assert environment['FROM_STORE'] == 'stored-value'
assert environment['HOME'] == (sys.argv[4] or os.getcwd())
assert environment['TMPDIR'] == os.getcwd()
pathlib.Path('marker').write_text('inside')
if sys.argv[3] == 'confined':
    try:
        pathlib.Path(sys.argv[1]).write_text('outside')
    except PermissionError:
        pass
    else:
        raise AssertionError('outside write was allowed')
    with socket.socket() as connection:
        assert connection.connect_ex(('127.0.0.1', int(sys.argv[2]))) == errno.EACCES
else:
    pathlib.Path(sys.argv[1]).write_text('outside')

for line in sys.stdin:
    request = json.loads(line)
    if 'id' not in request:
        continue
    result = {
        'initialize': {
            'protocolVersion': request.get('params', {}).get('protocolVersion'),
            'capabilities': {'tools': {}},
            'serverInfo': {'name': 'sandbox-check', 'version': '1'},
        },
        'tools/list': {'tools': [{'name': 'check', 'inputSchema': {'type': 'object'}}]},
        'tools/call': {'content': [{'type': 'text', 'text': 'ready'}]},
    }[request['method']]
    print(json.dumps({'jsonrpc': '2.0', 'id': request['id'], 'result': result}), flush=True)
"#;

#[tokio::test]
#[cfg(target_os = "linux")]
async fn stdio_upstream_runs_with_its_own_home_ports_and_secrets() {
    let support = Support::probe();
    if !support.tcp_ports() || !support.seccomp {
        assert!(std::env::var_os("FRONDE_REQUIRE_LANDLOCK").is_none());
        eprintln!("command source test requires Landlock TCP rules and seccomp");
        return;
    }
    check_upstream(true).await;
}

#[tokio::test]
async fn stdio_upstream_clears_the_environment_and_accepts_a_home_override_by_default() {
    check_upstream(false).await;
}

async fn check_upstream(sandbox: bool) {
    let root = tempfile::tempdir().unwrap();
    let configuration = root.path().join("configuration");
    let data = root.path().join("data");
    let outside = root.path().join("outside");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::fs::create_dir(&configuration).unwrap();
    fronde_fs::write(configuration.join("credential"), b"file-value").unwrap();
    fronde_fs::write(configuration.join("token"), TOKEN.as_bytes()).unwrap();
    let override_home = root.path().join("custom-home");
    let home_override = if sandbox {
        ""
    } else {
        override_home.to_str().unwrap()
    };

    let file = configuration.join("fronde.toml");
    let mut document = format!(
        r#"
[server]
listen = "127.0.0.1:0"
token = {{ file = "token" }}
[data]
dir = "{}"
timezone = "UTC"
[secrets]
backend = "file"
[[sources]]
kind = "mcp"
name = "sandbox_check"
env = {{ FROM_FILE = {{ file = "credential" }}, FROM_ENV = {{ env = "FRONDE_KEYCHAIN" }}, FROM_STORE = {{ stored = "test" }} }}
"#,
        data.display()
    )
    .parse::<toml_edit::DocumentMut>()
    .unwrap();
    if sandbox {
        document["sources"][0]["sandbox"] = toml_edit::value(true);
        document["sources"][0]["connect_ports"] = toml_edit::value(toml_edit::Array::new());
    } else {
        fronde_fs::write(configuration.join("home-value"), home_override).unwrap();
        let value: toml_edit::Value = "{ file = 'home-value' }".parse().unwrap();
        document["sources"][0]["env"]
            .as_inline_table_mut()
            .unwrap()
            .insert("HOME", value);
    }
    let inherited = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "no_proxy",
        "all_proxy",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "REQUESTS_CA_BUNDLE",
        "NODE_EXTRA_CA_CERTS",
        "LANG",
    ]
    .into_iter()
    .filter(|name| std::env::var_os(name).is_some())
    .collect::<Vec<_>>()
    .join(" ");
    let mut command = toml_edit::Array::new();
    command.push(if cfg!(target_os = "linux") {
        "/usr/bin/python3"
    } else {
        "python3"
    });
    if sandbox {
        command.push("-c");
        command.push(SERVER);
    } else {
        let script = configuration.join("server.py");
        std::fs::write(&script, SERVER).unwrap();
        command.push(script.to_str().unwrap());
    }
    for argument in [
        outside.to_str().unwrap(),
        &port.to_string(),
        if sandbox { "confined" } else { "unconfined" },
        home_override,
        &inherited,
    ] {
        command.push(argument);
    }
    document["sources"][0]["command"] = toml_edit::value(command);
    std::fs::write(&file, document.to_string()).unwrap();
    let mut config = fronde_hub::config::load(&file).unwrap();
    if !sandbox {
        config.agent.limits.memory = None;
        config.agent.limits.cpus = None;
        config.agent.limits.tasks = None;
    }
    fronde::secret::set(
        &config,
        "test",
        "stdio:sandbox_check",
        &"stored-value".into(),
        None,
        &mut Vec::new(),
    )
    .await
    .unwrap();

    let helper = Path::new(env!("CARGO_BIN_EXE_fronde"));
    let (address, server) = fronde::start_with_helper(config, helper).await.unwrap();
    let client = ()
        .serve(StreamableHttpClientTransport::from_config(
            StreamableHttpClientTransportConfig::with_uri(format!("http://{address}/mcp"))
                .auth_header(TOKEN),
        ))
        .await
        .unwrap();
    let arguments = serde_json::json!({"name": "sandbox_check_check", "arguments": {}});
    let request = CallToolRequestParams::new("use_tool")
        .with_arguments(arguments.as_object().unwrap().clone());
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let reply = client.call_tool(request.clone()).await.unwrap();
            if reply.is_error != Some(true) {
                assert!(
                    matches!(reply.content.as_slice(),
                    [ContentBlock::Text(text)] if text.text == r#"{"result":"ready"}"#),
                    "{reply:?}"
                );
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the command source did not register its tool");

    let home = data.join("sources/sandbox_check/home");
    assert_eq!(
        std::fs::read_to_string(home.join("marker")).unwrap(),
        "inside"
    );
    assert_eq!(home.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(outside.exists(), !sandbox);
    server.abort();
}
