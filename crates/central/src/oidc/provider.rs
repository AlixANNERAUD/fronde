//! Only a configured issuer's HTTPS endpoints. No token, key URL or redirect is trusted
//! merely because it came from an authorization response.

use super::{CALLBACK, LIFETIME, Login, Oidc, https_endpoint};
use chrono::Utc;
use openid::biscuit::jwa::SignatureAlgorithm;
use openid::biscuit::jwk::{AlgorithmParameters, JWKSet, KeyOperations, PublicKeyUse};
use openid::{
    Claims, DiscoveredClient, Empty, IdToken, Options, Pkce, SingleOrMultiple, StandardClaims,
};
use reqwest::{RequestBuilder, StatusCode};
use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::Zeroizing;

pub(super) struct Provider {
    client: DiscoveredClient,
    pub(super) requires_issuer: bool,
}

// Check size while streaming, not after allocating the whole body.
pub(super) async fn document(request: RequestBuilder) -> Option<Zeroizing<Vec<u8>>> {
    const LIMIT: usize = 256 * 1024;
    let mut response = request
        .header("accept", "application/json")
        .send()
        .await
        .ok()?;
    if response.status() != StatusCode::OK {
        return None;
    }
    let mut bytes = Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > LIMIT - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    #[serde(default)]
    authorization_response_iss_parameter_supported: bool,
}

fn supports(values: &[String], required: &str) -> bool {
    values.iter().any(|value| value == required)
}

pub(super) async fn discover(oidc: &Oidc) -> Option<Provider> {
    let issuer = &oidc.config.issuer;
    let location = format!(
        "{}/.well-known/openid-configuration",
        issuer.trim_end_matches('/')
    );
    let bytes = document(oidc.http.get(location)).await?;
    let exact: Discovery = serde_json::from_slice(&bytes).ok()?;
    let config: openid::Config = serde_json::from_slice(&bytes).ok()?;
    let endpoints = [
        &config.authorization_endpoint,
        &config.token_endpoint,
        &config.jwks_uri,
    ];
    if exact.issuer != *issuer
        || !endpoints
            .iter()
            .all(|url| https_endpoint(url) && url.origin() == config.issuer.origin())
        || !supports(&config.response_types_supported, "code")
        || !supports(&config.id_token_signing_alg_values_supported, "RS256")
        || !supports(config.code_challenge_methods_supported.as_deref()?, "S256")
        || config
            .response_modes_supported
            .as_ref()
            .is_some_and(|modes| !supports(modes, "query"))
        || config
            .grant_types_supported
            .as_ref()
            .is_some_and(|grants| !supports(grants, "authorization_code"))
    {
        return None;
    }
    let mut client = DiscoveredClient::new(
        config.into(),
        oidc.config.client_id.clone(),
        None,
        format!("https://{}{CALLBACK}", oidc.authority),
        oidc.http.clone(),
        None,
    );
    // No default verifier shared between browsers. Each attempt creates a fresh one.
    client.disable_pkce();
    Some(Provider {
        client,
        requires_issuer: exact.authorization_response_iss_parameter_supported,
    })
}

#[derive(Deserialize)]
struct TokenResponse {
    id_token: Zeroizing<String>,
    access_token: Zeroizing<String>,
    token_type: String,
    error: Option<String>,
}

// OIDC Core 3.1.3.3 requires both tokens. Discard the access token before fetching keys.
fn id_token(bytes: &[u8]) -> Option<Zeroizing<String>> {
    let response: TokenResponse = serde_json::from_slice(bytes).ok()?;
    if response.error.is_some()
        || !response.token_type.eq_ignore_ascii_case("Bearer")
        || response.access_token.trim().is_empty()
    {
        return None;
    }
    Some(response.id_token)
}

// The library parses issuers as URLs. OIDC requires an exact string match, not URL equivalence.
#[derive(Deserialize, Serialize)]
struct ExactClaims {
    iss: String,
    nbf: Option<i64>,
}
impl openid::CompactJson for ExactClaims {}

impl Provider {
    pub(super) fn authorize(&self, state: &str, nonce: &str) -> Option<(Url, Zeroizing<String>)> {
        let (url, pkce) = self.client.auth_url_with_new_pkce(&Options {
            state: Some(state.to_owned()),
            nonce: Some(nonce.to_owned()),
            ..Default::default()
        });
        let Pkce::S256(pkce) = pkce else {
            return None;
        };
        Some((url, Zeroizing::new(pkce.code_verifier)))
    }

    pub(super) async fn subject(&self, oidc: &Oidc, code: &str, login: &Login) -> Option<String> {
        let provider = self.client.config();
        // openid's request_token sends Basic auth even without a secret. A public client
        // sends its id in the form and no Authorization header.
        let request = oidc.http.post(provider.token_endpoint.clone()).form(&[
            ("grant_type", "authorization_code"),
            ("client_id", oidc.config.client_id.as_str()),
            ("redirect_uri", self.client.redirect_url()?),
            ("code", code),
            ("code_verifier", login.verifier.as_str()),
        ]);
        let token = id_token(&document(request).await?)?;
        // Fetch the issuer's current signing keys for each exchange, including after rotations.
        let bytes = document(oidc.http.get(provider.jwks_uri.clone())).await?;
        let mut keys: JWKSet<Empty> = serde_json::from_slice(&bytes).ok()?;
        keys.keys.retain(|key| {
            matches!(key.algorithm, AlgorithmParameters::RSA(_))
                && matches!(
                    key.common.public_key_use,
                    None | Some(PublicKeyUse::Signature)
                )
                && key
                    .common
                    .key_operations
                    .as_ref()
                    .is_none_or(|ops| ops.contains(&KeyOperations::Verify))
        });
        let jwt = IdToken::<StandardClaims>::new_encoded(&token);
        let verified = jwt
            .decode_with_jwks(&keys, Some(SignatureAlgorithm::RS256))
            .ok()?;
        self.client
            .validate_token(&verified, login.nonce.as_str(), None)
            .ok()?;
        let header = &verified.header().ok()?.registered;
        let claims = verified.payload().ok()?;
        let exact: ExactClaims = jwt.encoded().ok()?.part(1).ok()?;
        let now = Utc::now().timestamp();
        // The JOSE decoder picks the first matching key. Do not accept an ambiguous key id.
        if header.key_id.as_ref()?.is_empty()
            || keys
                .keys
                .iter()
                .filter(|key| key.common.key_id == header.key_id)
                .count()
                != 1
            || header.critical.is_some()
            || header
                .media_type
                .as_ref()
                .is_some_and(|t| !t.eq_ignore_ascii_case("JWT"))
            || exact.iss != oidc.config.issuer
            || exact.nbf.is_some_and(|nbf| nbf > now)
            || claims.iat > now + 30
            || claims.iat < now - LIFETIME.as_secs() as i64 - 30
            || claims.iat >= claims.exp
        {
            return None;
        }
        if let SingleOrMultiple::Multiple(audiences) = &claims.aud
            && audiences.iter().any(|aud| {
                aud != &oidc.config.client_id && !oidc.config.trusted_audiences.contains(aud)
            })
        {
            return None;
        }
        Some(claims.sub().to_owned())
    }
}
