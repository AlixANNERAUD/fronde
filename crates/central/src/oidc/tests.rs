//! A real HTTPS issuer and signed ID tokens, with fresh test keys and only loopback sockets.

use super::*;
use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der};
use aws_lc_rs::rsa::{KeyPair, KeySize};
use aws_lc_rs::signature::KeyPair as _;
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use chrono::Utc;
use openid::biscuit::jwa::SignatureAlgorithm;
use openid::biscuit::jws::{RegisteredHeader, Secret};
use reqwest::header::{CACHE_CONTROL, COOKIE, HOST, LOCATION, ORIGIN, REFERRER_POLICY, SET_COOKIE};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio_rustls::{TlsAcceptor, rustls, server::TlsStream};

const DOMAIN: &str = "central.example:7443";
const START: &str = "/central/oidc/start";
const BINDING: &str = "__Host-fronde_oidc";
const REDIRECT: &str = "https://central.example:7443/central/oidc/callback";

type FormData = BTreeMap<String, String>;

struct Https(TcpListener, TlsAcceptor);

impl axum::serve::Listener for Https {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (stream, address) = self.0.accept().await.unwrap();
        (self.1.accept(stream).await.unwrap(), address)
    }

    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.0.local_addr()
    }
}

struct Issuer {
    url: String,
    metadata: Mutex<Value>,
    jwks: Mutex<Value>,
    answer: Mutex<Value>,
    requests: Mutex<Vec<FormData>>,
    pause: Mutex<Option<Arc<Exchange>>>,
    key: Secret,
}

#[derive(Default)]
struct Exchange {
    received: Notify,
    resume: Notify,
}

#[derive(Serialize, Deserialize)]
struct Payload(Value);
impl openid::CompactJson for Payload {}

fn key() -> (Secret, Value) {
    let pair = KeyPair::generate(KeySize::Rsa2048).unwrap();
    let der: Pkcs8V1Der<'_> = pair.as_der().unwrap();
    let key = ring::signature::RsaKeyPair::from_pkcs8(der.as_ref()).unwrap();
    let public = pair.public_key();
    let jwk = json!({
        "kid": "id-signing", "kty": "RSA", "alg": "RS256", "use": "sig",
        "n": B64.encode(public.modulus().big_endian_without_leading_zero()),
        "e": B64.encode(public.exponent().big_endian_without_leading_zero()),
    });
    (Secret::RsaKeyPair(Arc::new(key)), jwk)
}

impl Issuer {
    async fn serve() -> (Arc<Self>, reqwest::Client) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("https://{}/realm", listener.local_addr().unwrap());
        let keys = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
        let client = http_client()
            .no_proxy()
            .tls_certs_only([reqwest::Certificate::from_der(keys.cert.der()).unwrap()])
            .build()
            .unwrap();
        let tls = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![keys.cert.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(keys.signing_key.serialize_der()).into(),
        )
        .unwrap();
        let (key, jwk) = key();
        let issuer = Arc::new(Self {
            metadata: Mutex::new(json!({
                "issuer": url,
                "authorization_endpoint": format!("{url}/authorize"),
                "token_endpoint": format!("{url}/token"),
                "jwks_uri": format!("{url}/keys"),
                "response_types_supported": ["code"],
                "subject_types_supported": ["public"],
                "id_token_signing_alg_values_supported": ["RS256"],
                "token_endpoint_auth_methods_supported": ["none"],
                "code_challenge_methods_supported": ["S256"],
                "authorization_response_iss_parameter_supported": true,
            })),
            url,
            key,
            jwks: Mutex::new(json!({"keys": [jwk]})),
            answer: Mutex::new(Value::Null),
            requests: Mutex::default(),
            pause: Mutex::default(),
        });
        let app = Router::new()
            .route(
                "/realm/.well-known/openid-configuration",
                get(async |State(s): State<Arc<Self>>| Json(s.metadata.lock().unwrap().clone())),
            )
            .route(
                "/realm/redirect",
                get(async || Redirect::temporary("/realm/keys")),
            )
            .route("/realm/huge", get(async || Json("x".repeat(300 * 1024))))
            .route(
                "/realm/keys",
                get(async |State(s): State<Arc<Self>>| Json(s.jwks.lock().unwrap().clone())),
            )
            .route(
                "/realm/token",
                post(
                    async |State(s): State<Arc<Self>>,
                           headers: HeaderMap,
                           Form(form): Form<FormData>| {
                        assert!(!headers.contains_key(header::AUTHORIZATION));
                        assert!(!headers.contains_key(COOKIE));
                        s.requests.lock().unwrap().push(form);
                        let pause = s.pause.lock().unwrap().take();
                        if let Some(exchange) = pause {
                            exchange.received.notify_one();
                            exchange.resume.notified().await;
                        }
                        Json(s.answer.lock().unwrap().clone())
                    },
                ),
            )
            .with_state(issuer.clone());
        tokio::spawn(async move {
            axum::serve(Https(listener, TlsAcceptor::from(Arc::new(tls))), app)
                .await
                .unwrap();
        });
        (issuer, client)
    }

    fn claims(&self, nonce: &str) -> Value {
        let now = Utc::now().timestamp();
        json!({
            "iss": self.url, "aud": "fronde", "sub": "subject-42", "iat": now,
            "exp": now+90, "nonce": nonce, "email": "alice@example.test",
            "email_verified": true, "roles": ["admin"]
        })
    }

    fn issue(&self, claims: Value, signing: &Secret) {
        let header = RegisteredHeader {
            algorithm: SignatureAlgorithm::RS256,
            key_id: Some("id-signing".to_owned()),
            ..Default::default()
        };
        let jwt = openid::IdToken::new_decoded(header.into(), Payload(claims))
            .encode(signing)
            .unwrap()
            .unwrap_encoded()
            .encode();
        *self.answer.lock().unwrap() = json!({
            "id_token": jwt, "access_token": "private-access", "refresh_token": "private-refresh",
            "token_type": "Bearer", "expires_in": 90
        });
    }
}

struct Fixture {
    issuer: Arc<Issuer>,
    central: Arc<Central>,
    browser: reqwest::Client,
    address: SocketAddr,
    _dir: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        let (issuer, http) = Issuer::serve().await;
        let config = toml::from_str(&format!(
            r#"
            issuer = "{}"
            client_id = "fronde"
            public_port = 7443
            trusted_audiences = ["project-42"]
            [subjects]
            "subject-42" = "alice"
            "subject-43" = "missing"
        "#,
            issuer.url
        ))
        .unwrap();
        let mut oidc = Oidc::new(config, Some("central.example")).unwrap();
        oidc.http = http;
        let dir = tempfile::tempdir().unwrap();
        let db = crate::open(dir.path()).await.unwrap();
        let mut central = Central::new(db, true).with_node_domain("central.example".into());
        central.oidc = Some(oidc);
        let central = Arc::new(central);
        let app = web::router(central.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let browser = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        Self {
            issuer,
            central,
            browser,
            address,
            _dir: dir,
        }
    }

    async fn start(&self) -> reqwest::Response {
        self.browser
            .post(format!("http://{}{START}", self.address))
            .header(HOST, DOMAIN)
            .header(ORIGIN, format!("https://{DOMAIN}"))
            .header("x-forwarded-host", "misdirected.example")
            .send()
            .await
            .unwrap()
    }

    async fn begin(&self) -> (String, FormData) {
        let response = self.start().await;
        self.authorization(&response)
    }

    fn authorization(&self, response: &reqwest::Response) -> (String, FormData) {
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        let location = response.headers()[LOCATION].to_str().unwrap();
        assert!(
            location.starts_with(&format!("{}/authorize?", self.issuer.url)),
            "{location}"
        );
        let url = Url::parse(location).unwrap();
        let fields: FormData = url.query_pairs().into_owned().collect();
        assert_eq!(fields["response_type"], "code");
        assert_eq!(fields["scope"], "openid");
        assert_eq!(fields["client_id"], "fronde");
        assert_eq!(fields["code_challenge_method"], "S256");
        assert_eq!(fields["redirect_uri"], REDIRECT);
        assert!(fields["state"].len() >= 26 && fields["nonce"].len() >= 26);
        assert_ne!(fields["state"], fields["nonce"]);
        assert!(!fields.contains_key("code_verifier"));
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
        let cookie = cookie(response, BINDING).unwrap();
        for attr in [
            "HttpOnly",
            "SameSite=Lax",
            "Secure",
            "Path=/",
            "Max-Age=300",
        ] {
            assert!(cookie.contains(attr), "{attr}");
        }
        assert!(!cookie.contains("Domain="));
        let pair = cookie.split(';').next().unwrap();
        assert!(!location.contains(pair.split_once('=').unwrap().1));
        (pair.into(), fields)
    }

    async fn finish(&self, binding: &str, query: &str) -> reqwest::Response {
        let response = self
            .browser
            .get(format!("http://{}{CALLBACK}?{query}", self.address))
            .header(HOST, DOMAIN)
            .header(COOKIE, binding)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()[REFERRER_POLICY], "no-referrer");
        let headers = format!("{:?}", response.headers());
        for hidden in ["private-", "secret-code", "provider-text", "subject-42"] {
            assert!(!headers.contains(hidden));
        }
        response
    }

    async fn during_exchange<T>(
        &self,
        binding: &str,
        query: &str,
        action: impl Future<Output = T>,
    ) -> (reqwest::Response, T) {
        let pause = Arc::new(Exchange::default());
        *self.issuer.pause.lock().unwrap() = Some(pause.clone());
        tokio::join!(self.finish(binding, query), async {
            tokio::time::timeout(Duration::from_secs(5), pause.received.notified())
                .await
                .expect("the code exchange never started");
            let result = action.await;
            pause.resume.notify_one();
            result
        })
    }

    async fn post(&self, path: &str, binding: &str, password: &str) -> reqwest::Response {
        self.browser
            .post(format!("http://{}{path}", self.address))
            .header(HOST, DOMAIN)
            .header(ORIGIN, format!("https://{DOMAIN}"))
            .header(COOKIE, binding)
            .form(&[("name", "alice"), ("password", password)])
            .send()
            .await
            .unwrap()
    }

    fn query(&self, fields: &FormData) -> String {
        format!(
            "state={}&code=secret-code&iss={}",
            fields["state"], self.issuer.url
        )
    }
}

fn cookie<'a>(response: &'a reqwest::Response, name: &str) -> Option<&'a str> {
    response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with(&format!("{name}=")))
}

fn refused(response: &reqwest::Response) {
    assert_eq!(response.headers()[LOCATION], "/central/sign-in?error=3");
    assert!(cookie(response, web::HOST_COOKIE).is_none());
}

fn stale(response: &reqwest::Response) {
    refused(response);
    assert!(!response.headers().contains_key(SET_COOKIE));
}

#[tokio::test]
async fn signed_identity_gets_only_the_existing_central_session_once() {
    let f = Fixture::new().await;
    people::add(&f.central.db, "alice").await.unwrap();
    let (binding, fields) = f.begin().await;
    // Providers such as ZITADEL can include an explicitly trusted project audience.
    let mut claims = f.issuer.claims(&fields["nonce"]);
    claims["aud"] = json!(["fronde", "project-42"]);
    claims["azp"] = json!("fronde");
    f.issuer.issue(claims, &f.issuer.key);
    let response = f.finish(&binding, &f.query(&fields)).await;
    assert_eq!(response.headers()[LOCATION], "/central/");
    assert!(cookie(&response, BINDING).unwrap().contains("Max-Age=0"));
    let person = people::find(&f.central.db, "alice").await.unwrap().unwrap();
    assert_eq!(
        cookie(&response, web::HOST_COOKIE).unwrap(),
        f.central.sign_in_cookie(&person)
    );
    let login = cookie(&response, web::HOST_COOKIE)
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let home = f
        .browser
        .get(format!("http://{}/central/", f.address))
        .header(HOST, DOMAIN)
        .header(COOKIE, login)
        .send()
        .await
        .unwrap();
    assert!(home.text().await.unwrap().contains("Bonjour alice"));
    stale(&f.finish(&binding, &f.query(&fields)).await);
    let requests = f.issuer.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let sent = &requests[0];
    assert_eq!(sent["grant_type"], "authorization_code");
    assert_eq!(sent["code"], "secret-code");
    assert_eq!(sent["redirect_uri"], REDIRECT);
    assert_eq!(sent["client_id"], "fronde");
    assert_eq!(sent.len(), 5);
    assert_eq!(
        B64.encode(Sha256::digest(sent["code_verifier"].as_bytes())),
        fields["code_challenge"]
    );
}

#[tokio::test]
async fn browser_state_issuer_and_failures_are_checked_before_exchange() {
    let f = Fixture::new().await;
    let (binding, fields) = f.begin().await;
    let query = f.query(&fields);
    stale(&f.finish("", &query).await);
    stale(&f.finish(&format!("{binding}; {binding}"), &query).await);
    stale(
        &f.finish(&binding, &format!("{query}&state=duplicate"))
            .await,
    );
    stale(&f.finish(&binding, "state=invalid&code=secret-code").await);
    for invalid in [
        "state=STATE&code=secret-code&iss=https://another.example",
        "state=STATE&code=secret-code",
        "state=STATE&error=access_denied&error_description=provider-text",
        "state=STATE&code=secret-code&error=provider-text",
    ] {
        let (binding, fields) = f.begin().await;
        let denied = f
            .finish(&binding, &invalid.replace("STATE", &fields["state"]))
            .await;
        refused(&denied);
        assert!(cookie(&denied, BINDING).unwrap().contains("Max-Age=0"));
        stale(&f.finish(&binding, &f.query(&fields)).await);
    }
    for invalid in [
        "error=provider-text",
        "id_token=private-token",
        "access_token=private-token",
        "code=duplicate",
        "iss=duplicate",
    ] {
        let (binding, fields) = f.begin().await;
        refused(
            &f.finish(&binding, &format!("{}&{invalid}", f.query(&fields)))
                .await,
        );
    }
    assert!(f.issuer.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn bad_tokens_and_uninvited_identities_never_open_an_account() {
    let f = Fixture::new().await;
    people::add(&f.central.db, "alice").await.unwrap();
    let (other, _) = key();
    for (field, value) in [
        ("iss", json!("https://another.example")),
        ("iss", json!(format!("{}/.", f.issuer.url))),
        ("sub", json!("alice")),
        ("sub", json!("subject-43")),
        ("sub", json!("SUBJECT-42")),
        ("nonce", json!("wrong")),
        ("nonce", Value::Null),
        ("aud", json!("untrusted")),
        ("aud", json!(["fronde", "another"])),
        ("aud", json!(["fronde", "project-42"])),
        ("extra", json!(["fronde", "another"])),
        ("azp", json!("another")),
        ("exp", json!(0)),
        ("iat", json!(Utc::now().timestamp() + 3600)),
        ("nbf", json!(Utc::now().timestamp() + 3600)),
        ("signature", Value::Null),
    ] {
        let (binding, fields) = f.begin().await;
        let mut claims = f.issuer.claims(&fields["nonce"]);
        if field == "extra" {
            claims["aud"] = value;
            claims["azp"] = json!("fronde");
        } else {
            claims[field] = value;
        }
        let signing = if field == "signature" {
            &other
        } else {
            &f.issuer.key
        };
        f.issuer.issue(claims, signing);
        let result = f.finish(&binding, &f.query(&fields)).await;
        assert!(cookie(&result, web::HOST_COOKIE).is_none(), "{field}");
        refused(&result);
    }
    assert_eq!(people::list(&f.central.db).await.unwrap(), ["alice"]);
}

#[tokio::test]
async fn only_a_complete_bearer_response_can_sign_someone_in() {
    let f = Fixture::new().await;
    people::add(&f.central.db, "alice").await.unwrap();
    for (field, invalid) in [
        ("access_token", None),
        ("access_token", Some(json!(""))),
        ("access_token", Some(json!(" "))),
        ("access_token", Some(json!(42))),
        ("token_type", None),
        ("token_type", Some(json!("Basic"))),
    ] {
        let (binding, fields) = f.begin().await;
        f.issuer
            .issue(f.issuer.claims(&fields["nonce"]), &f.issuer.key);
        {
            let mut answer = f.issuer.answer.lock().unwrap();
            if let Some(value) = invalid {
                answer[field] = value;
            } else {
                answer.as_object_mut().unwrap().remove(field);
            }
        }
        refused(&f.finish(&binding, &f.query(&fields)).await);
    }
    let (binding, fields) = f.begin().await;
    f.issuer
        .issue(f.issuer.claims(&fields["nonce"]), &f.issuer.key);
    f.issuer.answer.lock().unwrap()["token_type"] = json!("bearer");
    let accepted = f.finish(&binding, &f.query(&fields)).await;
    assert!(cookie(&accepted, web::HOST_COOKIE).is_some());
}

#[tokio::test]
async fn discovery_never_trusts_another_issuer_or_sends_the_browser_elsewhere() {
    let f = Fixture::new().await;
    for (field, invalid) in [
        ("issuer", json!(format!("{}/.", f.issuer.url))),
        (
            "authorization_endpoint",
            json!("https://elsewhere.example/start"),
        ),
        ("token_endpoint", json!("https://elsewhere.example/token")),
        ("jwks_uri", json!("https://elsewhere.example/keys")),
        ("jwks_uri", json!(f.issuer.url.replace("https:", "http:"))),
        ("code_challenge_methods_supported", json!(["plain"])),
        ("response_modes_supported", json!(["form_post"])),
        ("grant_types_supported", json!(["implicit"])),
        ("id_token_signing_alg_values_supported", json!(["HS256"])),
    ] {
        let original = f.issuer.metadata.lock().unwrap().clone();
        f.issuer.metadata.lock().unwrap()[field] = invalid;
        refused(&f.start().await);
        *f.issuer.metadata.lock().unwrap() = original;
    }
    f.begin().await;
    assert!(f.issuer.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn stale_attempts_are_bounded_and_never_reach_the_provider() {
    let f = Fixture::new().await;
    let oidc = f.central.oidc.as_ref().unwrap();
    let (binding, fields) = f.begin().await;
    oidc.pending.lock().await.front_mut().unwrap().created -= LIFETIME;
    refused(&f.finish(&binding, &f.query(&fields)).await);

    let (binding, fields) = f.begin().await;
    for _ in 0..CAPACITY {
        oidc.begin().await.unwrap();
    }
    assert_eq!(oidc.pending.lock().await.len(), CAPACITY);
    refused(&f.finish(&binding, &f.query(&fields)).await);
    assert!(f.issuer.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn signing_out_or_using_a_password_cancels_the_browser_attempt() {
    let f = Fixture::new().await;
    let password = people::add(&f.central.db, "alice").await.unwrap();
    for path in ["/central/sign-out", "/central/sign-in"] {
        let (binding, fields) = f.begin().await;
        f.issuer
            .issue(f.issuer.claims(&fields["nonce"]), &f.issuer.key);
        let response = f.post(path, &binding, &password).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        stale(&f.finish(&binding, &f.query(&fields)).await);
    }
    assert!(f.issuer.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn no_late_session_after_logout_password_or_a_new_start() {
    let f = Fixture::new().await;
    let password = people::add(&f.central.db, "alice").await.unwrap();
    for (path, valid) in [
        ("/central/sign-out", true),
        ("/central/sign-in", true),
        (START, true),
        (START, false),
    ] {
        let (binding, fields) = f.begin().await;
        let nonce = if valid { &fields["nonce"] } else { "wrong" };
        f.issuer.issue(f.issuer.claims(nonce), &f.issuer.key);
        let query = f.query(&fields);
        let (late, newer) = f
            .during_exchange(&binding, &query, f.post(path, &binding, &password))
            .await;
        assert_eq!(newer.status(), StatusCode::SEE_OTHER);
        stale(&late);
        if path == START {
            let (new_binding, new_fields) = f.authorization(&newer);
            // An old tab gets the new cookie, but still carries the old state.
            stale(&f.finish(&new_binding, &query).await);
            f.issuer
                .issue(f.issuer.claims(&new_fields["nonce"]), &f.issuer.key);
            let accepted = f.finish(&new_binding, &f.query(&new_fields)).await;
            assert!(cookie(&accepted, web::HOST_COOKIE).is_some());
        } else {
            let cookie = cookie(&newer, web::HOST_COOKIE).unwrap();
            assert_eq!(cookie.contains("Max-Age=0"), path == "/central/sign-out");
        }
    }
}

#[tokio::test]
async fn a_concurrent_callback_cannot_exchange_or_clear_the_first_one() {
    let f = Fixture::new().await;
    people::add(&f.central.db, "alice").await.unwrap();
    let (binding, fields) = f.begin().await;
    f.issuer
        .issue(f.issuer.claims(&fields["nonce"]), &f.issuer.key);
    let query = f.query(&fields);
    let (first, duplicate) = f
        .during_exchange(&binding, &query, f.finish(&binding, &query))
        .await;
    stale(&duplicate);
    assert!(cookie(&first, web::HOST_COOKIE).is_some());
    stale(&f.finish(&binding, &query).await);
    assert_eq!(f.issuer.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_attempt_must_still_be_current_when_the_exchange_finishes() {
    let f = Fixture::new().await;
    people::add(&f.central.db, "alice").await.unwrap();
    let (binding, fields) = f.begin().await;
    f.issuer
        .issue(f.issuer.claims(&fields["nonce"]), &f.issuer.key);
    let (expired, ()) = f
        .during_exchange(&binding, &f.query(&fields), async {
            let oidc = f.central.oidc.as_ref().unwrap();
            oidc.pending.lock().await.front_mut().unwrap().created -= LIFETIME;
        })
        .await;
    stale(&expired);
}

#[tokio::test]
async fn an_attempt_is_bound_to_one_browser_even_before_a_failed_exchange() {
    let f = Fixture::new().await;
    let (first, fields) = f.begin().await;
    let (second, next) = f.begin().await;
    assert_ne!(first, second);
    for key in ["state", "nonce", "code_challenge"] {
        assert_ne!(fields[key], next[key]);
    }
    stale(&f.finish(&second, &f.query(&fields)).await);
    stale(&f.finish(&first, &f.query(&next)).await);
    assert!(f.issuer.requests.lock().unwrap().is_empty());
    *f.issuer.answer.lock().unwrap() =
        json!({"error": "provider-text", "access_token":"private-access"});
    refused(&f.finish(&first, &f.query(&fields)).await);
    refused(&f.finish(&first, &f.query(&fields)).await);
    assert_eq!(f.issuer.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn refuse_ambiguous_or_non_signing_keys_then_accept_a_rotation() {
    let f = Fixture::new().await;
    people::add(&f.central.db, "alice").await.unwrap();
    f.issuer.metadata.lock().unwrap()["authorization_response_iss_parameter_supported"] =
        json!(false);
    let initial = f.issuer.jwks.lock().unwrap()["keys"][0].clone();
    for keys in [
        json!([initial, initial]),
        json!([{ "use": "enc", "kid": "id-signing", "kty": "RSA", "alg": "RS256",
            "n": initial["n"], "e": initial["e"] }]),
        json!([]),
    ] {
        *f.issuer.jwks.lock().unwrap() = json!({"keys": keys});
        let (binding, fields) = f.begin().await;
        f.issuer
            .issue(f.issuer.claims(&fields["nonce"]), &f.issuer.key);
        refused(&f.finish(&binding, &f.query(&fields)).await);
    }
    let (new_key, jwk) = key();
    *f.issuer.jwks.lock().unwrap() = json!({"keys": [jwk]});
    let (binding, fields) = f.begin().await;
    f.issuer.issue(f.issuer.claims(&fields["nonce"]), &new_key);
    let query = format!("state={}&code=secret-code", fields["state"]);
    let response = f.finish(&binding, &query).await;
    assert!(cookie(&response, web::HOST_COOKIE).is_some());
}

#[tokio::test]
async fn idp_redirects_and_oversized_documents_are_not_accepted() {
    let f = Fixture::new().await;
    let base = f.issuer.url.clone();
    // The test provider uses valid destinations on its own origin. Even these must not
    // be followed, especially on the code exchange.
    for path in ["redirect", "huge"] {
        let response = super::provider::document(
            f.central
                .oidc
                .as_ref()
                .unwrap()
                .http
                .get(format!("{base}/{path}")),
        )
        .await;
        assert!(response.is_none());
    }
}
