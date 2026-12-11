//! MCP server pages (`specs/mcp-servers/spec.md`): the upstream HTTP MCP servers the gateway
//! forwards tool calls to, with the credential Dark Factory uses for each. Admins only.
//!
//! `project_tab` holds the tab "MCP servers" of the project settings page, which enables servers
//! per project.

use axum::extract::{Form, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get};
use axum::{Extension, Router, middleware};
use df_core::CredentialRef;
use df_core::mcp::{self, McpCredentialScheme, McpError, McpSchemeKind, url_without_query};
use df_db::DbError;
use df_db::catalog::Actor;
use df_db::mcp_servers::{
    ConnectionState, McpServerConflict, McpServerInput, McpServerRecord, ServerConnection,
};
use maud::{Markup, html};
use serde::Deserialize;
use std::collections::HashMap;
use std::fmt;
use tower_sessions::Session;
use uuid::Uuid;

use super::credentials::SecretInput;
use super::{
    Failed, create_button, form_footer, form_grid, form_redirect_uri, full_row,
    list_header_with_subtitle, list_page, modal, saved, single,
};
use crate::WebState;
use crate::auth::{CurrentUser, require_admin};
use crate::components::forms::{
    INPUT_CLASS, SELECT_CLASS, described_by, field, invalid as invalid_attr, select_chevron,
};
use crate::components::{
    Cell, FormErrors, ICON_BUTTON_CLASS, Icon, Tone, actions_cell, data_table, empty_panel,
    entry_button, entry_tr, form_error, icon, name_cell, readonly_field, separator, td, text_field,
    th, tone_badge,
};
use crate::htmx::Region;
use crate::layout::{Nav, Shell};
use crate::responses::{htmx_location, internal_error, invalid, not_found};

mod oauth;
pub(super) mod project_tab;

/// The subtitle of the list.
const SUBTITLE: &str = "Third-party MCP servers that agents reach through the gateway. The gateway adds the credential; it never enters the sandbox.";
const NAME_HINT: &str = "Lowercase letters, digits and single hyphens, starting with a letter, at most 20 characters. Agents see the tools as <name>__<tool>. The name can't be changed later.";
const URL_HINT: &str = "MCP Streamable HTTP endpoint; path and query parameters are kept. The URL is not secret: it is stored and shown here. A token belongs into the credential reference, not into the URL.";
const PRIVATE_NETWORK_HINT: &str = "Skips the check that refuses private, link-local and loopback addresses, for the gateway and for the control plane's OAuth requests (discovery, registration, tokens). Only for servers on internal names in DNS you control: it also allows localhost and the gateway's own ports.";
const WARNING_TITLE: &str = "Agents get every tool of this server, including tools that write";
const WARNING_BODY: &str = "In tasks and chats, agents see every tool the server offers, with its unreviewed description. Writes bypass the Git proxy's push checks and the factory's approvals. The credential's scope is the effective permission: use a read-only token where possible, and never a forge token with write access.";
const HEADER_NAME_HINT: &str = "Any header except hop-by-hop headers, Host, Content-Length, Content-Type, Accept, Mcp-Session-Id and Mcp-Protocol-Version.";
const QUERY_NAME_HINT: &str = "Added after the URL's own parameters, URL-encoded. Must not already be in the URL (compared after percent-decoding).";
const QUERY_PREVIEW_HINT: &str = "The upstream and proxies in front of it may log full URLs, query included. Prefer Bearer or Header when the server supports them.";
const EXAMPLE_TOKEN: &str = "<value>";

pub(super) fn routes() -> Router<WebState> {
    Router::new()
        .route("/mcp-servers", get(list).post(create))
        .route("/mcp-servers/new", get(new))
        .route(
            "/mcp-servers/{id}",
            get(edit).post(update).merge(delete(remove)),
        )
        .merge(project_tab::routes())
        .route_layer(middleware::from_fn(require_admin))
}

#[derive(Default, Clone, Deserialize)]
#[serde(default)]
struct ServerForm {
    name: String,
    url: String,
    credential_ref_id: String,
    /// `bearer`, `header` or `query`.
    scheme: String,
    credential_header: String,
    credential_prefix: String,
    credential_query_param: String,
    /// A checked box posts `on`.
    private_network: String,
    /// `token` (the default) or `oauth`.
    auth: String,
    /// "OAuth": the ID of the credential reference the server creates, chosen when the form was
    /// rendered so its redirect URI can be registered before the save (ADR-0071). The ID of the
    /// owned reference when the server has one.
    credential_id: String,
    /// `detail`: the form was opened on the owned credential's page; a save returns there.
    return_to: String,
    /// "OAuth": the client choice and its sub-fields, and the scopes.
    client_choice: String,
    authorization_server: String,
    mcp_client_id: String,
    client_auth: String,
    mcp_scopes: String,
    /// "OAuth": the scheme and the rest of the client secret reference.
    mcp_secret_ref_scheme: String,
    mcp_secret_ref_rest: String,
}

/// Without the URL's query, where a credential may sit.
impl fmt::Debug for ServerForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerForm")
            .field("name", &self.name)
            .field("url", &url_without_query(&self.url))
            .field("credential_ref_id", &self.credential_ref_id)
            .field("scheme", &self.scheme)
            .field("credential_header", &self.credential_header)
            .field("credential_prefix", &self.credential_prefix)
            .field("credential_query_param", &self.credential_query_param)
            .field("private_network", &self.private_network)
            .field("auth", &self.auth)
            .field("client_choice", &self.client_choice)
            .finish_non_exhaustive()
    }
}

impl ServerForm {
    /// The form of a new server: "Token", and the ID a credential reference would get.
    fn new_server(stores: &df_core::SecretStores) -> Self {
        Self {
            auth: "token".to_owned(),
            credential_id: Uuid::now_v7().to_string(),
            mcp_secret_ref_scheme: stores.default_scheme().to_owned(),
            ..Self::default()
        }
    }

    fn is_oauth(&self) -> bool {
        self.auth == "oauth"
    }

    /// The client secret reference of "OAuth".
    fn mcp_secret_input(&self) -> SecretInput<'_> {
        SecretInput {
            field: "mcp_secret_ref_rest",
            scheme: &self.mcp_secret_ref_scheme,
            rest: &self.mcp_secret_ref_rest,
        }
    }

    fn from_record(record: &McpServerRecord, stores: &df_core::SecretStores) -> Self {
        let input = &record.input;
        let mut form = Self {
            name: input.name.clone(),
            url: input.url.clone(),
            credential_ref_id: if record.owns_credential {
                String::new()
            } else {
                input.credential_ref_id.to_string()
            },
            scheme: input.scheme.as_str().to_owned(),
            private_network: if input.private_network { "on" } else { "" }.to_owned(),
            ..Self::new_server(stores)
        };
        match &input.scheme {
            McpCredentialScheme::Bearer => {}
            McpCredentialScheme::Header { name, prefix } => {
                name.clone_into(&mut form.credential_header);
                prefix.clone_into(&mut form.credential_prefix);
            }
            McpCredentialScheme::Query { parameter } => {
                parameter.clone_into(&mut form.credential_query_param);
            }
        }
        form
    }

    /// The scheme shown while none is chosen: Bearer, the first of the select.
    fn effective_scheme(&self) -> McpSchemeKind {
        self.scheme.parse().unwrap_or(McpSchemeKind::Bearer)
    }
}

/// The form field an error of the configuration belongs to.
fn error_field(error: &McpError) -> &'static str {
    match error {
        McpError::InvalidName => "name",
        McpError::InvalidUrl | McpError::PlainHttpNotAllowed => "url",
        McpError::HeaderNameMissing | McpError::HeaderName(_) | McpError::ReservedHeader(_) => {
            "credential_header"
        }
        McpError::InvalidPrefix => "credential_prefix",
        McpError::ParameterMissing | McpError::ParameterInUrl(_) => "credential_query_param",
    }
}

/// Checks the form. `credentials` are the credential references, of which only tokens are
/// accepted; with `editing` the name is not checked, the stored one stays.
fn validate(
    form: &ServerForm,
    credentials: &[CredentialRef],
    allow_plain_http: bool,
    editing: bool,
) -> Result<McpServerInput, FormErrors> {
    let mut errors = FormErrors::default();
    let name = form.name.trim().to_owned();
    if !editing && let Err(error) = mcp::validate_name(&name) {
        errors.add(error_field(&error), error.to_string());
    }
    let oauth = form.is_oauth();
    // "OAuth" has no picked reference: the server owns its own, which the save creates or keeps.
    let credential_ref_id = if oauth {
        Uuid::nil()
    } else {
        chosen_credential(credentials, &form.credential_ref_id).unwrap_or_else(|message| {
            errors.add("credential_ref_id", message);
            Uuid::nil()
        })
    };
    // An OAuth client is always sent as Bearer.
    let scheme = match form.effective_scheme() {
        _ if oauth => McpCredentialScheme::Bearer,
        McpSchemeKind::Header => McpCredentialScheme::Header {
            name: form.credential_header.trim().to_owned(),
            prefix: form.credential_prefix.clone(),
        },
        McpSchemeKind::Query => McpCredentialScheme::Query {
            parameter: form.credential_query_param.trim().to_owned(),
        },
        McpSchemeKind::Bearer => McpCredentialScheme::Bearer,
    };
    let url = form.url.trim().to_owned();
    match mcp::validate_url(&url, allow_plain_http) {
        Ok(parsed) => {
            if let Err(error) = mcp::validate_scheme(&scheme, &parsed) {
                errors.add(error_field(&error), error.to_string());
            }
        }
        Err(error) => errors.add(error_field(&error), error.to_string()),
    }
    errors.into_result(McpServerInput {
        name,
        url,
        credential_ref_id,
        scheme,
        private_network: !form.private_network.is_empty(),
    })
}

// ---------------------------------------------------------------------------------------------
// Form
// ---------------------------------------------------------------------------------------------

/// The token credential reference of the form; any other kind is refused (the database checks it
/// again).
fn chosen_credential(credentials: &[CredentialRef], raw: &str) -> Result<Uuid, &'static str> {
    let chosen = Uuid::parse_str(raw)
        .ok()
        .and_then(|id| credentials.iter().find(|c| c.id.as_uuid() == id));
    match chosen {
        Some(c) if c.kind.is_token() => Ok(c.id.as_uuid()),
        Some(_) => Err("This credential reference is not a token."),
        None => Err("Choose a credential reference."),
    }
}

/// The picker of "Token": the token references.
fn credential_options(credentials: &[CredentialRef]) -> Vec<(String, String)> {
    credentials
        .iter()
        .filter(|c| c.kind.is_token())
        .map(|c| (c.id.to_string(), super::credential_label(c)))
        .collect()
}

/// The Alpine state of the form (plain data): the chosen authentication, the scheme and what the
/// preview needs; `client` and `auth` are the client choice and its authentication of "OAuth".
fn form_state(values: &ServerForm) -> String {
    let client = if values.client_choice.is_empty() {
        "register"
    } else {
        &values.client_choice
    };
    let auth = if values.client_auth.is_empty() {
        "client_secret_basic"
    } else {
        &values.client_auth
    };
    serde_json::json!({
        "scheme": values.effective_scheme().as_str(),
        "url": values.url,
        "param": values.credential_query_param,
        "oauth": values.is_oauth(),
        "client": client,
        "auth": auth,
    })
    .to_string()
}

/// The link of a connection state to the credential's page.
fn state_link(credential: Uuid, label: &str) -> Markup {
    html! {
        a href={"/credentials/" (credential)} class="font-medium underline" { (label) }
    }
}

/// The button that starts the connect and returns to `return_to` (design D5): it looks like the
/// links around it.
fn connect_button(credential: Uuid, label: &str, return_to: &str) -> Markup {
    html! {
        button type="button" hx-post={"/credentials/" (credential) "/connect"} hx-vals=(serde_json::json!({ "return_to": return_to }).to_string())
            hx-target=(Region::ConnectRefusal.selector()) hx-swap="innerHTML"
            class="relative z-10 font-medium underline" { (label) }
    }
}

/// The connection state of a server's OAuth credential with its action (design D5 and D7): the
/// list row and the server form show it the same way; the form also links a connected one.
/// `return_to` is the page the "Connect" buttons return to.
fn connection_state(connection: &ServerConnection, in_form: bool, return_to: &str) -> Markup {
    html! {
        @match connection.state {
            ConnectionState::Connected => {
                span class="text-muted" { "Connected" }
                @if in_form { (separator("·")) (state_link(connection.credential_id, "Open credential")) }
            }
            ConnectionState::NotConnected => {
                span class="text-muted" { "Not connected" }
                (separator("·"))
                (connect_button(connection.credential_id, "Connect", return_to))
            }
            ConnectionState::AuthorizationNeeded(_) => {
                (tone_badge(Tone::Failed, "Authorization needed"))
                (separator("·"))
                @if connection.client_credentials {
                    (state_link(connection.credential_id, "Open credential"))
                } @else {
                    (connect_button(connection.credential_id, "Connect again", return_to))
                }
            }
        }
    }
}

fn warning() -> Markup {
    html! {
        div class="rounded-lg bg-status-limited-bg px-4 py-3 text-sm text-status-limited-fg" {
            p class="font-semibold" { (WARNING_TITLE) }
            p class="mt-1" { (WARNING_BODY) }
        }
    }
}

/// The controls of the chosen scheme. All three blocks are rendered and Alpine shows the chosen
/// one, so typed values survive a change of the scheme.
fn scheme_fields(values: &ServerForm, errors: &FormErrors, oauth: bool) -> Markup {
    let chosen = values.effective_scheme();
    let hidden = |scheme: McpSchemeKind| {
        (chosen != scheme || (oauth && scheme != McpSchemeKind::Bearer)).then_some("display: none")
    };
    html! {
        div x-show="scheme === 'bearer' && !oauth" style=[(chosen != McpSchemeKind::Bearer || oauth).then_some("display: none")] class="md:col-span-2" {
            p class="text-xs text-faint" { "Sent as Authorization: Bearer " (EXAMPLE_TOKEN) "." }
        }
        div x-show="scheme === 'header' && !oauth" style=[hidden(McpSchemeKind::Header)] class="contents" {
            (field("Header name", "credential_header", errors, Some(HEADER_NAME_HINT), html! {
                input id="credential_header" name="credential_header" type="text" value=(values.credential_header)
                    aria-invalid=[invalid_attr("credential_header", errors)]
                    aria-describedby=[described_by("credential_header", true, errors)]
                    class={(INPUT_CLASS) " font-mono"};
            }))
            (field("Value", "credential_prefix", errors,
                Some("Optional prefix, then the secret. Sent as <name>: <prefix><value>. The token is an example."),
                html! {
                    div class="flex min-h-11 items-stretch overflow-hidden rounded-lg border border-border-strong bg-panel lg:min-h-10" {
                        input id="credential_prefix" name="credential_prefix" type="text" value=(values.credential_prefix) placeholder="Prefix"
                            aria-invalid=[invalid_attr("credential_prefix", errors)]
                            aria-describedby=[described_by("credential_prefix", true, errors)]
                            class="w-24 shrink-0 border-0 border-r border-border bg-transparent px-3 font-mono text-base text-text";
                        span class="min-w-0 flex-1 self-center truncate px-3 font-mono text-base text-faint" { (EXAMPLE_TOKEN) }
                    }
                }))
        }
        div x-show="scheme === 'query' && !oauth" style=[hidden(McpSchemeKind::Query)] class="contents" {
            (field("Parameter name", "credential_query_param", errors, Some(QUERY_NAME_HINT), html! {
                input id="credential_query_param" name="credential_query_param" type="text" value=(values.credential_query_param)
                    x-model="param"
                    aria-invalid=[invalid_attr("credential_query_param", errors)]
                    aria-describedby=[described_by("credential_query_param", true, errors)]
                    class={(INPUT_CLASS) " font-mono"};
            }))
            (field("Sent to", "credential_preview", errors, Some(QUERY_PREVIEW_HINT), html! {
                div id="credential_preview" class="flex min-h-11 items-center break-all rounded-lg bg-sunk px-3 py-2 font-mono text-meta text-text lg:min-h-10"
                    x-text={"url + (url.includes('?') ? '&' : '?') + (param || 'name') + '=" (EXAMPLE_TOKEN) "'"} {
                    (preview(&values.url, &values.credential_query_param))
                }
            }))
        }
    }
}

/// What the preview shows before Alpine runs: the URL ending in the credential parameter.
fn preview(url: &str, parameter: &str) -> String {
    let separator = if url.contains('?') { '&' } else { '?' };
    let name = if parameter.is_empty() {
        "name"
    } else {
        parameter
    };
    format!("{url}{separator}{name}={EXAMPLE_TOKEN}")
}

/// The radio group "Authentication" (design boards: horizontal, 24 px apart), and below it, when
/// the server has an OAuth credential, its connection state.
fn authentication(values: &ServerForm, connection: Option<(&ServerConnection, &str)>) -> Markup {
    let radio = |value: &'static str, label: &'static str, oauth: bool| {
        html! {
            label class="inline-flex min-h-11 cursor-pointer items-center gap-2 text-sm font-medium" for={"auth-" (value)} {
                input id={"auth-" (value)} name="auth" type="radio" value=(value)
                    x-on:change={"oauth = " (oauth)} checked[values.is_oauth() == oauth]
                    class="size-4 accent-accent-strong";
                (label)
            }
        }
    };
    html! {
        fieldset class="space-y-1" {
            legend class="text-sm font-medium" { "Authentication" }
            div class="flex flex-wrap items-center gap-x-6" {
                (radio("token", "Token", false))
                (radio("oauth", "OAuth", true))
            }
            @if let Some((connection, return_to)) = connection {
                p class="flex flex-wrap items-center gap-1 text-xs" id="credential-state" {
                    (connection_state(connection, true, return_to))
                }
                // A refusal of "Connect" shows in the refusal line of the page behind the dialog.
            }
        }
    }
}

fn server_form(
    action: &str,
    values: &ServerForm,
    errors: &FormErrors,
    context: &FormContext<'_>,
) -> Markup {
    let FormContext {
        credentials,
        stores,
        redirect_uri,
        editing,
        connection,
    } = context;
    let submit = if *editing {
        "Save"
    } else {
        "Create MCP server"
    };
    let chosen = values.effective_scheme();
    let oauth = values.is_oauth();
    let options = credential_options(credentials);
    html! {
        form id="form" class="space-y-4" hx-post=(action) hx-target="#form" hx-swap="outerHTML" x-data=(form_state(values)) {
            (form_error(errors))
            @if !values.return_to.is_empty() {
                input type="hidden" name="return_to" value=(values.return_to);
            }
            (form_grid(html! {
                @if *editing {
                    (readonly_field("Name", "name", &values.name, errors,
                        Some(&format!("The name can't be changed: it is part of every tool name agents see ({}__<tool>).", values.name))))
                } @else {
                    (text_field("Name", "name", &values.name, errors, Some(NAME_HINT)))
                }
                div class="hidden md:block" {}
                (full_row(field("URL", "url", errors, Some(URL_HINT), html! {
                    input id="url" name="url" type="text" value=(values.url) x-model="url" placeholder="https://mcp.example.com/mcp"
                        aria-invalid=[invalid_attr("url", errors)] aria-describedby=[described_by("url", true, errors)]
                        class={(INPUT_CLASS) " font-mono"};
                })))
                (full_row(authentication(values, connection.map(|connection| (connection, "/mcp-servers")))))
                // "Token": the credential reference picker (tokens only) and the scheme.
                div x-show="!oauth" style=[oauth.then_some("display: none")] class="space-y-1" {
                    (field("Credential reference", "credential_ref_id", errors, None, html! {
                        div class="relative" {
                            select id="credential_ref_id" name="credential_ref_id" class={(INPUT_CLASS) " " (SELECT_CLASS)}
                                disabled[oauth] ":disabled"="oauth"
                                aria-invalid=[invalid_attr("credential_ref_id", errors)]
                                aria-describedby=[described_by("credential_ref_id", false, errors)] {
                                option value="" selected[values.credential_ref_id.is_empty()] { "Choose…" }
                                @for (id, label) in &options {
                                    option value=(id) selected[*id == values.credential_ref_id] { (label) }
                                }
                            }
                            (select_chevron())
                        }
                    }))
                }
                div x-show="!oauth" style=[oauth.then_some("display: none")] {
                    (field("Credential scheme", "scheme", errors, None, html! {
                        div class="relative" {
                            select id="scheme" name="scheme" class={(INPUT_CLASS) " " (SELECT_CLASS)} x-model="scheme" ":disabled"="oauth"
                                disabled[oauth]
                                aria-invalid=[invalid_attr("scheme", errors)] {
                                @for (kind, label) in [(McpSchemeKind::Bearer, "Bearer"), (McpSchemeKind::Header, "Header"), (McpSchemeKind::Query, "Query parameter")] {
                                    option value=(kind.as_str()) selected[chosen == kind] { (label) }
                                }
                            }
                            (select_chevron())
                        }
                    }))
                }
                (scheme_fields(values, errors, oauth))
                (oauth::fields(values, errors, stores, redirect_uri.as_deref()))
                (full_row(warning()))
                (full_row(html! {
                    label class="inline-flex min-h-11 cursor-pointer items-center gap-2 text-sm font-medium" for="private_network" {
                        input id="private_network" name="private_network" type="checkbox" value="on" checked[!values.private_network.is_empty()]
                            class="size-4 accent-accent-strong";
                        "Private network"
                    }
                    p class="text-xs text-faint" { (PRIVATE_NETWORK_HINT) }
                }))
            }))
            (form_footer(submit))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// List
// ---------------------------------------------------------------------------------------------

fn scheme_text(scheme: &McpCredentialScheme) -> String {
    match scheme {
        McpCredentialScheme::Bearer => "Authorization: Bearer".to_owned(),
        McpCredentialScheme::Header { name, .. } => format!("{name} header"),
        McpCredentialScheme::Query { parameter } => format!("{parameter} query parameter"),
    }
}

fn region(
    servers: &[McpServerRecord],
    credentials: &[CredentialRef],
    connections: &HashMap<Uuid, ServerConnection>,
    notice: Option<&str>,
) -> Markup {
    html! {
        div id=(Region::ConfigList.id()) {
            (list_header_with_subtitle("MCP servers", servers.len(), Some(SUBTITLE),
                create_button("/mcp-servers/new", "New MCP server"), None))
            @if let Some(notice) = notice {
                p class="mb-4 rounded-lg bg-danger-soft px-3 py-2 text-sm text-failed" role="alert" { (notice) }
            }
            // Why a connect was refused, in place (a 409 answer swaps its text in).
            p id=(Region::ConnectRefusal.id()) class="mb-4 text-sm text-failed empty:hidden" {}
            @if servers.is_empty() {
                (empty_panel(
                    "No MCP servers yet",
                    "Register an HTTP MCP server with a credential reference, then enable it for a project. Its tools appear in the project's next run.",
                    create_button("/mcp-servers/new", "New MCP server"),
                ))
            } @else {
                (data_table(
                    html! {
                        (th(Cell::First, html! { "Name" }))
                        (th(Cell::NoWrap, html! { "Projects" }))
                        (th(Cell::Actions, html! { span class="sr-only" { "Actions" } }))
                    },
                    html! { @for server in servers { (row(server, credentials, connections.get(&server.id))) } },
                ))
            }
        }
    }
}

fn row(
    server: &McpServerRecord,
    credentials: &[CredentialRef],
    connection: Option<&ServerConnection>,
) -> Markup {
    let input = &server.input;
    let credential = credentials
        .iter()
        .find(|c| c.id.as_uuid() == input.credential_ref_id);
    html! {
        (entry_tr(html! {
            (name_cell(
                html! {
                    (entry_button(&format!("/mcp-servers/{}", server.id), &format!("Edit MCP server {}", input.name), &input.name))
                    @if input.private_network { " " (tone_badge(Tone::Queued, "Private network")) }
                },
                // The URL part truncates, the connection state and its action stay whole.
                html! {
                    div class="flex min-w-0" {
                        span class="min-w-0 truncate" {
                            (input.url)
                            (separator("·"))
                            (scheme_text(&input.scheme))
                            (separator("·"))
                            span class="font-mono" {
                                @if let Some(c) = credential { (super::credential_label(c)) } @else { "missing" }
                            }
                        }
                        @if let Some(connection) = connection {
                            span class="shrink-0 whitespace-nowrap" {
                                (separator("·"))
                                (connection_state(connection, false, "/mcp-servers"))
                            }
                        }
                    }
                },
            ))
            (td(Cell::Text, html! {
                span class="block w-max max-w-60 wrap-anywhere" {
                    @if server.projects.is_empty() { span class="text-faint" { "no project" } }
                    @else { (server.projects.join(", ")) }
                }
            }))
            (actions_cell(html! {
                button type="button" hx-delete={"/mcp-servers/" (server.id)} hx-target=(Region::ConfigList.selector()) hx-swap="outerHTML"
                    hx-confirm={"Delete MCP server " (input.name) "?"}
                    aria-label={"Delete MCP server " (input.name)} title="Delete" class=(ICON_BUTTON_CLASS) {
                    (icon(Icon::Trash))
                }
            }))
        }))
    }
}

async fn list_markup(state: &WebState, notice: Option<&str>) -> Result<Markup, Box<Response>> {
    let (servers, credentials, connections) = tokio::try_join!(
        df_db::mcp_servers::list_mcp_servers(&state.pool),
        df_db::catalog::list_credential_refs(&state.pool),
        df_db::mcp_servers::connection_states(&state.pool)
    )
    .map_err(|e| Box::new(internal_error(&e)))?;
    Ok(region(&servers, &credentials, &connections, notice))
}

async fn list(State(state): State<WebState>, mut shell: Shell, session: Session) -> Response {
    // The toast of a connect that started here ("Connected") shows once on the page it returns to.
    shell.toast = crate::oauth_connect::take_toast(&session).await;
    match list_markup(&state, None).await {
        Ok(markup) => list_page("MCP servers", Nav::McpServers, &shell, markup),
        Err(response) => *response,
    }
}

// ---------------------------------------------------------------------------------------------
// Create, edit, delete
// ---------------------------------------------------------------------------------------------

async fn new(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to("/mcp-servers").into_response();
    }
    match df_db::catalog::list_credential_refs(&state.pool).await {
        Ok(credentials) => {
            let values = ServerForm::new_server(&state.secrets);
            let redirect_uri = form_redirect_uri(&state, &values.credential_id);
            modal(
                "New MCP server",
                server_form(
                    "/mcp-servers",
                    &values,
                    &FormErrors::default(),
                    &FormContext {
                        credentials: &credentials,
                        stores: &state.secrets,
                        redirect_uri,
                        editing: false,
                        connection: None,
                    },
                ),
            )
        }
        Err(e) => internal_error(&e),
    }
}

/// What the server form needs besides its values.
struct FormContext<'a> {
    credentials: &'a [CredentialRef],
    stores: &'a df_core::SecretStores,
    /// `<publicUrl>/oauth/callback/<credential-id>`; `None` without `publicUrl`.
    redirect_uri: Option<String>,
    editing: bool,
    /// The connection of the owned credential, for the state below "Authentication".
    connection: Option<&'a ServerConnection>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EditQuery {
    /// `detail`: opened on the owned credential's page.
    from: String,
}

async fn edit(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(query): Query<EditQuery>,
) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to("/mcp-servers").into_response();
    }
    let (record, credentials, connections, oauth) = match tokio::try_join!(
        df_db::mcp_servers::get_mcp_server(&state.pool, id),
        df_db::catalog::list_credential_refs(&state.pool),
        df_db::mcp_servers::connection_states(&state.pool),
        df_db::catalog::oauth_states(&state.pool)
    ) {
        Ok((Some(record), credentials, connections, oauth)) => {
            (record, credentials, connections, oauth)
        }
        Ok((None, ..)) => return not_found("The MCP server"),
        Err(e) => return internal_error(&e),
    };
    let mut values = ServerForm {
        return_to: query.from,
        ..ServerForm::from_record(&record, &state.secrets)
    };
    if record.owns_credential
        && let Some(stored) = oauth
            .iter()
            .find(|s| s.credential_id == record.input.credential_ref_id)
    {
        values = oauth::stored_values(values, stored, &state.secrets);
    }
    let redirect_uri = form_redirect_uri(&state, &values.credential_id);
    modal(
        "Edit MCP server",
        server_form(
            &format!("/mcp-servers/{id}"),
            &values,
            &FormErrors::default(),
            &FormContext {
                credentials: &credentials,
                stores: &state.secrets,
                redirect_uri,
                editing: true,
                connection: record
                    .owns_credential
                    .then(|| connections.get(&id))
                    .flatten(),
            },
        ),
    )
}

async fn create(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    form: Form<ServerForm>,
) -> Response {
    save(state, user, None, form.0).await
}

async fn update(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    Path(id): Path<Uuid>,
    form: Form<ServerForm>,
) -> Response {
    save(state, user, Some(id), form.0).await
}

async fn save(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    id: Option<Uuid>,
    mut form: ServerForm,
) -> Response {
    let credentials = match df_db::catalog::list_credential_refs(&state.pool).await {
        Ok(credentials) => credentials,
        Err(e) => return internal_error(&e),
    };
    let action = id.map_or_else(
        || "/mcp-servers".to_owned(),
        |id| format!("/mcp-servers/{id}"),
    );
    // The name of a stored server is not an input: the stored one stays.
    let mut stored = None;
    if let Some(id) = id {
        match df_db::mcp_servers::get_mcp_server(&state.pool, id).await {
            Ok(Some(record)) => {
                form.name.clone_from(&record.input.name);
                stored = Some(record);
            }
            Ok(None) => return not_found("The MCP server"),
            Err(e) => return internal_error(&e),
        }
    }
    let outcome = match validate(&form, &credentials, state.allow_plain_http, id.is_some()) {
        Ok(input) if form.is_oauth() => {
            let taken: Vec<&str> = credentials.iter().map(|c| c.name.as_str()).collect();
            oauth::save(&state, &user, id, stored.as_ref(), &form, &input, &taken).await
        }
        Ok(input) => save_token_server(&state, &user, id, &input).await,
        Err(errors) => Err(Failed::Errors(errors)),
    };
    let errors = match outcome {
        Ok(saved_server) => {
            // A form opened on an owned credential's page returns there.
            if form.return_to == "detail" && saved_server.owns_credential {
                return htmx_location(&format!(
                    "/credentials/{}",
                    saved_server.input.credential_ref_id
                ));
            }
            return match list_markup(&state, None).await {
                Ok(region) => saved(region),
                Err(response) => *response,
            };
        }
        Err(Failed::Response(response)) => return *response,
        Err(Failed::Errors(errors)) => errors,
    };
    let connections = match df_db::mcp_servers::connection_states(&state.pool).await {
        Ok(connections) => connections,
        Err(e) => return internal_error(&e),
    };
    // The redirect URI of the credential reference the form creates or owns stays the same.
    let owned = stored.as_ref().filter(|record| record.owns_credential);
    if let Some(owned) = owned {
        form.credential_id = owned.input.credential_ref_id.to_string();
    }
    let redirect_uri = form_redirect_uri(&state, &form.credential_id);
    invalid(server_form(
        &action,
        &form,
        &errors,
        &FormContext {
            credentials: &credentials,
            stores: &state.secrets,
            redirect_uri,
            editing: id.is_some(),
            connection: owned.and_then(|record| connections.get(&record.id)),
        },
    ))
}

/// Saves a server with "Token".
async fn save_token_server(
    state: &WebState,
    user: &CurrentUser,
    id: Option<Uuid>,
    input: &McpServerInput,
) -> Result<McpServerRecord, Failed> {
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    match df_db::mcp_servers::save_mcp_server(&state.pool, actor, id, input).await {
        Ok(saved) => Ok(saved),
        Err(DbError::NotFound(_)) => Err(Failed::Response(Box::new(not_found("The MCP server")))),
        Err(DbError::CredentialKind(message)) => {
            Err(Failed::Errors(single("credential_ref_id", message)))
        }
        Err(DbError::McpServer(conflict)) => {
            let field = match &conflict {
                McpServerConflict::Name(_) => "name",
                McpServerConflict::Credential(_) => "credential_ref_id",
                McpServerConflict::Changed(_) => "",
            };
            Err(Failed::Errors(single(field, conflict.message().to_owned())))
        }
        Err(e) => Err(Failed::Response(Box::new(internal_error(&e)))),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RemoveQuery {
    /// `credential`: the delete button of an owned credential's page; a success goes to the
    /// credentials list and a refusal shows in place.
    from: String,
}

async fn remove(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<Uuid>,
    Query(query): Query<RemoveQuery>,
) -> Response {
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    let notice = match df_db::mcp_servers::delete_mcp_server(&state.pool, actor, id).await {
        Ok(()) => None,
        Err(DbError::Conflict(message)) => Some(message),
        Err(DbError::NotFound(_)) => return not_found("The MCP server"),
        Err(e) => return internal_error(&e),
    };
    if query.from == "credential" {
        return match notice {
            None => htmx_location("/credentials"),
            Some(message) => {
                let alert = html! { span role="alert" { (message) } };
                (axum::http::StatusCode::CONFLICT, alert).into_response()
            }
        };
    }
    match list_markup(&state, notice.as_deref()).await {
        Ok(markup) => markup.into_response(),
        Err(response) => *response,
    }
}

#[cfg(test)]
mod tests;
