//! The page of one credential reference, `GET /credentials/{id}` (`specs/configuration-management`,
//! "Connection state of OAuth credentials"; design D7). For an `oauth` reference it shows the
//! connection and has the buttons that connect and disconnect it.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use df_core::{CredentialKind, CredentialRef};
use df_db::catalog::OAuthState;
use df_db::oauth_clients::{GrantType, TokenEndpointAuth};
use jiff::Timestamp;
use maud::{Markup, html};
use tower_sessions::Session;
use uuid::Uuid;

use super::credentials::{
    MCP_OAUTH_KIND_LABEL, NO_PUBLIC_URL, OAUTH_KIND_LABEL, redirect_uri_copy,
};
use super::open_modal;
use crate::WebState;
use crate::components::{
    ButtonKind, Confirm, DIALOG_TEXT_CLASS, DialogFrame, Tone, action_class, chip, confirm_dialog,
    page_header_with_subtitle, status_dot,
};
use crate::htmx::Region;
use crate::layout::{Nav, Shell, layout};
use crate::oauth_connect::{SESSION_TOAST, redirect_uri};
use crate::responses::{internal_error, not_found};

const CARD: &str = "mb-4 rounded-xl border border-border bg-panel px-6 py-5";

/// `GET /credentials/{id}`.
pub(super) async fn credential_detail(
    State(state): State<WebState>,
    mut shell: Shell,
    session: Session,
    Path(id): Path<Uuid>,
) -> Response {
    let credential = match df_db::catalog::get_credential_ref(&state.pool, id).await {
        Ok(Some(credential)) => credential,
        Ok(None) => return not_found("The credential reference"),
        Err(e) => return internal_error(&e),
    };
    let states = match df_db::catalog::oauth_states(&state.pool).await {
        Ok(states) => states,
        Err(e) => return internal_error(&e),
    };
    let oauth = states.into_iter().find(|s| s.credential_id == id);
    shell.toast = session.remove::<String>(SESSION_TOAST).await.ok().flatten();
    let body = page(&state, &credential, oauth.as_ref());
    layout(&credential.name, Nav::Credentials, &shell, body).into_response()
}

fn subtitle(credential: &CredentialRef, oauth: Option<&OAuthState>) -> &'static str {
    match credential.kind {
        CredentialKind::Token { .. } => "Token",
        CredentialKind::GitHubApp { .. } => "GitHub App",
        CredentialKind::OAuth { .. } if oauth.is_some_and(OAuthState::is_mcp_server_oauth) => {
            MCP_OAUTH_KIND_LABEL
        }
        CredentialKind::OAuth { .. } => OAUTH_KIND_LABEL,
    }
}

/// The client signs in without a person: the page has no "Connect" and no "Disconnect".
fn is_client_credentials(oauth: Option<&OAuthState>) -> bool {
    oauth.is_some_and(|s| s.grant_type == Some(GrantType::ClientCredentials))
}

fn page(state: &WebState, credential: &CredentialRef, oauth: Option<&OAuthState>) -> Markup {
    let edit = open_modal(
        &format!("/credentials/{}/edit?from=detail", credential.id),
        "Edit credential reference",
        action_class(ButtonKind::Secondary),
        html! { "Edit" },
    );
    html! {
        div id=(Region::ConfigList.id()) {
            (page_header_with_subtitle(
                &credential.name,
                None,
                Some(subtitle(credential, oauth)),
                html! { div class="flex items-center gap-3" { (chip(credential.kind.kind_name().label())) (edit) } },
            ))
            @if credential.kind.is_connected_by_flow() {
                (connection_card(credential, oauth))
            }
            (settings_card(state, credential, oauth))
        }
    }
}

/// The state line and the buttons of an `oauth` reference.
fn connection_card(credential: &CredentialRef, oauth: Option<&OAuthState>) -> Markup {
    let id = credential.id;
    let connect = |label: &str, kind: ButtonKind| {
        html! {
            button type="button" hx-post=(format!("/credentials/{id}/connect"))
                hx-target=(Region::ConnectRefusal.selector()) hx-swap="innerHTML"
                class=(action_class(kind)) { (label) }
        }
    };
    let needs = oauth.and_then(|s| s.needs_authorization);
    let connected = oauth.is_some_and(|s| s.connected);
    let machine = is_client_credentials(oauth);
    let can_connect = !machine && oauth.is_some_and(|s| s.client_id.is_some());
    let mcp = oauth.is_some_and(OAuthState::is_mcp_server_oauth);
    // A client credentials credential is repaired by saving it again (design D12).
    let edit_next = open_modal(
        &format!("/credentials/{id}/edit?from=detail"),
        "Edit credential reference",
        action_class(ButtonKind::Primary),
        html! { "Edit" },
    );
    html! {
        section aria-labelledby="connection-heading" class=(CARD) x-data {
            h2 id="connection-heading" class="text-lead font-semibold" { "Connection" }
            p class="mt-3 flex items-center gap-2 text-sm" {
                @if let Some((reason, since)) = needs {
                    (status_dot(Tone::Failed))
                    span class="text-failed" {
                        "Authorization needed since " (day_time(since)) ": " (reason.label()) "."
                    }
                } @else if connected {
                    (status_dot(Tone::Completed))
                    span {
                        @if mcp {
                            "Connected"
                        } @else {
                            "Connected as "
                            span class="font-mono" { (oauth.and_then(|s| s.account.as_deref()).unwrap_or("an unknown account")) }
                        }
                        @if let Some(until) = oauth.and_then(|s| s.token_expires_at) {
                            span class="text-muted" { " · token valid until " (until.strftime("%H:%M")) }
                        }
                    }
                } @else {
                    span class="inline-block size-2 shrink-0 rounded-full bg-text-faint" aria-hidden="true" {}
                    span { "Not connected" }
                }
            }
            @if machine && needs.is_some() {
                p class="mt-2 text-sm" { "Edit and save to request a new token" }
                div class="mt-3" { (edit_next) }
            }
            div class="mt-4 flex flex-wrap items-center gap-2" {
                @if can_connect {
                    @if connected {
                        (connect("Connect again", ButtonKind::Secondary))
                    } @else if needs.is_some() {
                        (connect("Connect again", ButtonKind::Primary))
                    } @else {
                        (connect("Connect", ButtonKind::Primary))
                    }
                }
                @if !machine && (connected || needs.is_some()) {
                    button type="button" "x-on:click"="$refs.disconnectDialog.showModal()"
                        class=(action_class(ButtonKind::Secondary)) { "Disconnect" }
                }
            }
            // Why a connect was refused, in place (a 409 answer swaps its text in).
            p id=(Region::ConnectRefusal.id()) class="mt-3 text-sm text-failed" {}
            @if !machine && (connected || needs.is_some()) { (disconnect_dialog(credential, mcp)) }
        }
    }
}

/// The confirmation of "Disconnect" (design D4): what it does and where to revoke.
fn disconnect_dialog(credential: &CredentialRef, mcp: bool) -> Markup {
    let name = &credential.name;
    let (consequence, revoke) = if mcp {
        (
            " the MCP servers that use it cannot be reached until someone connects it again.",
            "To revoke it, remove Dark Factory's access at the authorization server.",
        )
    } else {
        (
            " cannot reach Forgejo until someone connects it again.",
            "To revoke it, remove the application under Settings → Applications of the account in Forgejo.",
        )
    };
    confirm_dialog(&Confirm {
        frame: DialogFrame {
            x_ref: "disconnectDialog",
            title_id: "disconnect-title",
            title: html! { "Disconnect " (name) "?" },
            open_on_load: false,
        },
        body: html! {
            p class=(DIALOG_TEXT_CLASS) {
                @if mcp {
                    "Dark Factory forgets the token of " (name) ";" (consequence)
                } @else {
                    "Dark Factory forgets the token. Projects that use " (name) (consequence)
                }
            }
            p class={(DIALOG_TEXT_CLASS) " text-muted"} { (revoke) }
        },
        keep_label: "Cancel",
        confirm: html! {
            button type="button" hx-post=(format!("/credentials/{}/disconnect", credential.id)) hx-swap="none"
                class=(action_class(ButtonKind::Danger)) { "Disconnect" }
        },
    })
}

/// `3 Dec, 09:12`, UTC.
fn day_time(time: Timestamp) -> String {
    time.strftime("%-d %b, %H:%M").to_string()
}

fn row(key: &str, value: Markup) -> Markup {
    html! {
        div class="flex gap-4 py-1.5 text-sm" {
            dt class="w-40 shrink-0 text-meta text-muted" { (key) }
            dd class="min-w-0 flex-1 break-words font-mono text-meta" { (value) }
        }
    }
}

/// The values of the reference; never a secret, only the reference to it.
fn settings_card(
    state: &WebState,
    credential: &CredentialRef,
    oauth: Option<&OAuthState>,
) -> Markup {
    html! {
        section aria-labelledby="settings-heading" class=(CARD) {
            h2 id="settings-heading" class="text-lead font-semibold" { "Settings" }
            dl class="mt-3" {
                @match &credential.kind {
                    CredentialKind::Token { secret_ref } => {
                        (row("Secret reference", html! { (secret_ref.as_str()) }))
                    }
                    CredentialKind::GitHubApp { secret_ref, app_id, installation_id, api_url } => {
                        (row("Private key", html! { (secret_ref.as_str()) }))
                        (row("App ID", html! { (app_id) }))
                        (row("Installation ID", html! { (installation_id) }))
                        (row("API URL", html! { (api_url.as_str()) }))
                    }
                    CredentialKind::OAuth { .. } if oauth.is_some_and(OAuthState::is_mcp_server_oauth) => {
                        (mcp_rows(state, oauth))
                    }
                    CredentialKind::OAuth { issuer, .. } => {
                        (row("Forgejo", html! { (issuer.as_deref().unwrap_or("none")) }))
                        (row("Client ID", html! { (oauth.and_then(|s| s.client_id.as_deref()).unwrap_or("none")) }))
                        (row("Client secret", html! {
                            @if let Some(reference) = oauth.and_then(|s| s.client_secret_ref.as_deref()) {
                                (reference)
                            } @else { span class="text-faint" { "none (public client)" } }
                        }))
                        (row("Redirect URI", redirect_value(state)))
                        (row("Scopes", html! { (oauth.map_or_default(|s| s.scopes.join(" "))) }))
                    }
                }
            }
        }
    }
}

/// The settings of an MCP server OAuth credential reference.
fn mcp_rows(state: &WebState, oauth: Option<&OAuthState>) -> Markup {
    let Some(s) = oauth else {
        return html! {};
    };
    let machine = is_client_credentials(oauth);
    let client = if machine {
        "Client credentials (no sign-in)"
    } else if s.registered_automatically {
        "Registered automatically"
    } else {
        "Registered client"
    };
    let auth = s
        .token_endpoint_auth
        .and_then(TokenEndpointAuth::with_secret)
        .map_or("none", |auth| auth.as_str());
    html! {
        (row("MCP server URL", html! { (s.resource.as_deref().unwrap_or_default()) }))
        (row("Private network", html! { span class="font-sans" { (if s.private_network { "On" } else { "Off" }) } }))
        (row("Authorization server", html! { (s.issuer.as_deref().unwrap_or("none")) }))
        (row("Client", html! { span class="font-sans" { (client) } }))
        (row("Client ID", html! { (s.client_id.as_deref().unwrap_or("none")) }))
        (row("Client secret", html! {
            @if let Some(reference) = s.client_secret_ref.as_deref() {
                (reference) " (" (auth) ")"
            } @else if s.secret_registered {
                span class="font-sans" { "stored encrypted" } " (" (auth) ")"
            } @else { span class="font-sans text-faint" { "none (public client)" } }
        }))
        @if !machine { (row("Redirect URI", redirect_value(state))) }
        (row("Scopes", html! { (s.scopes.join(" ")) }))
    }
}

/// The redirect URI with its copy button, where the browser has a secure clipboard.
fn redirect_value(state: &WebState) -> Markup {
    let uri = redirect_uri(state);
    redirect_uri_copy(
        uri.as_deref(),
        html! { span class=[uri.is_none().then_some("text-faint")] { (uri.as_deref().unwrap_or(NO_PUBLIC_URL)) } },
    )
}
