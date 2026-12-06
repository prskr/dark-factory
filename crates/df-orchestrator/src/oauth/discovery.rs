//! MCP OAuth discovery (design D4 steps 1 to 3 and D13): the protected resource metadata of an MCP
//! server (RFC 9728), the authorization server metadata (RFC 8414 and `OpenID` Connect discovery)
//! and the scopes to request.
//!
//! Every request goes through [`Destination`]: no proxy, no redirect, 10 seconds, at most 64 KiB,
//! and for a destination that blocks private addresses a refusal of IP literals and of names that
//! resolve to one. Errors carry fixed texts and the URL that failed, never a response body.

use std::collections::HashMap;

use df_core::mcp::canonical_url;
use df_core::oauth_connect::{
    DiscoverRequest, Discovered, DiscoveryFailure, DiscoveryField, RegisterRequest, Registered,
    SecretAuth,
};
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, WWW_AUTHENTICATE};
use reqwest::{Method, StatusCode, Url};
use serde::Deserialize;
use thiserror::Error;

use crate::outbound::{OutboundClients, refused_host};

/// The largest answer read.
const MAX_BODY_BYTES: usize = 64 * 1024;
/// The MCP protocol version of the unauthenticated probe.
const PROTOCOL_VERSION: &str = "2025-11-25";

/// Where a request may go: the clients and the rules of the credential it is made for.
#[derive(Clone, Copy)]
pub struct Destination<'a> {
    pub clients: &'a OutboundClients,
    /// The credential's "Private network" switch.
    pub private_network: bool,
    /// `network.allowPlainHttp`.
    pub allow_plain_http: bool,
}

/// Why discovery or registration failed. The text is shown at [`DiscoveryError::field`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DiscoveryError {
    #[error("The server answered without authorization; use a token credential or none.")]
    NoOAuthNeeded,
    #[error("The server's metadata names another resource ({0}).")]
    ResourceMismatch(String),
    #[error("{0} answered with a redirect; Dark Factory does not follow redirects.")]
    Redirect(String),
    #[error("The answer of {0} is larger than 64 KiB.")]
    TooLarge(String),
    #[error("{0} did not answer within 10 seconds.")]
    Timeout(String),
    #[error("{0} is on a private address; turn on \"Private network\" to allow it.")]
    Blocked(String),
    #[error("{0} could not be reached.")]
    Unreachable(String),
    #[error("{0} uses plain HTTP; set network.allowPlainHttp to allow it.")]
    PlainHttp(String),
    #[error("No metadata found at {0}.")]
    NotFound(String),
    #[error("The metadata at {url} is not usable: {reason}.")]
    Unusable { url: String, reason: &'static str },
    #[error(
        "The authorization server's metadata names another issuer: expected {expected}, got {got}."
    )]
    WrongIssuer { expected: String, got: String },
    #[error(
        "The authorization server does not support PKCE (S256); Dark Factory can't connect to it."
    )]
    NoPkce,
    #[error(
        "The authorization server does not name itself in its answers (RFC 9207); Dark Factory can't connect to it safely."
    )]
    NoIssuerParameter,
    #[error("The authorization server does not offer client credentials (grant_types_supported).")]
    NoClientCredentials,
    #[error("The authorization server does not offer {0} client authentication.")]
    AuthMethodNotOffered(&'static str),
    #[error("The MCP server does not name this authorization server; it names: {}", .0.join(", "))]
    ServerNotNamed(Vec<String>),
    #[error("The authorization server offers no client registration.")]
    NoRegistrationEndpoint,
    #[error("The client registration at {url} failed (HTTP {status}).")]
    RegistrationFailed { url: String, status: u16 },
}

impl DiscoveryError {
    /// The field this error is about whatever request failed; `None` for a failure of a request
    /// (blocked, plain HTTP, timeout, unreachable, redirect, not found, unusable), which belongs
    /// to the field of the step that made it.
    pub fn field(&self) -> Option<DiscoveryField> {
        match self {
            Self::NoRegistrationEndpoint => Some(DiscoveryField::Client),
            Self::ServerNotNamed(_)
            | Self::WrongIssuer { .. }
            | Self::NoPkce
            | Self::NoIssuerParameter
            | Self::NoClientCredentials
            | Self::AuthMethodNotOffered(_) => Some(DiscoveryField::AuthorizationServer),
            Self::ResourceMismatch(_) | Self::NoOAuthNeeded => Some(DiscoveryField::Url),
            _ => None,
        }
    }

    /// The failure shown at the field of the step `stage` that made the request, unless the
    /// error names its own field.
    pub fn at(self, stage: DiscoveryField) -> DiscoveryFailure {
        DiscoveryFailure {
            field: self.field().unwrap_or(stage),
            message: self.to_string(),
        }
    }
}

/// What the protected resource metadata and the challenge say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceInfo {
    /// The metadata's `resource`, as the server wrote it: sent as the RFC 8707 `resource`.
    pub resource: String,
    pub authorization_servers: Vec<String>,
    /// The `scope` of the `WWW-Authenticate` challenge.
    pub challenge_scope: Option<String>,
    pub scopes_supported: Vec<String>,
}

/// What the authorization server metadata says that Dark Factory uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizationServer {
    /// Exactly as the server wrote it.
    pub issuer: String,
    /// `None` for a client credentials client.
    pub authorization_endpoint: Option<String>,
    pub token_endpoint: String,
    pub registration_endpoint: Option<String>,
}

/// What the authorization server must offer for the client choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// A person signs in: PKCE and RFC 9207 are required.
    SignIn,
    /// A machine client: `client_credentials` and the named client authentication.
    ClientCredentials { auth_method: SecretAuth },
}

/// Step 1: finds and checks the protected resource metadata of the MCP server at `url`.
pub async fn resource(dest: &Destination<'_>, url: &Url) -> Result<ResourceInfo, DiscoveryError> {
    let probe = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": "dark-factory", "version": "0"},
        },
    });
    let answer = fetch(dest, Method::POST, url, Some(&probe)).await?;
    if answer.status.is_success() {
        return Err(DiscoveryError::NoOAuthNeeded);
    }
    let params = if answer.status == StatusCode::UNAUTHORIZED {
        answer
            .headers
            .get_all(WWW_AUTHENTICATE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .map(bearer_params)
            .find(|params| !params.is_empty())
            .unwrap_or_default()
    } else {
        HashMap::new()
    };
    let challenge_scope = params.get("scope").cloned();
    let (document, shown) = match params.get("resource_metadata") {
        Some(metadata) => {
            let metadata = Url::parse(metadata).map_err(|_invalid| DiscoveryError::Unusable {
                url: df_core::mcp::url_without_query(url.as_str()).to_owned(),
                reason: "the resource_metadata of the challenge is not a URL",
            })?;
            let document = get_json::<ResourceDocument>(dest, &metadata).await?;
            (document, metadata.to_string())
        }
        None => well_known_resource(dest, url).await?,
    };
    let document = document.ok_or(DiscoveryError::NotFound(shown))?;
    check_resource(url, document, challenge_scope)
}

/// D13: a person named the authorization server; it must be one the resource lists, exactly as
/// written. Call it before any request to an authorization server.
pub fn check_named(listed: &[String], entered: &str) -> Result<(), DiscoveryError> {
    if listed.iter().any(|server| server == entered) {
        Ok(())
    } else {
        Err(DiscoveryError::ServerNotNamed(listed.to_vec()))
    }
}

/// Step 3: the entered scopes, else the challenge's, else `scopes_supported`, else none.
pub fn select_scopes(entered: &[String], info: &ResourceInfo) -> Vec<String> {
    if !entered.is_empty() {
        return entered.to_vec();
    }
    if let Some(scope) = &info.challenge_scope {
        return scope.split_whitespace().map(str::to_owned).collect();
    }
    info.scopes_supported.clone()
}

/// Step 2: the metadata of authorization server `issuer` (a URL as written), checked for `flow`.
pub async fn authorization_server(
    dest: &Destination<'_>,
    issuer: &str,
    flow: Flow,
) -> Result<AuthorizationServer, DiscoveryError> {
    let issuer_url = Url::parse(issuer).map_err(|_invalid| DiscoveryError::Unusable {
        url: issuer.to_owned(),
        reason: "not a URL",
    })?;
    let mut document = None;
    for url in metadata_urls(&issuer_url) {
        if let Some(found) = get_json::<ServerDocument>(dest, &url).await? {
            document = Some(found);
            break;
        }
    }
    let document = document.ok_or_else(|| DiscoveryError::NotFound(issuer.to_owned()))?;
    check_server(dest, issuer, flow, document)
}

/// Discovery and registration for the credential form: the clients and `network.allowPlainHttp`
/// of the control plane.
pub struct Discovery {
    clients: OutboundClients,
    allow_plain_http: bool,
}

impl Discovery {
    pub fn new(clients: OutboundClients, allow_plain_http: bool) -> Self {
        Self {
            clients,
            allow_plain_http,
        }
    }

    fn destination(&self, private_network: bool) -> Destination<'_> {
        Destination {
            clients: &self.clients,
            private_network,
            allow_plain_http: self.allow_plain_http,
        }
    }

    /// Steps 1 to 3 of design D4: the protected resource, the authorization server (named by the
    /// person when a client secret goes with the credential, D13) and the scopes.
    pub async fn discover(
        &self,
        request: &DiscoverRequest,
    ) -> Result<Discovered, DiscoveryFailure> {
        let dest = self.destination(request.private_network);
        let info = resource(&dest, &request.url)
            .await
            .map_err(|error| error.at(DiscoveryField::Url))?;
        // The person can fix the entered authorization server; without one, only the URL.
        let server_field = if request.authorization_server.is_some() {
            DiscoveryField::AuthorizationServer
        } else {
            DiscoveryField::Url
        };
        let issuer = match &request.authorization_server {
            Some(entered) => {
                check_named(&info.authorization_servers, entered)
                    .map_err(|error| error.at(server_field))?;
                entered.clone()
            }
            None => info.authorization_servers.first().cloned().ok_or_else(|| {
                DiscoveryError::NotFound(request.url.to_string()).at(DiscoveryField::Url)
            })?,
        };
        let flow = request
            .client_credentials_auth
            .map_or(Flow::SignIn, |auth_method| Flow::ClientCredentials {
                auth_method,
            });
        let server = authorization_server(&dest, &issuer, flow)
            .await
            .map_err(|error| error.at(server_field))?;
        Ok(Discovered {
            resource: info.resource.clone(),
            issuer: server.issuer,
            authorization_endpoint: server.authorization_endpoint,
            token_endpoint: server.token_endpoint,
            registration_endpoint: server.registration_endpoint,
            scopes: select_scopes(&request.scopes, &info),
        })
    }

    /// Step 4: registers Dark Factory as a public client.
    pub async fn register(
        &self,
        request: &RegisterRequest,
    ) -> Result<Registered, DiscoveryFailure> {
        let dest = self.destination(request.private_network);
        let scope = request.scopes.join(" ");
        let registered = super::registration::register(
            &dest,
            &request.endpoint,
            &super::registration::RegistrationRequest {
                redirect_uri: &request.redirect_uri,
                scope: (!scope.is_empty()).then_some(scope.as_str()),
            },
        )
        .await
        // A failed request is about the MCP server's address: automatic registration has no
        // authorization server entered. Only the answers about registration belong to "Client".
        .map_err(|error| error.at(DiscoveryField::Url))?;
        Ok(Registered {
            client_id: registered.client_id,
            secret: registered.secret,
        })
    }
}

pub(super) async fn post_json(
    dest: &Destination<'_>,
    url: &Url,
    body: &serde_json::Value,
) -> Result<(StatusCode, Vec<u8>), DiscoveryError> {
    fetch(dest, Method::POST, url, Some(body))
        .await
        .map(|answer| (answer.status, answer.body))
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

/// Sends one request. A redirect, a refused address, a timeout and an oversized answer are
/// errors; any other status is the caller's to judge.
async fn fetch(
    dest: &Destination<'_>,
    method: Method,
    url: &Url,
    json_body: Option<&serde_json::Value>,
) -> Result<Answer, DiscoveryError> {
    let shown = df_core::mcp::url_without_query(url.as_str()).to_owned();
    if url.scheme() == "http" && !dest.allow_plain_http {
        return Err(DiscoveryError::PlainHttp(shown));
    }
    let block = !dest.private_network;
    if block && dest.clients.check_literal(url).is_err() {
        return Err(DiscoveryError::Blocked(shown));
    }
    let mut request = dest
        .clients
        .client(block)
        .request(method, url.clone())
        .header(ACCEPT, "application/json, text/event-stream");
    if let Some(body) = json_body {
        request = request
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string());
    }
    let mut response = request.send().await.map_err(|error| {
        if refused_host(&error).is_some() {
            DiscoveryError::Blocked(shown.clone())
        } else if error.is_timeout() {
            DiscoveryError::Timeout(shown.clone())
        } else {
            DiscoveryError::Unreachable(shown.clone())
        }
    })?;
    let status = response.status();
    if status.is_redirection() {
        return Err(DiscoveryError::Redirect(shown));
    }
    let headers = response.headers().clone();
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_error| DiscoveryError::Unreachable(shown.clone()))?
    {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_BODY_BYTES {
            return Err(DiscoveryError::TooLarge(shown));
        }
    }
    Ok(Answer {
        status,
        headers,
        body,
    })
}

/// GETs a JSON metadata document: `Ok(None)` for `404`, an error for another non-2xx answer.
async fn get_json<T: for<'de> Deserialize<'de>>(
    dest: &Destination<'_>,
    url: &Url,
) -> Result<Option<T>, DiscoveryError> {
    let answer = fetch(dest, Method::GET, url, None).await?;
    let shown = df_core::mcp::url_without_query(url.as_str()).to_owned();
    if answer.status == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !answer.status.is_success() {
        return Err(DiscoveryError::Unusable {
            url: shown,
            reason: "the server answered with an error",
        });
    }
    serde_json::from_slice(&answer.body)
        .map(Some)
        .map_err(|_error| DiscoveryError::Unusable {
            url: shown,
            reason: "not a JSON document of the expected shape",
        })
}

/// The parameters of the `Bearer` challenge in `value` (RFC 6750 §3: `key="quoted"` or
/// `key=token`, separated by commas or spaces).
fn bearer_params(value: &str) -> HashMap<String, String> {
    let mut params = HashMap::new();
    let lowered = value.to_ascii_lowercase();
    let Some(start) = lowered.find("bearer") else {
        return params;
    };
    let mut rest = &value[start + "bearer".len()..];
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq]
            .trim_matches(|c: char| c == ',' || c.is_whitespace())
            .rsplit(|c: char| c == ',' || c.is_whitespace())
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let after = &rest[eq + 1..];
        let (val, tail) = if let Some(quoted) = after.strip_prefix('"') {
            quoted_string(quoted)
        } else {
            let end = after.find([',', ' ']).unwrap_or(after.len());
            (after[..end].to_owned(), &after[end..])
        };
        params.entry(key).or_insert(val);
        rest = tail;
    }
    params
}

/// The quoted-string at the start of `text` (the opening quote is cut) with its escapes resolved,
/// and the rest after the closing quote.
fn quoted_string(text: &str) -> (String, &str) {
    let mut out = String::new();
    let mut escaped = false;
    for (index, c) in text.char_indices() {
        match (escaped, c) {
            (false, '\\') => escaped = true,
            (false, '"') => return (out, &text[index + 1..]),
            _ => {
                out.push(c);
                escaped = false;
            }
        }
    }
    (out, "")
}

#[derive(Deserialize)]
struct ResourceDocument {
    resource: String,
    #[serde(default)]
    authorization_servers: Vec<String>,
    #[serde(default)]
    scopes_supported: Vec<String>,
}

/// The well-known URIs of RFC 9728 with the path of `url`, then at the root.
async fn well_known_resource(
    dest: &Destination<'_>,
    url: &Url,
) -> Result<(Option<ResourceDocument>, String), DiscoveryError> {
    let path = url.path().trim_end_matches('/');
    let mut candidates = Vec::new();
    if !path.is_empty() {
        candidates.push(format!("/.well-known/oauth-protected-resource{path}"));
    }
    candidates.push("/.well-known/oauth-protected-resource".to_owned());
    let mut last = String::new();
    for candidate in candidates {
        let mut target = url.clone();
        target.set_path(&candidate);
        target.set_query(None);
        last = target.to_string();
        if let Some(document) = get_json::<ResourceDocument>(dest, &target).await? {
            return Ok((Some(document), last));
        }
    }
    Ok((None, last))
}

fn check_resource(
    url: &Url,
    document: ResourceDocument,
    challenge_scope: Option<String>,
) -> Result<ResourceInfo, DiscoveryError> {
    let matches = Url::parse(&document.resource)
        .is_ok_and(|resource| canonical_url(&resource) == canonical_url(url));
    if !matches {
        return Err(DiscoveryError::ResourceMismatch(document.resource));
    }
    if document.authorization_servers.is_empty() {
        return Err(DiscoveryError::Unusable {
            url: df_core::mcp::url_without_query(url.as_str()).to_owned(),
            reason: "no authorization_servers",
        });
    }
    Ok(ResourceInfo {
        resource: document.resource,
        authorization_servers: document.authorization_servers,
        challenge_scope,
        scopes_supported: document.scopes_supported,
    })
}

#[derive(Deserialize)]
struct ServerDocument {
    issuer: Option<String>,
    authorization_endpoint: Option<String>,
    token_endpoint: Option<String>,
    registration_endpoint: Option<String>,
    #[serde(default)]
    code_challenge_methods_supported: Vec<String>,
    #[serde(default)]
    response_types_supported: Vec<String>,
    authorization_response_iss_parameter_supported: Option<bool>,
    grant_types_supported: Option<Vec<String>>,
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
}

/// The metadata URLs for `issuer`, in the order of the MCP authorization specification.
fn metadata_urls(issuer: &Url) -> Vec<Url> {
    let path = issuer.path().trim_end_matches('/');
    let with = |path: String| {
        let mut url = issuer.clone();
        url.set_path(&path);
        url.set_query(None);
        url
    };
    if path.is_empty() {
        return vec![
            with("/.well-known/oauth-authorization-server".into()),
            with("/.well-known/openid-configuration".into()),
        ];
    }
    vec![
        with(format!("/.well-known/oauth-authorization-server{path}")),
        with(format!("/.well-known/openid-configuration{path}")),
        with(format!("{path}/.well-known/openid-configuration")),
    ]
}

fn check_server(
    dest: &Destination<'_>,
    issuer: &str,
    flow: Flow,
    document: ServerDocument,
) -> Result<AuthorizationServer, DiscoveryError> {
    let unusable = |reason| DiscoveryError::Unusable {
        url: issuer.to_owned(),
        reason,
    };
    let got = document.issuer.ok_or_else(|| unusable("no issuer"))?;
    if got != issuer {
        return Err(DiscoveryError::WrongIssuer {
            expected: issuer.to_owned(),
            got,
        });
    }
    let endpoint = |value: Option<String>, reason| -> Result<String, DiscoveryError> {
        let value = value.ok_or_else(|| unusable(reason))?;
        let url = Url::parse(&value).map_err(|_invalid| unusable(reason))?;
        let shown = df_core::mcp::url_without_query(url.as_str()).to_owned();
        match url.scheme() {
            "https" => {}
            "http" if dest.allow_plain_http => {}
            "http" => return Err(DiscoveryError::PlainHttp(shown)),
            _ => return Err(unusable(reason)),
        }
        if !dest.private_network && dest.clients.check_literal(&url).is_err() {
            return Err(DiscoveryError::Blocked(shown));
        }
        Ok(value)
    };
    let token_endpoint = endpoint(document.token_endpoint, "no usable token_endpoint")?;
    let authorization_endpoint = match flow {
        Flow::SignIn => {
            if !document
                .code_challenge_methods_supported
                .iter()
                .any(|m| m == "S256")
            {
                return Err(DiscoveryError::NoPkce);
            }
            if document.authorization_response_iss_parameter_supported != Some(true) {
                return Err(DiscoveryError::NoIssuerParameter);
            }
            if !document.response_types_supported.is_empty()
                && !document
                    .response_types_supported
                    .iter()
                    .any(|t| t == "code")
            {
                return Err(unusable("no response type code"));
            }
            Some(endpoint(
                document.authorization_endpoint,
                "no usable authorization_endpoint",
            )?)
        }
        Flow::ClientCredentials { auth_method } => {
            if document
                .grant_types_supported
                .is_some_and(|grants| !grants.iter().any(|g| g == "client_credentials"))
            {
                return Err(DiscoveryError::NoClientCredentials);
            }
            if document
                .token_endpoint_auth_methods_supported
                .is_some_and(|methods| !methods.iter().any(|m| m == auth_method.as_str()))
            {
                return Err(DiscoveryError::AuthMethodNotOffered(auth_method.as_str()));
            }
            None
        }
    };
    Ok(AuthorizationServer {
        issuer: issuer.to_owned(),
        authorization_endpoint,
        token_endpoint,
        registration_endpoint: document.registration_endpoint,
    })
}

#[cfg(test)]
mod tests;
