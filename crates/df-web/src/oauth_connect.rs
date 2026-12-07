//! Connecting an `oauth` credential reference: `POST /credentials/{id}/connect`,
//! `GET /oauth/callback/{id}` and `POST /credentials/{id}/disconnect` (`specs/oauth-connect`,
//! ADR-0069, ADR-0071).
//!
//! The authorization URL is `df_core::oauth_connect::start`; the exchange, the account step and the
//! storage are behind [`OAuthConnector`], implemented in the binary over `df-orchestrator`,
//! `df-plugins` and `df-db`. This module owns what only the web knows: the state in the board
//! member's session, the checks of the callback and the pages.

use async_trait::async_trait;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use df_core::oauth_connect::{
    ConnectError, DiscoverRequest, Discovered, DiscoveryFailure, FirstTokenRequest, PendingConnect,
    RegisterRequest, Registered,
};
use df_core::{CredentialRef, ForgeKind};
use df_db::DbError;
use df_db::catalog::Actor;
use df_db::oauth_clients::Client;
use df_db::oauth_grants::TokenSet;
use jiff::{SignedDuration, Timestamp};
use maud::html;
use secrecy::SecretString;
use serde::Deserialize;
use subtle::ConstantTimeEq;
use tower_sessions::Session;
use uuid::Uuid;

use crate::WebState;
use crate::auth::{CurrentUser, PgSessionStore, error_page_back};
use crate::responses::{htmx_location, htmx_redirect, internal_error, not_found};

/// The session key of the state of a started connect.
const SESSION_KEY: &str = "oauth_connect";
/// The session key of the toast the page a connect returns to shows once.
const SESSION_TOAST: &str = "oauth_connect_toast";
/// How long a started connect stays valid.
const MAX_AGE: SignedDuration = SignedDuration::from_mins(10);
const TITLE: &str = "Authorization failed";
const BACK: (&str, &str) = ("/credentials", "Back to credentials");

/// The toast of a finished connect, once: the page the browser returns to takes it.
pub(crate) async fn take_toast(session: &Session) -> Option<String> {
    session.remove::<String>(SESSION_TOAST).await.ok().flatten()
}

/// Why the account of a new token could not be read. Never carries text of the forge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountError {
    /// The forge answered with this HTTP status.
    Status(u16),
    /// No usable answer.
    NoAnswer,
    /// The login is not 1 to 255 letters, digits, `.`, `_` or `-`.
    InvalidLogin,
}

impl AccountError {
    fn text(&self) -> String {
        let reason = match self {
            Self::Status(status) => format!("HTTP {status}"),
            Self::NoAnswer => "no answer".to_owned(),
            Self::InvalidLogin => "the account name is not valid".to_owned(),
        };
        format!(
            "Dark Factory could not read the account with the new token ({reason}). Check that the Forgejo application grants `read:user`, then start again."
        )
    }
}

/// The exchange, the account step and the storage of a connect.
#[async_trait]
pub trait OAuthConnector: Send + Sync {
    /// Exchanges `code`; stores nothing.
    async fn exchange(
        &self,
        client: &Client,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<TokenSet, ConnectError>;

    /// The login of the account `access_token` acts as (design D5).
    async fn account(
        &self,
        client: &Client,
        credential: &CredentialRef,
        access_token: SecretString,
    ) -> Result<String, AccountError>;

    /// Discovery for the credential form of an MCP server (design D4 steps 1 to 3 and D13): the
    /// protected resource, the authorization server and the scopes. Makes no change.
    async fn discover(&self, request: &DiscoverRequest) -> Result<Discovered, DiscoveryFailure>;

    /// Registers Dark Factory as a public client (design D4 step 4).
    async fn register(&self, request: &RegisterRequest) -> Result<Registered, DiscoveryFailure>;

    /// The first token of a client credentials save (design D12); stores nothing.
    async fn client_credentials_token(
        &self,
        request: &FirstTokenRequest,
    ) -> Result<TokenSet, ConnectError>;
}

pub(crate) fn routes() -> Router<WebState> {
    Router::new()
        .route("/credentials/{id}/connect", post(connect))
        .route("/credentials/{id}/disconnect", post(disconnect))
        .route("/oauth/callback/{id}", get(callback))
}

/// The redirect URI of the OAuth client of credential reference `credential_id`:
/// `<publicUrl>/oauth/callback/<credential-id>` (ADR-0071).
pub(crate) fn redirect_uri(state: &WebState, credential_id: Uuid) -> Option<String> {
    state.public_url.as_ref().map(|base| {
        format!(
            "{}/oauth/callback/{credential_id}",
            base.as_str().trim_end_matches('/')
        )
    })
}

/// The form of `POST /credentials/{id}/connect`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ConnectForm {
    /// The page the connect starts from; kept only as a local path.
    return_to: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    iss: Option<String>,
}

/// The OAuth client of credential reference `id` and the reference itself; a page for a missing
/// or other credential.
async fn credential_and_client(
    state: &WebState,
    id: Uuid,
) -> Result<(CredentialRef, Option<Client>), Box<Response>> {
    let credential = match df_db::catalog::get_credential_ref(&state.pool, id).await {
        Ok(Some(c)) if c.kind.is_connected_by_flow() => c,
        Ok(_) => return Err(Box::new(not_found("The credential reference"))),
        Err(e) => return Err(Box::new(internal_error(&e))),
    };
    let client = df_db::oauth_clients::get_by_credential(&state.pool, id)
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    Ok((credential, client))
}

fn forgejo_route_exists(state: &WebState, issuer: &str) -> bool {
    state
        .forges
        .api_urls(&ForgeKind::Forgejo)
        .iter()
        .any(|url| url.as_str() == issuer)
}

/// `POST /credentials/{id}/connect`: starts the authorization. The answer sends the browser to
/// the authorization endpoint (`HX-Redirect`); a refusal shows in place on the credential's page.
async fn connect(
    State(state): State<WebState>,
    session: Session,
    Path(id): Path<Uuid>,
    Form(form): Form<ConnectForm>,
) -> Response {
    let (_credential, client) = match credential_and_client(&state, id).await {
        Ok(found) => found,
        Err(response) => return *response,
    };
    let Some(client) = client else {
        return refused("This credential has no OAuth client.");
    };
    // An MCP server OAuth client (with a resource) has no forge route.
    if !client.is_mcp_server_oauth() && !forgejo_route_exists(&state, &client.issuer) {
        return refused("No Forgejo route has this URL any more.");
    }
    let Some(redirect) = redirect_uri(&state, id) else {
        return refused("Set `publicUrl` in the instance configuration to connect.");
    };
    let now = Timestamp::from_second(state.clock.now_unix()).unwrap_or_else(|_| Timestamp::now());
    let (url, mut pending) = match df_core::oauth_connect::start(
        &client.start_request(),
        &redirect,
        state.allow_plain_http,
        now,
    ) {
        Ok(started) => started,
        Err(error) => return refused(&capitalized(&error.to_string())),
    };
    pending.return_to = form
        .return_to
        .as_deref()
        .and_then(df_core::oauth_connect::local_path);
    if let Err(error) = session.insert(SESSION_KEY, &pending).await {
        return internal_error(&error);
    }
    htmx_redirect(url.as_str())
}

/// The refusal of a connect: `text`, announced as an alert, replaces the content of the credential
/// page's refusal line (which has no alert role while it is empty).
fn refused(text: &str) -> Response {
    let alert = html! { span role="alert" { (text) } };
    (StatusCode::CONFLICT, alert).into_response()
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_default(|first| first.to_uppercase().chain(chars).collect::<String>() + ".")
}

/// `POST /credentials/{id}/disconnect`: forgets the grant.
async fn disconnect(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<Uuid>,
) -> Response {
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    match df_db::catalog::disconnect_oauth_credential(&state.pool, actor, id).await {
        Ok(()) => htmx_location(&format!("/credentials/{id}")),
        Err(DbError::NotFound(_)) => not_found("The credential reference"),
        Err(e) => internal_error(&e),
    }
}

fn fail(status: StatusCode, text: &str) -> Response {
    error_page_back(status, TITLE, text, BACK.0, BACK.1)
}

fn bad_request(text: &str) -> Response {
    fail(StatusCode::BAD_REQUEST, text)
}

fn changed() -> Response {
    fail(
        StatusCode::CONFLICT,
        "The credential changed during the authorization. Start it again.",
    )
}

/// Takes the pending connect out of the session, once, across concurrent requests and replicas:
/// under the row lock of the session it reads the value, clears it and commits, then removes it
/// from the request's session too, so the response does not write it back.
async fn take_pending(state: &WebState, session: &Session) -> Option<PendingConnect> {
    let id = session.id()?;
    let (lock, value) = PgSessionStore::new(state.pool.clone())
        .lock(&id, SESSION_KEY)
        .await
        .inspect_err(|error| tracing::warn!(%error, "locking the session failed"))
        .ok()??;
    if value.is_null() {
        return None;
    }
    lock.save(SESSION_KEY, &serde_json::Value::Null)
        .await
        .inspect_err(|error| tracing::warn!(%error, "clearing the connect state failed"))
        .ok()?;
    if let Err(error) = session.remove_value(SESSION_KEY).await {
        tracing::warn!(%error, "removing the connect state from the session failed");
    }
    serde_json::from_value(value).ok()
}

/// A comparison whose time does not depend on where the texts differ.
fn same(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

/// The fixed text of an `error` parameter: nothing of `error_description` or `error_uri`.
fn error_text(code: &str) -> String {
    let plain =
        (1..=64).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    match code {
        "access_denied" => "Authorization was refused at the authorization server.".to_owned(),
        code if plain => format!("The authorization server answered `{code}`."),
        _ => "The authorization server refused the request.".to_owned(),
    }
}

/// `GET /oauth/callback/{id}`: the redirect URI of credential reference `id` (ADR-0071).
async fn callback(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    session: Session,
    Path(id): Path<Uuid>,
    Query(query): Query<CallbackQuery>,
) -> Response {
    let Some(pending) = take_pending(&state, &session).await else {
        return bad_request(
            "This authorization was not started here or was already used. Start it again from the credential.",
        );
    };
    let now = state.clock.now_unix();
    if now - pending.started_at.as_second() > MAX_AGE.as_secs() {
        return bad_request("The authorization took too long. Start it again.");
    }
    if !query
        .state
        .as_deref()
        .is_some_and(|sent| same(sent, &pending.state))
    {
        tracing::warn!("an authorization callback came with a state this session did not start");
        return bad_request("The authorization state does not match. Start it again.");
    }
    // The redirect URI names the credential the answer is for; before anything uses the code, it
    // must be the one this session started (mix-up defense without RFC 9207, ADR-0071).
    if pending.credential_id != id {
        return bad_request("This answer belongs to another credential reference. Start it again.");
    }
    if let Some(error) = &query.error {
        return bad_request(&error_text(error));
    }
    let Ok((credential, client)) = credential_and_client(&state, pending.credential_id).await
    else {
        return changed();
    };
    // RFC 9207: a present `iss` must be the stored issuer, as written; a missing one is accepted.
    if let Some(iss) = &query.iss
        && !same(iss, &pending.issuer)
    {
        return bad_request("The answer came from another authorization server. Start it again.");
    }
    let Some(code) = query.code.as_deref() else {
        return bad_request("The authorization server sent no usable code.");
    };
    let unchanged = client.as_ref().is_some_and(|client| {
        client.client_id == pending.client_id
            && client.issuer == pending.issuer
            && (client.is_mcp_server_oauth() || forgejo_route_exists(&state, &client.issuer))
    });
    let (true, Some(client)) = (unchanged, client) else {
        return changed();
    };
    let Some(redirect) = redirect_uri(&state, id) else {
        return internal_error(&"publicUrl is not set");
    };
    finish(
        &state,
        &user,
        &session,
        (&credential, &client, &pending),
        code,
        &redirect,
    )
    .await
}

/// Steps 8 to 9 of the callback: the exchange, the account step and the store.
async fn finish(
    state: &WebState,
    user: &CurrentUser,
    session: &Session,
    (credential, client, pending): (&CredentialRef, &Client, &PendingConnect),
    code: &str,
    redirect: &str,
) -> Response {
    let tokens = match state
        .oauth
        .exchange(client, code, &pending.verifier, redirect)
        .await
    {
        Ok(tokens) => tokens,
        Err(ConnectError::UnusableCode) => {
            return bad_request("The authorization server sent no usable code.");
        }
        Err(ConnectError::Exchange(text)) => {
            return bad_request(&format!(
                "The authorization server refused the code ({text})."
            ));
        }
        Err(error) => {
            tracing::warn!(%error, credential = %credential.name, "the code exchange failed");
            return bad_request("The code could not be exchanged. Start it again.");
        }
    };
    // An MCP server has no account to read: the grant is stored without one.
    let account = if client.is_mcp_server_oauth() {
        None
    } else {
        match state
            .oauth
            .account(client, credential, tokens.access_token.clone())
            .await
        {
            Ok(account) => Some(account),
            Err(error) => {
                tracing::warn!(?error, credential = %credential.name, "the account of the new token could not be read");
                return bad_request(&error.text());
            }
        }
    };
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    match df_db::catalog::store_connected(
        &state.pool,
        &state.data_keys,
        actor,
        pending,
        &tokens,
        account.as_deref(),
    )
    .await
    {
        Ok(_) => {}
        Err(DbError::CredentialChanged) => return changed(),
        Err(error) => {
            tracing::warn!(%error, credential = %credential.name, "storing the grant failed");
            return internal_error(&"the grant could not be stored");
        }
    }
    let toast = account.map_or_else(
        || "Connected".to_owned(),
        |login| format!("Connected as {login}"),
    );
    if let Err(error) = session.insert(SESSION_TOAST, toast).await {
        tracing::warn!(%error, "saving the toast failed");
    }
    let target = pending
        .return_to
        .clone()
        .unwrap_or_else(|| format!("/credentials/{}", credential.id));
    Redirect::to(&target).into_response()
}

#[cfg(test)]
mod tests;
