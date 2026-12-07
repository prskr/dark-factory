//! The OAuth mode of the fake MCP server (`mcp-oauth-servers`, design D11): an MCP server at
//! `/mcp/oauth-<name>` with its own authorization server on the same host. Every URL it names is
//! built from the `Host` header of the request, so the control plane and the e2e browser, which both
//! reach the fake as `fake-mcp.fake-upstream.svc:8081`, follow links that work for them.
//!
//! It implements what Dark Factory uses: the `401` challenge, protected resource and authorization
//! server metadata (with RFC 9207 `iss`; the servers `oauth-noiss-*` use a second authorization
//! server under `/noiss` without it), RFC 7591 registration, authorization code with PKCE
//! (`S256`), refresh tokens that rotate, `client_credentials` with HTTP Basic, and
//! `POST /revoke-all`, which invalidates every access token (the refresh tokens stay valid).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hyper::{Method, StatusCode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::form_urlencoded;

/// The prefix of the MCP paths served in OAuth mode.
pub(super) const MCP_PREFIX: &str = "/mcp/oauth-";
/// The servers whose names start with `oauth-noiss-` name an authorization server under this path
/// that sends no `iss` (RFC 9207), like Kaneo's: no metadata field, no `iss` in the redirect.
const NO_ISS_SERVER: &str = "/noiss";
const NO_ISS_MCP_PREFIX: &str = "/mcp/oauth-noiss-";
/// The client the `client_credentials` grant accepts, with its secret (`df_e2e::data` has the
/// same values for the Secret the credential references).
const CLIENT_CREDENTIALS_ID: &str = "dark-factory-e2e";
const CLIENT_CREDENTIALS_SECRET: &str = "e2e-oauth-client-secret";
/// Lifetime of an access token of the authorization code grant.
const ACCESS_LIFETIME: Duration = Duration::from_secs(3600);
/// Lifetime of a `client_credentials` token.
const CLIENT_CREDENTIALS_LIFETIME: Duration = Duration::from_secs(300);

/// What the fake needs of a request.
pub(super) struct Req<'a> {
    pub method: &'a Method,
    pub path: &'a str,
    pub query: &'a str,
    pub host: &'a str,
    pub authorization: Option<&'a str>,
    pub body: &'a [u8],
}

/// What the fake answers.
pub(super) struct Reply {
    pub status: StatusCode,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

impl Reply {
    fn json(status: StatusCode, value: &Value) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: value.to_string(),
        }
    }

    fn error(status: StatusCode, code: &str) -> Self {
        Self::json(status, &json!({ "error": code }))
    }
}

struct Code {
    client_id: String,
    redirect_uri: String,
    challenge: String,
    resource: String,
}

#[derive(Default)]
struct State {
    counter: u64,
    clients: Vec<String>,
    codes: HashMap<String, Code>,
    access: HashMap<String, Instant>,
    /// Refresh token → the resource it was issued for.
    refresh: HashMap<String, String>,
}

impl State {
    fn next(&mut self, kind: &str) -> String {
        self.counter += 1;
        format!("fake-{kind}-{}", self.counter)
    }
}

/// The state of the fake authorization server, shared by every connection.
#[derive(Default)]
pub(super) struct OAuth {
    state: Mutex<State>,
}

/// Whether `path` belongs to the OAuth mode.
pub(super) fn handles(path: &str) -> bool {
    path.starts_with(MCP_PREFIX)
        || path.starts_with("/.well-known/")
        || path.starts_with("/noiss/")
        || matches!(path, "/authorize" | "/token" | "/register" | "/revoke-all")
}

/// The authorization server metadata of the server at `issuer`; `iss` says whether it announces
/// RFC 9207.
fn server_metadata(issuer: &str, iss: bool) -> Value {
    let mut metadata = json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "registration_endpoint": format!("{issuer}/register"),
        "response_types_supported": ["code"],
        "code_challenge_methods_supported": ["S256"],
        "grant_types_supported": ["authorization_code", "refresh_token", "client_credentials"],
        "token_endpoint_auth_methods_supported": ["none", "client_secret_basic"],
    });
    if iss && let Some(fields) = metadata.as_object_mut() {
        fields.insert(
            "authorization_response_iss_parameter_supported".into(),
            true.into(),
        );
    }
    metadata
}

impl OAuth {
    pub(super) fn handle(&self, request: &Req<'_>) -> Reply {
        let base = format!("http://{}", request.host);
        let path = request.path;
        match (request.method.as_str(), path) {
            ("POST", p) if p.starts_with(MCP_PREFIX) => self.mcp(request, &base),
            ("GET", p) if p.starts_with("/.well-known/oauth-protected-resource/") => {
                let resource_path = &p["/.well-known/oauth-protected-resource".len()..];
                let server = if resource_path.starts_with(NO_ISS_MCP_PREFIX) {
                    format!("{base}{NO_ISS_SERVER}")
                } else {
                    base.clone()
                };
                Reply::json(
                    StatusCode::OK,
                    &json!({
                        "resource": format!("{base}{resource_path}"),
                        "authorization_servers": [server],
                        "scopes_supported": ["read"],
                    }),
                )
            }
            ("GET", "/.well-known/oauth-authorization-server") => {
                Reply::json(StatusCode::OK, &server_metadata(&base, true))
            }
            ("GET", "/.well-known/oauth-authorization-server/noiss") => Reply::json(
                StatusCode::OK,
                &server_metadata(&format!("{base}{NO_ISS_SERVER}"), false),
            ),
            ("POST", "/register" | "/noiss/register") => self.register(request.body),
            ("GET", "/authorize") => self.authorize(request.query, Some(&base)),
            ("GET", "/noiss/authorize") => self.authorize(request.query, None),
            ("POST", "/token" | "/noiss/token") => self.token(request),
            ("POST", "/revoke-all") => {
                self.state.lock().expect("lock").access.clear();
                Reply::json(StatusCode::OK, &json!({ "revoked": true }))
            }
            _ => Reply::error(StatusCode::NOT_FOUND, "not_found"),
        }
    }

    fn mcp(&self, request: &Req<'_>, base: &str) -> Reply {
        let token = request
            .authorization
            .and_then(|value| value.strip_prefix("Bearer "))
            .map(str::to_owned);
        let valid = token.as_ref().is_some_and(|token| {
            self.state
                .lock()
                .expect("lock")
                .access
                .get(token)
                .is_some_and(|expires| *expires > Instant::now())
        });
        let Some(token) = token.filter(|_| valid) else {
            let challenge = format!(
                "Bearer realm=\"OAuth\", resource_metadata=\"{base}/.well-known/oauth-protected-resource{}\"",
                request.path
            );
            return Reply {
                status: StatusCode::UNAUTHORIZED,
                headers: vec![("www-authenticate", challenge)],
                body: String::new(),
            };
        };
        let message: Value = serde_json::from_slice(request.body).unwrap_or(Value::Null);
        match super::reply(request.path, &token, &message) {
            Some(value) => Reply::json(StatusCode::OK, &value),
            None => Reply {
                status: StatusCode::ACCEPTED,
                headers: Vec::new(),
                body: String::new(),
            },
        }
    }

    fn register(&self, body: &[u8]) -> Reply {
        let request: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        let mut state = self.state.lock().expect("lock");
        let client_id = state.next("client");
        state.clients.push(client_id.clone());
        Reply::json(
            StatusCode::CREATED,
            &json!({
                "client_id": client_id,
                "redirect_uris": request.get("redirect_uris").cloned().unwrap_or(Value::Null),
                "token_endpoint_auth_method": "none",
                "grant_types": ["authorization_code", "refresh_token"],
            }),
        )
    }

    /// Approves at once: redirects to `redirect_uri` with a code, the `state` and, for a server
    /// that announces RFC 9207, `iss` (the issuer `iss`).
    fn authorize(&self, query: &str, iss: Option<&str>) -> Reply {
        let params: HashMap<String, String> = form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        let (Some(client_id), Some(redirect_uri), Some(challenge)) = (
            params.get("client_id"),
            params.get("redirect_uri"),
            params.get("code_challenge"),
        ) else {
            return Reply::error(StatusCode::BAD_REQUEST, "invalid_request");
        };
        if params.get("code_challenge_method").map(String::as_str) != Some("S256") {
            return Reply::error(StatusCode::BAD_REQUEST, "invalid_request");
        }
        let mut state = self.state.lock().expect("lock");
        if !state.clients.contains(client_id) {
            return Reply::error(StatusCode::BAD_REQUEST, "invalid_client");
        }
        let code = state.next("code");
        state.codes.insert(
            code.clone(),
            Code {
                client_id: client_id.clone(),
                redirect_uri: redirect_uri.clone(),
                challenge: challenge.clone(),
                resource: params.get("resource").cloned().unwrap_or_default(),
            },
        );
        let mut location = form_urlencoded::Serializer::new(String::new());
        location.append_pair("code", &code);
        if let Some(iss) = iss {
            location.append_pair("iss", iss);
        }
        if let Some(state_param) = params.get("state") {
            location.append_pair("state", state_param);
        }
        let separator = if redirect_uri.contains('?') { '&' } else { '?' };
        Reply {
            status: StatusCode::FOUND,
            headers: vec![(
                "location",
                format!("{redirect_uri}{separator}{}", location.finish()),
            )],
            body: String::new(),
        }
    }

    fn token(&self, request: &Req<'_>) -> Reply {
        let params: HashMap<String, String> =
            form_urlencoded::parse(request.body).into_owned().collect();
        match params.get("grant_type").map(String::as_str) {
            Some("authorization_code") => self.exchange(&params),
            Some("refresh_token") => self.refresh(&params),
            Some("client_credentials") => self.client_credentials(request, &params),
            _ => Reply::error(StatusCode::BAD_REQUEST, "unsupported_grant_type"),
        }
    }

    fn exchange(&self, params: &HashMap<String, String>) -> Reply {
        let mut state = self.state.lock().expect("lock");
        let Some(code) = params.get("code").and_then(|code| state.codes.remove(code)) else {
            return Reply::error(StatusCode::BAD_REQUEST, "invalid_grant");
        };
        let verifier = params.get("code_verifier").map_or("", String::as_str);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let valid = challenge == code.challenge
            && params.get("redirect_uri") == Some(&code.redirect_uri)
            && params.get("client_id") == Some(&code.client_id)
            && params.get("resource") == Some(&code.resource);
        if !valid {
            return Reply::error(StatusCode::BAD_REQUEST, "invalid_grant");
        }
        Self::issue(&mut state, &code.resource, true, ACCESS_LIFETIME)
    }

    /// Rotates: the old refresh token stops working.
    fn refresh(&self, params: &HashMap<String, String>) -> Reply {
        let mut state = self.state.lock().expect("lock");
        let Some(resource) = params
            .get("refresh_token")
            .and_then(|token| state.refresh.remove(token))
        else {
            return Reply::error(StatusCode::BAD_REQUEST, "invalid_grant");
        };
        if params.get("resource").is_some_and(|sent| *sent != resource) {
            return Reply::error(StatusCode::BAD_REQUEST, "invalid_target");
        }
        Self::issue(&mut state, &resource, true, ACCESS_LIFETIME)
    }

    fn client_credentials(&self, request: &Req<'_>, params: &HashMap<String, String>) -> Reply {
        let expected = STANDARD.encode(format!(
            "{CLIENT_CREDENTIALS_ID}:{CLIENT_CREDENTIALS_SECRET}"
        ));
        let authenticated = request
            .authorization
            .and_then(|value| value.strip_prefix("Basic "))
            == Some(expected.as_str());
        if !authenticated {
            return Reply::error(StatusCode::UNAUTHORIZED, "invalid_client");
        }
        let Some(resource) = params.get("resource") else {
            return Reply::error(StatusCode::BAD_REQUEST, "invalid_target");
        };
        let mut state = self.state.lock().expect("lock");
        Self::issue(&mut state, resource, false, CLIENT_CREDENTIALS_LIFETIME)
    }

    fn issue(state: &mut State, resource: &str, with_refresh: bool, lifetime: Duration) -> Reply {
        let access = state.next("access");
        state
            .access
            .insert(access.clone(), Instant::now() + lifetime);
        let mut body = json!({
            "access_token": access,
            "token_type": "Bearer",
            "expires_in": lifetime.as_secs(),
        });
        if with_refresh {
            let refresh = state.next("refresh");
            state.refresh.insert(refresh.clone(), resource.to_owned());
            if let Some(object) = body.as_object_mut() {
                object.insert("refresh_token".into(), json!(refresh));
            }
        }
        Reply::json(StatusCode::OK, &body)
    }
}

#[cfg(test)]
mod tests;
