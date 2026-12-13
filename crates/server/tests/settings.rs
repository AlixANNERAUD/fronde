//! The settings page's routes: the accounts, the schedules and the web password. The agent is a
//! fake, its `PATH` holds only the fake sign-in programs of the test, and every credential is
//! made up.

use fronde_agent::acp::{AgentClient, AgentSpec};
use fronde_agent::assistant::Connector;
use fronde_agent::fake::{FakeScript, fake_agent};
use fronde_entity::schedules;
use futures::StreamExt as _;
use reqwest::header::{CONTENT_TYPE, COOKIE, LOCATION, ORIGIN, SET_COOKIE};
use reqwest::{Method, StatusCode};
use sea_orm::{ActiveValue::Set, EntityTrait};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const PASSWORD: &str = "correct horse battery staple";
const WAIT: Duration = Duration::from_secs(20);

struct Node {
    dir: tempfile::TempDir,
    addr: SocketAddr,
}

/// `fronde.toml` in `dir`, with `extra` sections after the common ones.
fn write_config(dir: &Path, web: &str, extra: &str) -> PathBuf {
    fronde_hub::private::write(dir.join("token"), TOKEN).unwrap();
    fronde_hub::private::write(dir.join("password"), format!("{PASSWORD}\n")).unwrap();
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let path = dir.join("fronde.toml");
    std::fs::write(
        &path,
        format!(
            "# kept comment\n[server]\nlisten = \"127.0.0.1:0\"\ntoken = {{ file = \"token\" }}\n\
             [data]\ndir = \"data\"\ntimezone = \"Europe/Paris\"\n[memory]\ngit = false\n\
             [secrets]\nmaster_key = {{ file = \"master.key\" }}\n\
             # No test reaches a real provider program: only the test's own are on the PATH.\n\
             [agent]\nenv = {{ PATH = {:?} }}\n{web}\n{extra}",
            bin.display().to_string()
        ),
    )
    .unwrap();
    path
}

const WEB: &str = "[web]\npassword = { file = \"password\" }";

fn connector() -> Connector {
    Arc::new(|spec: &AgentSpec, resume, events| {
        let spec = spec.clone();
        Box::pin(async move {
            let (transport, _handle) = fake_agent(FakeScript::default());
            AgentClient::connect(transport, &spec, resume, events).await
        })
    })
}

async fn start_with(dir: tempfile::TempDir, config: &Path) -> Node {
    let site = dir.path().join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("index.html"), "<!doctype html>").unwrap();
    let config = fronde_hub::config::load(config).unwrap();
    let (addr, _server) = timeout(WAIT, fronde::start_with(config, connector(), &site))
        .await
        .unwrap()
        .unwrap();
    Node { dir, addr }
}

async fn start(extra: &str) -> Node {
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), WEB, extra);
    start_with(dir, &config).await
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

impl Node {
    fn origin(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn config_text(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("fronde.toml")).unwrap()
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    /// Signs in with `password` and returns the cookie (`name=value`), if it is right.
    async fn try_sign_in(&self, password: &str) -> Option<String> {
        let body = format!("password={}", password.replace(' ', "+"));
        let response = client()
            .post(format!("{}/auth/sign-in", self.origin()))
            .header(ORIGIN, self.origin())
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .unwrap();
        response
            .headers()
            .get(SET_COOKIE)
            .map(|cookie| cookie.to_str().unwrap().split(';').next().unwrap().into())
    }

    async fn sign_in(&self) -> String {
        self.try_sign_in(PASSWORD).await.unwrap()
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        cookie: Option<&str>,
        origin: Option<&str>,
        body: Option<Value>,
    ) -> reqwest::Response {
        let mut request = client().request(method, format!("{}{path}", self.origin()));
        if let Some(cookie) = cookie {
            request = request.header(COOKIE, cookie);
        }
        if let Some(origin) = origin {
            request = request.header(ORIGIN, origin);
        }
        if let Some(body) = body {
            request = request
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_string());
        }
        timeout(WAIT, request.send()).await.unwrap().unwrap()
    }

    /// The chat's socket, as the page opens it.
    async fn chat(&self, cookie: &str) -> WebSocketStream<MaybeTlsStream<TcpStream>> {
        let mut request = format!("ws://{}/ws", self.addr)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("cookie", cookie.parse().unwrap());
        request
            .headers_mut()
            .insert("origin", self.origin().parse().unwrap());
        let (socket, _) = timeout(WAIT, tokio_tungstenite::connect_async(request))
            .await
            .unwrap()
            .unwrap();
        socket
    }

    /// A change from the page: signed in, from its own origin.
    async fn change(
        &self,
        method: Method,
        path: &str,
        cookie: &str,
        body: Option<Value>,
    ) -> (StatusCode, String) {
        let origin = self.origin();
        let response = self
            .request(method, path, Some(cookie), Some(&origin), body)
            .await;
        (response.status(), response.text().await.unwrap())
    }

    async fn post(&self, path: &str, cookie: &str, body: Value) -> (StatusCode, String) {
        self.change(Method::POST, path, cookie, Some(body)).await
    }

    async fn settings(&self, cookie: &str) -> Value {
        let response = self
            .request(Method::GET, "/auth/settings", Some(cookie), None, None)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        response.json().await.unwrap()
    }

    async fn account(&self, cookie: &str, name: &str) -> Value {
        let settings = self.settings(cookie).await;
        settings["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|account| account["name"] == name)
            .unwrap_or_else(|| panic!("no account {name}: {settings}"))
            .clone()
    }

    /// Waits until the sign-in of `name` is in `state`.
    async fn sign_in_state(&self, cookie: &str, name: &str, state: &str) -> Value {
        timeout(WAIT, async {
            loop {
                let account = self.account(cookie, name).await;
                if account["sign_in"]["state"] == state {
                    return account;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the sign-in of {name} never reached {state}"))
    }
}

#[cfg(unix)]
fn program(node_dir: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    let program = node_dir.join("bin").join(name);
    std::fs::write(&program, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
}

const CHANGES: [(&str, &str); 14] = [
    ("POST", "/auth/settings/accounts"),
    ("DELETE", "/auth/settings/accounts/claude"),
    ("POST", "/auth/settings/accounts/claude/sign-in"),
    ("DELETE", "/auth/settings/accounts/claude/sign-in"),
    ("POST", "/auth/settings/accounts/claude/code"),
    ("POST", "/auth/settings/accounts/claude/token"),
    ("POST", "/auth/settings/accounts/claude/model"),
    (
        "POST",
        "/auth/settings/accounts/claude/providers/openai/key",
    ),
    (
        "POST",
        "/auth/settings/accounts/claude/providers/openai/sign-in",
    ),
    ("POST", "/auth/settings/schedules/1"),
    ("DELETE", "/auth/settings/schedules/1"),
    ("POST", "/auth/settings/routines/preview"),
    ("POST", "/auth/settings/delegated-work"),
    ("POST", "/auth/settings/password"),
];

#[tokio::test]
async fn every_route_needs_the_sign_in_and_every_change_its_own_origin() {
    let node = start("").await;
    let cookie = node.sign_in().await;
    let origin = node.origin();
    for path in ["/auth/settings", "/settings"] {
        let response = node.request(Method::GET, path, None, None, None).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{path}");
        assert_eq!(response.headers()[LOCATION], "/sign-in");
    }
    for (method, path) in CHANGES {
        let method = Method::from_bytes(method.as_bytes()).unwrap();
        let signed_out = node
            .request(method.clone(), path, None, Some(&origin), Some(json!({})))
            .await;
        assert_eq!(
            signed_out.status(),
            StatusCode::SEE_OTHER,
            "{method} {path}"
        );
        for other in [Some("http://evil.example"), None] {
            let crossed = node
                .request(method.clone(), path, Some(&cookie), other, Some(json!({})))
                .await;
            assert_eq!(crossed.status(), StatusCode::FORBIDDEN, "{method} {path}");
        }
    }
}

#[tokio::test]
async fn delegated_models_show_only_exact_provider_and_role_matches_from_the_running_node() {
    let node = start(
        r#"
[accounts.personal]
provider = "codex"
[accounts.second]
provider = "opencode"
[threads.team]
review_rejections = 255
lookup = [[{ provider = "codex", model = "bad\u202Eid" }]]
mechanical = [[{ provider = "opencode", model = "build" }]]
implement = [
  [{ provider = "codex", model = "build" }],
  [{ provider = "codex", model = "build" }],
]
hard = [[{ provider = "claude", model = "not-configured" }]]
review = [[{ provider = "codex", model = "critic", model_prefix = "critic-" }]]
"#,
    )
    .await;
    let cookie = node.sign_in().await;
    let db = fronde_db::open(&node.data()).await.unwrap();
    let before = node.config_text();
    assert_eq!(node.settings(&cookie).await["delegated_models"], json!([]));
    let catalog = json!([
        {"id":"build", "name":"private account", "description":"private description"},
        {"id":"critic-2", "name":"critic"},
        {"id":"bad\u{202e}id", "name":"bad"},
        {"id":"not-configured", "name":"Not a configured provider"},
    ]);
    for provider in ["codex", "claude"] {
        fronde_db::kv::set(
            &db,
            &format!("provider/{provider}"),
            "models",
            catalog.to_string().into_bytes(),
            None,
        )
        .await
        .unwrap();
    }
    let expected = json!([{"role":"implement", "provider":"codex", "model":"build"}]);
    let response = node
        .request(Method::GET, "/auth/settings", Some(&cookie), None, None)
        .await;
    assert_eq!(response.headers()["cache-control"], "no-store");
    let settings = response.json::<Value>().await.unwrap();
    assert_eq!(settings["delegated_models"], expected);
    let policy = json!({"state": "threshold", "rejections_per_step": 255});
    assert_eq!(settings["review_policy"], policy);
    assert_eq!(node.config_text(), before);
    // A broken provider catalog must not hide another provider or break the profile.
    fronde_db::kv::set(
        &db,
        "provider/opencode",
        "models",
        b"invalid".to_vec(),
        None,
    )
    .await
    .unwrap();
    // Editing the file alone must not change the running policy.
    std::fs::write(
        node.dir.path().join("fronde.toml"),
        before
            .replace("build", "critic-2")
            .replace("review_rejections = 255", "cross_review = false"),
    )
    .unwrap();
    assert_eq!(node.settings(&cookie).await["delegated_models"], expected);
    fronde_db::kv::set(&db, "provider/codex", "models", b"invalid".to_vec(), None)
        .await
        .unwrap();
    let settings = node.settings(&cookie).await;
    assert_eq!(settings["delegated_models"], json!([]));
    assert_eq!(settings["review_policy"], policy);
    assert_eq!(settings["on_rejection"], "node");
    std::fs::write(
        node.dir.path().join("fronde.toml"),
        format!("{before}\n[accounts.new]\nprovider = \"agy\""),
    )
    .unwrap();
    let pending = node.settings(&cookie).await;
    assert_eq!(pending["restart_needed"], true);
    assert!(pending.get("delegated_models").is_none());
    assert_eq!(pending["review_policy"], policy);
}

#[tokio::test]
async fn delegated_models_stay_hidden_when_delegation_is_off() {
    let node = start("[threads]\nmax_depth = 0").await;
    let settings = node.settings(&node.sign_in().await).await;
    assert!(settings.get("delegated_models").is_none());
    assert_eq!(
        settings["review_policy"],
        json!({"state":"delegation_disabled"})
    );
}

#[tokio::test]
async fn review_preference_is_private_to_the_configured_owner_and_resets_to_node_policy() {
    let path = "/auth/settings/delegated-work";
    let node = start("").await;
    let cookie = node.sign_in().await;
    let before = node.config_text();
    assert_eq!(node.settings(&cookie).await["on_rejection"], "node");
    for invalid in [
        json!({"on_rejection": "retry"}),
        json!({"on_rejection": {"stop":null}}),
        json!({"on_rejection": false}),
        json!(["stop"]),
        json!({"on_rejection": "stop", "owner": "other"}),
        json!({"on_rejection": "stop", "delegated_models": []}),
        json!({"on_rejection": "stop", "review_rejections": 255}),
        json!({"on_rejection": "stop", "review_policy": {"state":"review_disabled"}}),
        json!({}),
    ] {
        assert_eq!(
            node.post(path, &cookie, invalid).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(node.settings(&cookie).await["on_rejection"], "node");
    let db = fronde_db::open(&node.data()).await.unwrap();
    for choice in ["stop", "node"] {
        let response = node
            .post(path, &cookie, json!({"on_rejection": choice}))
            .await;
        assert_eq!(response.0, StatusCode::NO_CONTENT, "{}", response.1);
        let settings = node.settings(&cookie).await;
        assert_eq!(settings["on_rejection"], choice);
        assert_eq!(
            settings["review_policy"],
            json!({"state": "threshold", "rejections_per_step": 2})
        );
        assert_eq!(settings["restart_needed"], false);
        assert_eq!(node.config_text(), before);
        let scope = "delegated-review-v1";
        let saved = fronde_db::kv::get(&db, scope, "me").await.unwrap();
        assert_eq!(saved.is_some(), choice == "stop");
        assert!(
            fronde_db::kv::get(&db, scope, "owner")
                .await
                .unwrap()
                .is_none()
        );
    }
}

#[tokio::test]
async fn review_preference_does_not_replace_an_unreadable_value_or_hide_other_settings() {
    let node = start("").await;
    let cookie = node.sign_in().await;
    let db = fronde_db::open(&node.data()).await.unwrap();
    let scope = "delegated-review-v1";
    fronde_db::kv::set(&db, scope, "me", b"malformed".to_vec(), None)
        .await
        .unwrap();
    let settings = node.settings(&cookie).await;
    assert_eq!(settings.get("on_rejection"), Some(&Value::Null));
    assert!(settings.get("review_policy").is_none());
    assert!(settings.get("delegated_models").is_none());
    assert_eq!(settings["restart_needed"], false);
    let response = node
        .post(
            "/auth/settings/delegated-work",
            &cookie,
            json!({"on_rejection":"node"}),
        )
        .await;
    assert_eq!(response.0, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!response.1.contains("malformed"));
    assert_eq!(
        fronde_db::kv::get(&db, scope, "me").await.unwrap().unwrap(),
        b"malformed"
    );
}

#[tokio::test]
async fn review_preference_requires_both_sign_in_and_a_named_personal_owner() {
    for web in [WEB, "[web]\nauth = \"none\""] {
        let dir = tempfile::tempdir().unwrap();
        let config = write_config(dir.path(), web, "");
        if web == WEB {
            let text = std::fs::read_to_string(&config)
                .unwrap()
                .replace("[data]", "[data]\nuser = \"  \"");
            std::fs::write(&config, text).unwrap();
        }
        let node = start_with(dir, &config).await;
        let cookie = if web == WEB {
            node.sign_in().await
        } else {
            String::new()
        };
        let settings = node.settings(&cookie).await;
        assert!(settings.get("on_rejection").is_none());
        assert!(settings.get("review_policy").is_none());
        assert!(settings.get("delegated_models").is_none());
        let response = node
            .post(
                "/auth/settings/delegated-work",
                &cookie,
                json!({"on_rejection":"stop"}),
            )
            .await;
        assert_eq!(response.0, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn adds_and_removes_accounts_and_keeps_the_comments() {
    let node = start(
        "# the main subscription\n[accounts.claude]\nprovider = \"claude\"\n\
         oauth_token = { stored = \"claude\" }\n",
    )
    .await;
    let cookie = node.sign_in().await;
    let settings = node.settings(&cookie).await;
    assert_eq!(settings["restart_needed"], false);
    assert_eq!(settings["accounts"][0]["name"], "claude");
    assert_eq!(settings["accounts"][0]["method"], "token");
    assert_eq!(settings["accounts"][0]["signed_in"], false);

    let before = node.config_text();
    for (body, expected) in [
        (
            json!({"provider": "claude", "name": "Bad name"}),
            "minuscule",
        ),
        (json!({"provider": "other", "name": "x"}), "fournisseur"),
        (
            json!({"provider": "codex", "name": "claude"}),
            "existe déjà",
        ),
        (json!({"provider": "codex"}), "invalide"),
    ] {
        let (status, text) = node.post("/auth/settings/accounts", &cookie, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
        assert!(text.contains(expected), "{text}");
    }
    assert_eq!(node.config_text(), before);

    for (provider, name) in [("codex", "work"), ("claude", "second")] {
        let body = json!({"provider": provider, "name": name});
        let (status, text) = node.post("/auth/settings/accounts", &cookie, body).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    }
    let text = node.config_text();
    assert!(
        text.contains("# kept comment") && text.contains("# the main subscription"),
        "{text}"
    );
    let loaded = fronde_hub::config::load(&node.dir.path().join("fronde.toml")).unwrap();
    // The account that was Claude's only one stays its default.
    assert!(loaded.accounts["claude"].default);
    assert!(!loaded.accounts["second"].default);
    assert_eq!(loaded.accounts["work"].provider, "codex");
    let settings = node.settings(&cookie).await;
    assert_eq!(settings["restart_needed"], true);
    assert_eq!(node.account(&cookie, "work").await["method"], "device");

    // A sign-in of the account to remove, which the removal deletes.
    let home = node.data().join("accounts/work/codex");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("auth.json"), "{}").unwrap();
    assert_eq!(node.account(&cookie, "work").await["signed_in"], true);
    let (status, text) = node
        .change(
            Method::DELETE,
            "/auth/settings/accounts/work",
            &cookie,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    assert!(!home.join("auth.json").exists());
    assert!(!node.config_text().contains("accounts.work"));

    // A home that an agent replaced with a link: the removal deletes nothing through it.
    let body = json!({"provider": "codex", "name": "linked"});
    let (status, text) = node.post("/auth/settings/accounts", &cookie, body).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::write(elsewhere.path().join("auth.json"), "{}").unwrap();
    std::fs::create_dir_all(node.data().join("accounts/linked")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), node.data().join("accounts/linked/codex"))
        .unwrap();
    let (status, text) = node
        .change(
            Method::DELETE,
            "/auth/settings/accounts/linked",
            &cookie,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    assert!(elsewhere.path().join("auth.json").exists());

    let (status, text) = node
        .change(
            Method::DELETE,
            "/auth/settings/accounts/ghost",
            &cookie,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    for (name, expected) in [
        ("second", StatusCode::NO_CONTENT),
        ("claude", StatusCode::BAD_REQUEST),
    ] {
        let path = format!("/auth/settings/accounts/{name}");
        let (status, text) = node.change(Method::DELETE, &path, &cookie, None).await;
        assert_eq!(status, expected, "{name}: {text}");
    }
    assert!(node.config_text().contains("accounts.claude"));
}

#[tokio::test]
async fn stores_a_claude_token_that_never_comes_back_and_deletes_it_with_the_account() {
    const SECRET: &str = "fake-token-4d2f9a";
    let node = start(
        "[accounts.claude]\nprovider = \"claude\"\noauth_token = { stored = \"claude\" }\n\
         [accounts.work]\nprovider = \"codex\"\n",
    )
    .await;
    let cookie = node.sign_in().await;
    for (path, token) in [
        ("/auth/settings/accounts/claude/token", "two words"),
        ("/auth/settings/accounts/claude/token", ""),
        ("/auth/settings/accounts/work/token", SECRET),
    ] {
        let (status, text) = node.post(path, &cookie, json!({"token": token})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
        assert!(!text.contains(SECRET), "{text}");
    }
    let (status, text) = node
        .post(
            "/auth/settings/accounts/claude/token",
            &cookie,
            json!({"token": format!(" {SECRET} ")}),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    assert_eq!(node.account(&cookie, "claude").await["signed_in"], true);
    assert!(!node.settings(&cookie).await.to_string().contains(SECRET));
    assert!(!node.config_text().contains(SECRET));

    let db = fronde_db::open(&node.data()).await.unwrap();
    let stored = fronde_db::secrets::list(&db, fronde_db::secrets::SOURCES)
        .await
        .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].origin, "https://api.anthropic.com");
    let (status, text) = node
        .change(
            Method::DELETE,
            "/auth/settings/accounts/claude",
            &cookie,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let stored = fronde_db::secrets::list(&db, fronde_db::secrets::SOURCES)
        .await
        .unwrap();
    assert_eq!(stored, []);
}

#[cfg(unix)]
#[tokio::test]
async fn signs_a_codex_account_in_by_its_code() {
    let node = start("[accounts.work]\nprovider = \"codex\"\n").await;
    program(
        node.dir.path(),
        "codex",
        "echo 'Open this link: https://auth.example.com/codex/device'\n\
         echo '   WXYZ-1234'\n\
         while [ ! -e \"$HOME/go\" ]; do /bin/sleep 0.05; done\n\
         echo '{}' > \"$CODEX_HOME/auth.json\"\n",
    );
    let cookie = node.sign_in().await;
    let start_path = "/auth/settings/accounts/work/sign-in";
    let (status, text) = node.change(Method::POST, start_path, &cookie, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let account = node.sign_in_state(&cookie, "work", "waiting").await;
    assert_eq!(
        account["sign_in"]["url"],
        "https://auth.example.com/codex/device"
    );
    assert_eq!(account["sign_in"]["code"], "WXYZ-1234");
    // A second start joins the first.
    let (status, _) = node.change(Method::POST, start_path, &cookie, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    std::fs::write(node.data().join("accounts/work/login/go"), "").unwrap();
    let account = node.sign_in_state(&cookie, "work", "done").await;
    assert_eq!(account["signed_in"], true);
    assert_eq!(account["sign_in"]["code"], Value::Null);
}

#[cfg(unix)]
#[tokio::test]
async fn an_antigravity_account_takes_the_code_pasted_in_the_page() {
    let node = start("[accounts.personal]\nprovider = \"agy\"\n").await;
    program(
        node.dir.path(),
        "agy",
        "echo 'https://accounts.google.com/o/oauth2/auth?client=fake'\n\
         read code\n\
         [ \"$code\" = fake-code ] || exit 1\n\
         directory=\"${2#--gemini-dir=}/antigravity-cli\"\n\
         /bin/mkdir -p \"$directory\"\n\
         echo fake > \"$directory/antigravity-oauth-token\"\n",
    );
    let cookie = node.sign_in().await;
    let code_path = "/auth/settings/accounts/personal/code";
    let (status, text) = node
        .post(code_path, &cookie, json!({"code": "early"}))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");

    let start_path = "/auth/settings/accounts/personal/sign-in";
    let (status, text) = node.change(Method::POST, start_path, &cookie, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let account = node.sign_in_state(&cookie, "personal", "waiting").await;
    assert_eq!(account["sign_in"]["paste"], true);
    let (status, text) = node
        .post(code_path, &cookie, json!({"code": "two lines\nhere"}))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    let (status, text) = node
        .post(code_path, &cookie, json!({"code": "fake-code"}))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let account = node.sign_in_state(&cookie, "personal", "done").await;
    assert_eq!(account["signed_in"], true);
}

/// An OpenCode account added from the page: a key sealed for OpenCode that never comes back,
/// never a Claude subscription, and a sign-in through OpenCode's own login. Removing the account
/// deletes both.
#[cfg(unix)]
#[tokio::test]
async fn an_opencode_account_connects_model_providers_by_key_and_sign_in() {
    const KEY: &str = "fake-router-key-7c1e";
    let node =
        start("[accounts.claude]\nprovider = \"claude\"\noauth_token = { stored = \"claude\" }\n")
            .await;
    program(
        node.dir.path(),
        "opencode",
        "echo '●  Go to: https://github.com/login/device'\n\
         echo '●  Enter code: WXYZ-1234'\n\
         while [ ! -e \"$HOME/go\" ]; do /bin/sleep 0.05; done\n\
         /bin/mkdir -p \"$XDG_DATA_HOME/opencode\"\n\
         echo '{\"github-copilot\":{\"type\":\"oauth\",\"refresh\":\"fake\"}}' \\\n\
         > \"$XDG_DATA_HOME/opencode/auth.json\"\n",
    );
    let cookie = node.sign_in().await;
    let body = json!({"provider": "opencode", "name": "router"});
    let (status, text) = node.post("/auth/settings/accounts", &cookie, body).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let account = node.account(&cookie, "router").await;
    assert_eq!(account["method"], "opencode");
    assert_eq!(account["signed_in"], false);

    let root = "/auth/settings/accounts/router/providers";
    for (path, token) in [
        (format!("{root}/anthropic/key"), "sk-ant-oat01-subscription"),
        (format!("{root}/openrouter/key"), "two words"),
        (format!("{root}/Not%20an%20id/key"), KEY),
        (format!("{root}/Open/key"), KEY),
        (
            "/auth/settings/accounts/claude/providers/openrouter/key".into(),
            KEY,
        ),
    ] {
        let (status, text) = node.post(&path, &cookie, json!({"token": token})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {text}");
        assert!(!text.contains(token), "{text}");
    }
    let (status, text) = node
        .post(
            &format!("{root}/openrouter/key"),
            &cookie,
            json!({"token": KEY}),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let text = node.config_text();
    assert!(
        text.contains("openrouter = { stored = \"opencode_router_openrouter\" }"),
        "{text}"
    );
    assert!(!text.contains(KEY), "{text}");
    assert!(!node.settings(&cookie).await.to_string().contains(KEY));
    let db = fronde_db::open(&node.data()).await.unwrap();
    let stored = fronde_db::secrets::list(&db, fronde_db::secrets::SOURCES)
        .await
        .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].name, "opencode_router_openrouter");
    assert_eq!(stored[0].origin, "https://opencode.ai");

    for (path, expected) in [
        (format!("{root}/anthropic/sign-in"), "clé d'API"),
        (format!("{root}/openrouter/sign-in"), "clé d'API"),
        ("/auth/settings/accounts/router/sign-in".into(), "à part"),
    ] {
        let (status, text) = node.change(Method::POST, &path, &cookie, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {text}");
        assert!(text.contains(expected), "{path}: {text}");
    }
    let path = format!("{root}/github-copilot/sign-in");
    let (status, text) = node.change(Method::POST, &path, &cookie, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let account = node.sign_in_state(&cookie, "router", "waiting").await;
    assert_eq!(account["sign_in"]["url"], "https://github.com/login/device");
    assert_eq!(account["sign_in"]["code"], "WXYZ-1234");
    let home = node.data().join("accounts/router/opencode");
    std::fs::write(home.join("login/go"), "").unwrap();
    let account = node.sign_in_state(&cookie, "router", "done").await;
    assert_eq!(account["signed_in"], true, "{account}");
    assert_eq!(
        account["model_providers"],
        json!([
            {"id": "openrouter", "method": "token", "connected": true},
            {"id": "github-copilot", "method": "device", "connected": true},
        ])
    );
    assert!(
        node.config_text()
            .contains("sign_in = [\"github-copilot\"]")
    );
    assert_eq!(node.settings(&cookie).await["restart_needed"], true);

    // The account's default model, of a provider it connects.
    let model_path = "/auth/settings/accounts/router/model";
    for model in ["claude-sonnet-4.5", "mistral/large"] {
        let (status, text) = node
            .post(model_path, &cookie, json!({"model": model}))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{model}: {text}");
    }
    let model = json!({"model": " openrouter/anthropic/claude-sonnet-4.5 "});
    let (status, text) = node.post(model_path, &cookie, model).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    assert_eq!(
        node.account(&cookie, "router").await["model"],
        "openrouter/anthropic/claude-sonnet-4.5"
    );
    let (status, text) = node.post(model_path, &cookie, json!({"model": ""})).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    assert_eq!(node.account(&cookie, "router").await["model"], Value::Null);

    let (status, text) = node
        .change(
            Method::DELETE,
            "/auth/settings/accounts/router",
            &cookie,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    assert!(!home.join("data/opencode/auth.json").exists());
    let stored = fronde_db::secrets::list(&db, fronde_db::secrets::SOURCES)
        .await
        .unwrap();
    assert_eq!(stored, []);
}

async fn schedule(node: &Node, rule: &str, enabled: bool) -> schedules::Model {
    let db = fronde_db::open(&node.data()).await.unwrap();
    let now = chrono::Utc::now();
    schedules::Entity::insert(schedules::ActiveModel {
        title: Set("Morning".into()),
        task: Set("Say hello".into()),
        rule: Set(rule.into()),
        provider: Set("claude".into()),
        account: Set(None),
        created_at: Set(now),
        last_run: Set(None),
        next_run: Set(if enabled {
            now + chrono::Duration::days(1)
        } else {
            now - chrono::Duration::days(1)
        }),
        enabled: Set(enabled),
        ..Default::default()
    })
    .exec_with_returning(&db)
    .await
    .unwrap()
}

#[tokio::test]
async fn lists_and_removes_schedules() {
    let node = start("").await;
    let cookie = node.sign_in().await;
    let row = schedule(&node, "0 8 * * *", true).await;
    let settings = node.settings(&cookie).await;
    assert_eq!(settings["schedules"][0]["title"], "Morning");
    assert_eq!(settings["schedules"][0]["rule"], "chaque jour à 8 h 00");
    assert_eq!(settings["schedules"][0]["last_run"], Value::Null);
    assert_eq!(settings["schedules"][0]["enabled"], true);
    let path = format!("/auth/settings/schedules/{}", row.id);
    let (status, text) = node.change(Method::DELETE, &path, &cookie, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    assert_eq!(node.settings(&cookie).await["schedules"], json!([]));
    let (status, _) = node.change(Method::DELETE, &path, &cookie, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn pauses_a_schedule_without_replacing_the_approved_task_or_account() {
    let node = start("").await;
    let cookie = node.sign_in().await;
    let row = schedule(&node, "0 8 * * *", true).await;
    let path = format!("/auth/settings/schedules/{}", row.id);
    for bad in [
        json!({}),
        json!({"enabled": "true"}),
        json!({"enabled": false, "task": "Other"}),
    ] {
        let (status, _) = node.post(&path, &cookie, bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let db = fronde_db::open(&node.data()).await.unwrap();
    // A repeat from a stale page must not move a retry set by the quota reserve.
    let (status, _) = node.post(&path, &cookie, json!({"enabled": true})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        node.settings(&cookie).await["schedules"][0]["next_run"],
        json!(row.next_run)
    );
    for _ in 0..2 {
        let (status, text) = node.post(&path, &cookie, json!({"enabled": false})).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
        let settings = node.settings(&cookie).await;
        assert_eq!(settings["schedules"][0]["enabled"], false);
        assert_eq!(settings["schedules"][0]["next_run"], Value::Null);
        let paused = schedules::Entity::find_by_id(row.id)
            .one(&db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            paused,
            schedules::Model {
                enabled: false,
                ..row.clone()
            }
        );
        assert!(
            fronde_hub::schedules::due(&db, row.next_run)
                .await
                .unwrap()
                .is_empty()
        );
    }
    let (status, _) = node
        .post(
            "/auth/settings/schedules/999",
            &cookie,
            json!({"enabled": true}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn resuming_a_schedule_skips_missed_occurrences_in_the_nodes_timezone() {
    let node = start("").await;
    let cookie = node.sign_in().await;
    let now = chrono::Utc::now();
    // Ahead even across a clock change, so the real scheduler cannot run it during this test.
    let rule = (now + chrono::Duration::hours(6))
        .with_timezone(&chrono_tz::Europe::Paris)
        .format("0 %H * * *")
        .to_string();
    let row = schedule(&node, &rule, false).await;
    let path = format!("/auth/settings/schedules/{}", row.id);
    let next = fronde_hub::schedules::Rule::parse(&rule)
        .unwrap()
        .next(now, chrono_tz::Europe::Paris)
        .unwrap()
        .to_utc();
    let db = fronde_db::open(&node.data()).await.unwrap();
    for _ in 0..2 {
        let (status, text) = node.post(&path, &cookie, json!({"enabled": true})).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
        let settings = node.settings(&cookie).await;
        assert_eq!(settings["schedules"][0]["enabled"], true);
        assert_eq!(settings["schedules"][0]["next_run"], json!(next));
        let resumed = schedules::Entity::find_by_id(row.id)
            .one(&db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            resumed,
            schedules::Model {
                enabled: true,
                next_run: next,
                ..row.clone()
            }
        );
    }
}

#[tokio::test]
async fn a_broken_schedule_can_be_paused_but_not_resumed() {
    let node = start("").await;
    let cookie = node.sign_in().await;
    let row = schedule(&node, "bad rule", true).await;
    let path = format!("/auth/settings/schedules/{}", row.id);
    let (status, _) = node.post(&path, &cookie, json!({"enabled": false})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, text) = node.post(&path, &cookie, json!({"enabled": true})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    assert!(text.contains("règle"));
    assert_eq!(
        node.settings(&cookie).await["schedules"][0]["enabled"],
        false
    );
}

#[tokio::test]
async fn a_new_password_ends_the_other_sessions() {
    const NEW: &str = "a much longer new passphrase";
    let node = start("").await;
    let cookie = node.sign_in().await;
    let other = cookie.clone();
    let password = |current: &str, new: &str, again: &str| json!({"current": current, "new": new, "again": again});
    let path = "/auth/settings/password";
    for (body, expected) in [
        (password("wrong password", NEW, NEW), "incorrect"),
        (
            password(PASSWORD, NEW, "something else entirely"),
            "différents",
        ),
        (password(PASSWORD, "short", "short"), "12 caractères"),
        (password(PASSWORD, TOKEN, TOKEN), "server.token"),
        (
            password(PASSWORD, "two\nlines of password", "two\nlines of password"),
            "ligne",
        ),
        (json!({"current": PASSWORD}), "invalide"),
    ] {
        // A wrong password holds the check for a second.
        tokio::time::sleep(Duration::from_millis(1_100)).await;
        let (status, text) = node.post(path, &cookie, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
        assert!(text.contains(expected), "{text}");
        assert!(!text.contains(NEW), "{text}");
    }
    let file = node.dir.path().join("password");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("{PASSWORD}\n")
    );

    let origin = node.origin();
    let mut socket = node.chat(&cookie).await;
    let response = node
        .request(
            Method::POST,
            path,
            Some(&cookie),
            Some(&origin),
            Some(password(PASSWORD, NEW, NEW)),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let renewed = response.headers()[SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    assert_ne!(renewed, cookie);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), NEW);
    let page = |cookie: String| {
        let node = &node;
        async move {
            node.request(Method::GET, "/auth/settings", Some(&cookie), None, None)
                .await
                .status()
        }
    };
    // An open chat closes, and may reconnect only with the new cookie.
    timeout(WAIT, async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Close(frame))) => {
                    assert_eq!(frame.unwrap().code, CloseCode::Restart);
                    break;
                }
                Some(Ok(_)) => {}
                other => panic!("the chat did not close: {other:?}"),
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(page(other).await, StatusCode::SEE_OTHER);
    assert_eq!(page(renewed).await, StatusCode::OK);
    assert_eq!(node.try_sign_in(PASSWORD).await, None);
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    assert!(node.try_sign_in(NEW).await.is_some());
}

#[tokio::test]
async fn a_password_from_the_environment_or_none_is_not_changed_here() {
    for web in [
        "[web]\npassword = { env = \"HOME\" }",
        "[web]\nauth = \"none\"",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let config = write_config(dir.path(), web, "");
        let node = start_with(dir, &config).await;
        // With no sign-in there is no cookie; else the password is the value of `HOME`.
        let cookie = match std::env::var("HOME") {
            Ok(password) if web.contains("env") => node.try_sign_in(&password).await.unwrap(),
            _ => String::new(),
        };
        let settings = node.settings(&cookie).await;
        assert_eq!(settings["password"]["change"], false, "{web}");
        let body = json!({"current": "x", "new": "y", "again": "y"});
        let (status, text) = node.post("/auth/settings/password", &cookie, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    }
}
