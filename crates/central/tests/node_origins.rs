//! `[server] node_domain`: each node has an origin of its own (ADR 0023). The requests go to the
//! in-process central with the `Host` and `Origin` headers that a browser behind the TLS proxy
//! sends. The relay to a real node is tested in `crates/server/tests/central.rs`.

use fronde_central::{DatabaseConnection, nodes, people};
use fronde_protocol::node::PairRequest;
use reqwest::header::{CONTENT_TYPE, COOKIE, HOST, LOCATION, ORIGIN, SET_COOKIE};
use reqwest::{Method, Response, StatusCode};
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(10);
const DOMAIN: &str = "central.example";
const SIGN_IN_COOKIE: &str = "__Host-fronde_central";
const SESSION_COOKIE: &str = "__Host-fronde_node_session";

fn config(directory: &Path, node_domain: &str) -> fronde_central::config::Config {
    toml::from_str(&format!(
        "[server]\nlisten = \"127.0.0.1:0\"\nsecure_cookie = true\nnode_domain = \"{node_domain}\"\n\
         [data]\ndir = {:?}\n",
        directory.join("data").display().to_string()
    ))
    .unwrap()
}

struct Central {
    address: SocketAddr,
    db: DatabaseConnection,
    _directory: tempfile::TempDir,
}

async fn start() -> Central {
    let directory = tempfile::tempdir().unwrap();
    let config = config(directory.path(), DOMAIN);
    let (address, _) = fronde_central::start(config.clone()).await.unwrap();
    let db = fronde_central::open(&config.data.dir).await.unwrap();
    Central {
        address,
        db,
        _directory: directory,
    }
}

/// A request for `host`. `origin` is the `Origin` header, and `headers` are the other ones.
struct Request<'a> {
    host: &'a str,
    method: Method,
    path: &'a str,
    origin: Option<&'a str>,
    cookie: Option<&'a str>,
    headers: &'a [(&'a str, &'a str)],
    body: &'a str,
}

impl Central {
    async fn send(&self, request: Request<'_>) -> Response {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let mut builder = client
            .request(
                request.method,
                format!("http://{}{}", self.address, request.path),
            )
            .header(HOST, request.host)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(request.body.to_owned());
        if let Some(origin) = request.origin {
            builder = builder.header(ORIGIN, origin);
        }
        if let Some(cookie) = request.cookie {
            builder = builder.header(COOKIE, cookie);
        }
        for (name, value) in request.headers {
            builder = builder.header(*name, *value);
        }
        timeout(WAIT, builder.send()).await.unwrap().unwrap()
    }

    async fn get(&self, host: &str, path: &str, cookie: Option<&str>) -> Response {
        self.send(Request {
            host,
            method: Method::GET,
            path,
            origin: None,
            cookie,
            headers: &[],
            body: "",
        })
        .await
    }

    /// Posts a form as a page of `host` does.
    async fn post(&self, host: &str, path: &str, body: &str, cookie: Option<&str>) -> Response {
        let origin = format!("https://{host}");
        self.send(Request {
            host,
            method: Method::POST,
            path,
            origin: Some(&origin),
            cookie,
            headers: &[],
            body,
        })
        .await
    }

    async fn sign_in(&self, name: &str, password: &str) -> String {
        let body = format!("name={name}&password={password}");
        let response = self.post(DOMAIN, "/central/sign-in", &body, None).await;
        assert_eq!(location(&response), "/");
        set_cookie(&response, SIGN_IN_COOKIE)
    }

    async fn paired(&self, owner: &str) -> String {
        let request = PairRequest {
            code: nodes::new_code(&self.db, owner).await.unwrap(),
            node_id: uuid::Uuid::new_v4().to_string(),
            name: "laptop".into(),
            platform: "linux".into(),
        };
        nodes::pair(&self.db, &request).await.unwrap().unwrap();
        request.node_id
    }

    /// *Ouvrir*: the path of the hand-over on the origin of the node.
    async fn hand_over(&self, id: &str, cookie: &str) -> String {
        let response = self
            .post(DOMAIN, "/central/open", &format!("node={id}"), Some(cookie))
            .await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        let address = location(&response);
        let path = address
            .strip_prefix(&format!("https://{}", node_host(id)))
            .unwrap_or_else(|| panic!("not the origin of the node: {address}"));
        assert!(path.starts_with("/central/enter?token="), "{address}");
        path.to_owned()
    }

    /// Opens the node `id`: the session cookie of its origin.
    async fn open(&self, id: &str, cookie: &str) -> String {
        let path = self.hand_over(id, cookie).await;
        let response = self
            .send(Request {
                host: &node_host(id),
                method: Method::GET,
                path: &path,
                origin: None,
                cookie: None,
                headers: &[("sec-fetch-site", "same-site")],
                body: "",
            })
            .await;
        assert_eq!(location(&response), "/");
        set_cookie(&response, SESSION_COOKIE)
    }

    /// Whether the session cookie opens the node: the node of these tests is not connected, so
    /// the central answers that it is offline.
    async fn holds(&self, id: &str, session: &str) -> bool {
        let response = self.get(&node_host(id), "/", Some(session)).await;
        match response.status() {
            StatusCode::SERVICE_UNAVAILABLE => true,
            StatusCode::SEE_OTHER => {
                assert_eq!(location(&response), "/sign-in");
                false
            }
            other => panic!("unexpected answer: {other}"),
        }
    }
}

fn node_host(id: &str) -> String {
    format!("{id}.{DOMAIN}")
}

fn location(response: &Response) -> &str {
    response.headers()[LOCATION].to_str().unwrap()
}

/// The `name=value` of the cookie `name` that a response sets, which is a `__Host-` cookie.
fn set_cookie(response: &Response, name: &str) -> String {
    let cookie = response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap())
        .find(|value| value.starts_with(&format!("{name}=")))
        .unwrap_or_else(|| panic!("no cookie {name}"));
    let attributes: Vec<&str> = cookie.split("; ").skip(1).collect();
    for required in ["HttpOnly", "Secure", "Path=/", "SameSite=Lax"] {
        assert!(attributes.contains(&required), "{cookie}");
    }
    assert!(!cookie.contains("Domain"), "{cookie}");
    cookie.split(';').next().unwrap().to_owned()
}

#[tokio::test]
async fn node_domain_needs_https_and_a_host_name() {
    let directory = tempfile::tempdir().unwrap();
    let mut insecure = config(directory.path(), DOMAIN);
    insecure.server.secure_cookie = false;
    let error = fronde_central::start(insecure).await.unwrap_err();
    assert!(
        error.to_string().contains("secure_cookie = true"),
        "{error}"
    );
    let error = fronde_central::start(config(directory.path(), "https://central.example"))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("node_domain"), "{error}");
}

#[tokio::test]
async fn the_central_pages_are_on_its_host_with_a_host_only_cookie() {
    let central = start().await;
    let password = people::add(&central.db, "maman").await.unwrap();
    let response = central.get(DOMAIN, "/", None).await;
    assert_eq!(location(&response), "/central/");
    let response = central.get(DOMAIN, "/central/", None).await;
    assert_eq!(location(&response), "/central/sign-in");
    let cookie = central.sign_in("maman", &password).await;
    // The port is the browser's business.
    let home = central
        .get(&format!("{DOMAIN}:8443"), "/central/", Some(&cookie))
        .await;
    assert_eq!(home.status(), StatusCode::OK);
    set_cookie(&home, SIGN_IN_COOKIE);
    assert!(home.text().await.unwrap().contains("Bonjour maman"));

    // A page of a node can set a cookie for the whole domain, but not one of a `__Host-` name.
    // The central does not read the other name.
    let planted = "fronde_central=papa.00; fronde_node=x";
    let both = format!("{planted}; {cookie}");
    let response = central.get(DOMAIN, "/central/", Some(&both)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = central.get(DOMAIN, "/central/", Some(planted)).await;
    assert_eq!(location(&response), "/central/sign-in");
    // A second cookie of the real name was planted: refused.
    let twice = format!("{SIGN_IN_COOKIE}=papa.00; {cookie}");
    let response = central.get(DOMAIN, "/central/", Some(&twice)).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    // The cookie of the shared-origin mode does not sign in.
    let old = cookie.replace(SIGN_IN_COOKIE, "fronde_central");
    let response = central.get(DOMAIN, "/central/", Some(&old)).await;
    assert_eq!(location(&response), "/central/sign-in");

    // Nothing is relayed on the central's host, and no service worker runs on it.
    for path in ["/sw.js", "/t/2", "/ws"] {
        let response = central.get(DOMAIN, path, Some(&cookie)).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn other_hosts_are_refused() {
    let central = start().await;
    let id = uuid::Uuid::new_v4().to_string();
    for host in [
        central.address.to_string(),
        "localhost".to_owned(),
        "other.example".to_owned(),
        format!("x{DOMAIN}"),
        format!("www.{DOMAIN}"),
        format!("x.{}", node_host(&id)),
        format!("{}.{DOMAIN}", id.replace('-', "")),
        format!("{id}.other.example"),
    ] {
        for path in ["/", "/central/sign-in", "/node/ws"] {
            let response = central.get(&host, path, None).await;
            assert_eq!(
                response.status(),
                StatusCode::MISDIRECTED_REQUEST,
                "{host}{path}"
            );
        }
    }
}

#[tokio::test]
async fn only_the_owner_opens_a_node_and_a_token_works_once() {
    let central = start().await;
    let password = people::add(&central.db, "maman").await.unwrap();
    let other = people::add(&central.db, "papa").await.unwrap();
    let id = central.paired("maman").await;
    let theirs = central.paired("papa").await;
    let cookie = central.sign_in("maman", &password).await;

    // Another person's node and no node at all look the same.
    for node in [theirs.as_str(), &uuid::Uuid::new_v4().to_string(), "x"] {
        let response = central
            .post(
                DOMAIN,
                "/central/open",
                &format!("node={node}"),
                Some(&cookie),
            )
            .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{node}");
    }

    let path = central.hand_over(&id, &cookie).await;
    // Not on another node's origin, and not from a link that another site holds.
    let response = central.get(&node_host(&theirs), &path, None).await;
    assert_eq!(location(&response), "https://central.example/central/");
    assert!(response.headers().get(SET_COOKIE).is_none());
    for site in ["cross-site", "none"] {
        let response = central
            .send(Request {
                host: &node_host(&id),
                method: Method::GET,
                path: &path,
                origin: None,
                cookie: None,
                headers: &[("sec-fetch-site", site)],
                body: "",
            })
            .await;
        assert!(response.headers().get(SET_COOKIE).is_none(), "{site}");
    }
    // A client that does not say where the request comes from is refused too.
    let response = central.get(&node_host(&id), &path, None).await;
    assert!(response.headers().get(SET_COOKIE).is_none());
    let response = central
        .send(Request {
            host: &node_host(&id),
            method: Method::GET,
            path: &path,
            origin: None,
            cookie: None,
            headers: &[("sec-fetch-site", "same-site")],
            body: "",
        })
        .await;
    assert_eq!(location(&response), "/");
    let session = set_cookie(&response, SESSION_COOKIE);
    let again = central.get(&node_host(&id), &path, None).await;
    assert!(again.headers().get(SET_COOKIE).is_none());
    assert!(central.holds(&id, &session).await);

    // The cookie holds for its node only, whoever owns the other one.
    assert!(!central.holds(&theirs, &session).await);
    let second = central.paired("maman").await;
    assert!(!central.holds(&second, &session).await);
    // papa's own cookie does not open maman's node.
    let their_cookie = central.sign_in("papa", &other).await;
    let their_session = central.open(&theirs, &their_cookie).await;
    assert!(!central.holds(&id, &their_session).await);
    // The sign-in cookie of the central is not a session of a node.
    assert!(!central.holds(&id, &cookie).await);
    let twice = format!("{SESSION_COOKIE}=00; {session}");
    let response = central.get(&node_host(&id), "/", Some(&twice)).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_node_origin_has_no_central_page_and_checks_the_origin() {
    let central = start().await;
    let password = people::add(&central.db, "maman").await.unwrap();
    let id = central.paired("maman").await;
    let second = central.paired("maman").await;
    let cookie = central.sign_in("maman", &password).await;
    let session = central.open(&id, &cookie).await;
    let host = node_host(&id);

    let response = central.get(&host, "/central/", Some(&session)).await;
    assert_eq!(location(&response), "https://central.example/central/");
    for path in ["/central/remove", "/central/sign-in", "/node/pair"] {
        let response = central
            .post(&host, path, &format!("node={id}"), Some(&session))
            .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }

    // The central signs in, not the node: a page is sent there, and a script gets 401.
    let response = central.get(&host, "/sign-in", Some(&session)).await;
    assert_eq!(location(&response), "https://central.example/central/");
    let response = central
        .send(Request {
            host: &host,
            method: Method::GET,
            path: "/sign-in",
            origin: None,
            cookie: None,
            headers: &[("sec-fetch-mode", "cors")],
            body: "",
        })
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // A page of another node is same-site, so the browser sends the cookie: refused by origin.
    for origin in [
        format!("https://{}", node_host(&second)),
        format!("https://{DOMAIN}"),
        format!("http://{host}"),
        "null".to_owned(),
    ] {
        let response = central
            .send(Request {
                host: &host,
                method: Method::POST,
                path: "/auth/settings",
                origin: Some(&origin),
                cookie: Some(&session),
                headers: &[],
                body: "",
            })
            .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{origin}");
    }
    let response = central
        .send(Request {
            host: &host,
            method: Method::POST,
            path: "/auth/settings",
            origin: None,
            cookie: Some(&session),
            headers: &[],
            body: "",
        })
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let response = central
        .post(&host, "/auth/settings", "", Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

    // A page of a node cannot act on the central either.
    let origin = format!("https://{host}");
    for path in [
        "/central/open",
        "/central/remove",
        "/central/pair",
        "/central/sign-out",
    ] {
        let response = central
            .send(Request {
                host: DOMAIN,
                method: Method::POST,
                path,
                origin: Some(&origin),
                cookie: Some(&cookie),
                headers: &[],
                body: &format!("node={id}"),
            })
            .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
}

#[tokio::test]
async fn sign_out_removal_and_a_new_password_end_the_sessions() {
    let central = start().await;
    let password = people::add(&central.db, "maman").await.unwrap();
    let id = central.paired("maman").await;
    let cookie = central.sign_in("maman", &password).await;

    let session = central.open(&id, &cookie).await;
    let pending = central.hand_over(&id, &cookie).await;
    let response = central
        .post(DOMAIN, "/central/sign-out", "", Some(&cookie))
        .await;
    assert_eq!(location(&response), "/central/sign-in");
    assert!(
        response.headers()[SET_COOKIE]
            .to_str()
            .unwrap()
            .starts_with(&format!("{SIGN_IN_COOKIE}=;"))
    );
    assert!(!central.holds(&id, &session).await);
    let response = central.get(&node_host(&id), &pending, None).await;
    assert!(response.headers().get(SET_COOKIE).is_none());

    // The command line changes the password in another process.
    let cookie = central.sign_in("maman", &password).await;
    let session = central.open(&id, &cookie).await;
    assert!(central.holds(&id, &session).await);
    let password = people::reset(&central.db, "maman").await.unwrap();
    assert!(!central.holds(&id, &session).await);

    let cookie = central.sign_in("maman", &password).await;
    let session = central.open(&id, &cookie).await;
    let response = central
        .post(
            DOMAIN,
            "/central/remove",
            &format!("node={id}"),
            Some(&cookie),
        )
        .await;
    assert_eq!(location(&response), "/central/");
    assert!(!central.holds(&id, &session).await);
}

fn with_oidc(directory: &Path) -> String {
    format!(
        r#"[server]
listen = "127.0.0.1:0"
secure_cookie = true
node_domain = "central.example"

[data]
dir = {:?}

[oidc]
issuer = "https://id.example/realm"
client_id = "fronde"

[oidc.subjects]
"subject-42" = "alice"
"#,
        directory.join("data").display().to_string()
    )
}

#[tokio::test]
async fn oidc_is_optional_and_password_recovery_needs_no_provider() {
    let local = start().await;
    let sign_in = "/central/sign-in";
    let oidc = "/central/oidc/start";
    let callback = "/central/oidc/callback";
    let page = local.get(DOMAIN, sign_in, None).await.text().await.unwrap();
    assert!(!page.contains(oidc));
    assert_eq!(local.post(DOMAIN, oidc, "", None).await.status(), 404);
    assert_eq!(local.get(DOMAIN, callback, None).await.status(), 404);

    let directory = tempfile::tempdir().unwrap();
    let config: fronde_central::config::Config =
        toml::from_str(&with_oidc(directory.path())).unwrap();
    let db = fronde_central::open(&config.data.dir).await.unwrap();
    let password = people::add(&db, "alice").await.unwrap();
    let (address, _) = fronde_central::start(config).await.unwrap();
    let central = Central {
        address,
        db,
        _directory: directory,
    };
    let page = central
        .get(DOMAIN, sign_in, None)
        .await
        .text()
        .await
        .unwrap();
    assert!(page.contains(oidc));
    assert!(page.contains("autocomplete=\"current-password\""));
    let session = central.sign_in("alice", &password).await;
    assert_eq!(
        central
            .get(DOMAIN, "/central/", Some(&session))
            .await
            .status(),
        200
    );
    let id = central.paired("alice").await;
    assert_eq!(
        central.get(&node_host(&id), callback, None).await.status(),
        404
    );
    assert_eq!(
        central.post(&node_host(&id), oidc, "", None).await.status(),
        404
    );
    assert_eq!(
        central
            .post("central.example:8443", oidc, "", None)
            .await
            .status(),
        403
    );
    assert_eq!(
        central
            .send(Request {
                host: DOMAIN,
                method: Method::POST,
                path: oidc,
                origin: Some("https://other.example"),
                cookie: None,
                headers: &[("x-forwarded-host", "other.example")],
                body: "",
            })
            .await
            .status(),
        403
    );
}

#[tokio::test]
async fn oidc_requires_https_isolation_and_explicit_subjects() {
    let directory = tempfile::tempdir().unwrap();
    let text = with_oidc(directory.path());
    for (from, to) in [
        ("node_domain = \"central.example\"", ""),
        ("secure_cookie = true", "secure_cookie = false"),
        ("https://id.example/realm", "http://id.example/realm"),
        ("https://id.example/realm", "https://central.example"),
        (
            "https://id.example/realm",
            "https://central.example:7443/realm",
        ),
        ("https://id.example/realm", "https://central.example./other"),
        (
            "https://id.example/realm",
            "https://7f6c3b1a-52a4-4d0e-9a51-0c2b8f3d6e11.central.example:8443/issuer",
        ),
        ("https://id.example/realm", "https://id.example/realm?foo"),
        (
            "https://id.example/realm",
            "https://id.example/realm#fragment",
        ),
        ("https://id.example/realm", "https://user@id.example"),
        ("client_id = \"fronde\"", "client_id = \"\""),
        ("\"subject-42\" = \"alice\"", ""),
        ("\"subject-42\"", "\"\""),
        ("\"alice\"", "\"Invalid name\""),
    ] {
        let config = toml::from_str(&text.replace(from, to)).unwrap();
        assert!(
            fronde_central::start(config).await.is_err(),
            "{from} -> {to}"
        );
    }
    for key in ["client_secret", "redirect_uri", "allow_sign_up"] {
        let invalid = text.replace("[oidc]", &format!("[oidc]\n{key} = \"never\""));
        assert!(toml::from_str::<fronde_central::config::Config>(&invalid).is_err());
    }
}

#[test]
fn the_configuration_error_never_shows_a_pasted_secret() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("central.toml");
    let text =
        with_oidc(dir.path()).replace("[oidc]", "[oidc]\nclient_secret = \"do-not-log-this\"");
    std::fs::write(&path, text).unwrap();
    let error = fronde_central::config::load(&path).unwrap_err();
    assert!(!format!("{error:#}").contains("do-not-log-this"));
}
