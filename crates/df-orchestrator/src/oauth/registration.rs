//! Dynamic client registration (RFC 7591, design D4 step 4): Dark Factory registers itself as a
//! public client at the authorization server of an MCP server.

use df_core::oauth_connect::SecretAuth;
use reqwest::{StatusCode, Url};
use secrecy::SecretString;
use serde::Deserialize;

use super::discovery::{Destination, DiscoveryError, post_json};

/// What Dark Factory asks to be registered as.
pub struct RegistrationRequest<'a> {
    /// `<publicUrl>/oauth/callback/<credential-id>` of the credential being created.
    pub redirect_uri: &'a str,
    /// The space-separated scopes, when there are any.
    pub scope: Option<&'a str>,
}

/// The client the authorization server registered.
#[derive(Debug)]
pub struct RegisteredClient {
    pub client_id: String,
    /// A secret the server issued, with the authentication method it goes with.
    pub secret: Option<(SecretString, SecretAuth)>,
}

#[derive(Deserialize)]
struct Response {
    client_id: Option<String>,
    client_secret: Option<String>,
    token_endpoint_auth_method: Option<String>,
    client_secret_expires_at: Option<i64>,
}

/// Registers at `endpoint`. A secret in the answer comes with `client_secret_basic` or
/// `client_secret_post` (default `client_secret_basic`); a client without a secret is public.
pub async fn register(
    dest: &Destination<'_>,
    endpoint: &str,
    request: &RegistrationRequest<'_>,
) -> Result<RegisteredClient, DiscoveryError> {
    let url = Url::parse(endpoint).map_err(|_invalid| DiscoveryError::NoRegistrationEndpoint)?;
    let shown = df_core::mcp::url_without_query(endpoint).to_owned();
    let mut body = serde_json::json!({
        "client_name": "Dark Factory",
        "redirect_uris": [request.redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    if let (Some(scope), Some(fields)) = (request.scope, body.as_object_mut()) {
        fields.insert("scope".into(), scope.into());
    }
    let (status, answer) = post_json(dest, &url, &body).await?;
    let failed = |status: StatusCode| DiscoveryError::RegistrationFailed {
        url: shown.clone(),
        status: status.as_u16(),
    };
    if !status.is_success() {
        return Err(failed(status));
    }
    let response: Response = serde_json::from_slice(&answer).map_err(|_error| failed(status))?;
    let client_id = response
        .client_id
        .filter(|id| !id.is_empty())
        .ok_or_else(|| failed(status))?;
    if response.client_secret_expires_at.is_some_and(|at| at != 0) {
        tracing::warn!(endpoint = %shown, "the authorization server issued a client secret that expires");
    }
    let secret = match response.client_secret {
        None => None,
        Some(secret) => {
            let auth = match response.token_endpoint_auth_method.as_deref() {
                None | Some("client_secret_basic") => SecretAuth::Basic,
                Some("client_secret_post") => SecretAuth::Post,
                Some(_) => return Err(failed(status)),
            };
            Some((SecretString::from(secret), auth))
        }
    };
    Ok(RegisteredClient { client_id, secret })
}

#[cfg(test)]
mod tests;
