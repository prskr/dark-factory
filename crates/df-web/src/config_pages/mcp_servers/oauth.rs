//! The OAuth client of an MCP server form (`specs/mcp-servers`, "Authentication of a server",
//! design D3): the fields, the checks of a submitted form, discovery, registration and the save.
//! The server owns the credential reference that holds the client (D2).

use std::collections::HashSet;

use df_core::SecretRef;
use df_core::mcp::canonical_of;
use df_core::oauth_connect::{
    DiscoverRequest, Discovered, DiscoveryFailure, DiscoveryField, FirstTokenRequest,
    RegisterRequest, SecretAuth,
};
use df_db::DbError;
use df_db::catalog::{
    Actor, McpClientSecret, McpOAuthInput, OAuthState, OwnedOAuth, owned_credential_name,
};
use df_db::mcp_servers::{McpServerConflict, McpServerInput, McpServerRecord};
use df_db::oauth_clients::{self, GrantType, TokenEndpointAuth};
use maud::{Markup, html};
use url::Url;
use uuid::Uuid;

use super::ServerForm;
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::forms::{
    INPUT_CLASS, READONLY_INPUT_CLASS, SELECT_CLASS, described_by, field, field_label,
    invalid as invalid_attr, select_chevron,
};
use crate::components::{FormErrors, text_field};
use crate::config_pages::credentials::{
    NO_PUBLIC_URL, UriDisplay, client_secret_ref, redirect_uri_copy, scheme_part,
};
use crate::config_pages::{Failed, new_credential_id, single};
use crate::oauth_connect::redirect_uri;
use crate::responses::{internal_error, not_found};

const NEEDS_REGISTERED_CLIENT: &str =
    "Choose “Use a registered client” and register the redirect URI";
const REGISTER_HINT: &str = "For servers that offer dynamic client registration.";
const REGISTERED_HINT: &str = "A client you registered at the authorization server.";
const CLIENT_CREDENTIALS_HINT: &str = "For machine clients, such as an MCP gateway.";

/// What the "Client" radio buttons offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClientChoice {
    Register,
    Registered,
    ClientCredentials,
}

impl ClientChoice {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Register => "register",
            Self::Registered => "registered",
            Self::ClientCredentials => "client_credentials",
        }
    }

    /// An empty value is the default, "Register Dark Factory automatically".
    pub(super) fn from_form(value: &str) -> Option<Self> {
        match value {
            "" | "register" => Some(Self::Register),
            "registered" => Some(Self::Registered),
            "client_credentials" => Some(Self::ClientCredentials),
            _ => None,
        }
    }

    /// The client choice an `oauth` client was saved with.
    fn of_state(state: &OAuthState) -> Self {
        if state.grant_type == Some(GrantType::ClientCredentials) {
            Self::ClientCredentials
        } else if state.registered_automatically {
            Self::Register
        } else {
            Self::Registered
        }
    }
}

/// The text of `scopes` as the list of its words, each once.
fn split_scopes(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.split_whitespace()
        .filter(|scope| seen.insert(*scope))
        .map(str::to_owned)
        .collect()
}

/// `form` with the OAuth values of the stored client of the server's owned credential reference.
pub(super) fn stored_values(
    form: ServerForm,
    state: &OAuthState,
    stores: &df_core::SecretStores,
) -> ServerForm {
    let choice = ClientChoice::of_state(state);
    let with_client = choice != ClientChoice::Register;
    let (secret_scheme, secret_rest) = state
        .client_secret_ref
        .as_deref()
        .and_then(|text| SecretRef::parse(text).ok())
        .filter(|reference| stores.schemes().iter().any(|s| s == reference.scheme()))
        .map_or_else(
            || (stores.default_scheme().to_owned(), String::new()),
            |reference| {
                let scheme = reference.scheme().to_owned();
                let rest = reference
                    .as_str()
                    .strip_prefix(&format!("{scheme}://"))
                    .unwrap_or_default()
                    .to_owned();
                (scheme, rest)
            },
        );
    ServerForm {
        auth: "oauth".to_owned(),
        credential_id: state.credential_id.to_string(),
        client_choice: choice.as_str().to_owned(),
        authorization_server: if with_client {
            state.issuer.clone().unwrap_or_default()
        } else {
            String::new()
        },
        mcp_client_id: if with_client {
            state.client_id.clone().unwrap_or_default()
        } else {
            String::new()
        },
        client_auth: state
            .token_endpoint_auth
            .unwrap_or(TokenEndpointAuth::None)
            .as_str()
            .to_owned(),
        mcp_scopes: state.scopes.join(" "),
        mcp_secret_ref_scheme: secret_scheme,
        mcp_secret_ref_rest: secret_rest,
        ..form
    }
}

fn radio(values: &ServerForm, choice: ClientChoice, label: &str, hint: &str) -> Markup {
    let checked = ClientChoice::from_form(&values.client_choice) == Some(choice);
    let id = format!("client-{}", choice.as_str());
    html! {
        div class="space-y-1" {
            label class="inline-flex min-h-11 cursor-pointer items-center gap-2 text-sm font-medium" for=(id) {
                input id=(id) name="client_choice" type="radio" value=(choice.as_str()) x-model="client"
                    checked[checked] class="size-4 accent-accent-strong";
                (label)
            }
            p class="pl-6 text-xs text-faint" { (hint) }
        }
    }
}

/// The sub-fields of the client choices "Use a registered client" and "Client credentials": the
/// authorization server, the client ID, the client authentication and the client secret. Only the
/// block of the chosen option is shown, below it, indented.
fn sub_fields(values: &ServerForm, errors: &FormErrors, stores: &df_core::SecretStores) -> Markup {
    let choice = ClientChoice::from_form(&values.client_choice).unwrap_or(ClientChoice::Register);
    let auth_options: [(&str, &str); 3] = [
        ("client_secret_basic", "Client secret (HTTP Basic)"),
        ("client_secret_post", "Client secret (form post)"),
        ("none", "None (public client)"),
    ];
    let secret_shown = choice == ClientChoice::ClientCredentials || values.client_auth != "none";
    let secret_border = if errors.get("mcp_secret_ref_rest").is_some() {
        "border-failed"
    } else {
        "border-border-strong"
    };
    html! {
        div id="mcp-sub-fields" x-data="mcpSubFields" class="max-w-[25.5rem] space-y-4 pl-6"
            x-show="client !== 'register'"
            style=[(choice == ClientChoice::Register).then_some("display: none")] {
            (text_field("Authorization server", "authorization_server", &values.authorization_server, errors, None))
            (text_field("Client ID", "mcp_client_id", &values.mcp_client_id, errors, None))
            div class="space-y-1" {
                (field_label("client_auth", "Client authentication"))
                div class="relative" {
                    select id="client_auth" name="client_auth" x-model="auth" class={(INPUT_CLASS) " " (SELECT_CLASS)} {
                        @for (value, label) in auth_options {
                            option value=(value) selected[values.client_auth == value]
                                x-show={@if value == "none" { "client === 'registered'" } @else { "true" }}
                                { (label) }
                        }
                    }
                    (select_chevron())
                }
            }
            div class="space-y-1" x-show="client === 'client_credentials' || auth !== 'none'"
                style=[(!secret_shown).then_some("display: none")] {
                (field_label("mcp_secret_ref_rest", "Client secret"))
                div class={"flex min-h-11 items-stretch overflow-hidden rounded-lg border bg-panel lg:min-h-10 " (secret_border)} {
                    (scheme_part("mcp_secret_ref_scheme", &values.mcp_secret_ref_scheme, stores))
                    input id="mcp_secret_ref_rest" name="mcp_secret_ref_rest" type="text" value=(values.mcp_secret_ref_rest)
                        aria-invalid=[invalid_attr("mcp_secret_ref_rest", errors)]
                        aria-describedby="mcp_secret_ref_rest-hint"
                        class="min-w-0 flex-1 border-0 bg-transparent px-3 font-mono text-base text-text";
                }
                p id="mcp_secret_ref_rest-hint" class="text-xs text-faint" { "Sent only to the authorization server above." }
                @if let Some(error) = errors.get("mcp_secret_ref_rest").filter(|error| !error.is_empty()) {
                    p id="mcp_secret_ref_rest-error" class="text-sm text-failed" role="alert" { (error) }
                }
            }
        }
    }
}

/// The OAuth fields of the server form, in the order of the spec: "Client" with its sub-fields,
/// "Scopes (optional)" and the read-only "Redirect URI". Alpine shows the block with "OAuth".
pub(super) fn fields(
    values: &ServerForm,
    errors: &FormErrors,
    stores: &df_core::SecretStores,
    redirect: Option<&str>,
) -> Markup {
    let choice = ClientChoice::from_form(&values.client_choice).unwrap_or(ClientChoice::Register);
    let uri = redirect.unwrap_or(NO_PUBLIC_URL);
    let sub = sub_fields(values, errors, stores);
    html! {
        div x-show="oauth" style=[(!values.is_oauth()).then_some("display: none")] class="space-y-4 md:col-span-2" {
            input type="hidden" name="credential_id" value=(values.credential_id);
            // The sub-fields sit below the chosen option: the server renders them in its slot and
            // Alpine moves them into the slot of the option chosen later.
            fieldset class="space-y-2" {
                legend class="text-sm font-medium" { "Client" }
                (radio(values, ClientChoice::Register, "Register Dark Factory automatically", REGISTER_HINT))
                (radio(values, ClientChoice::Registered, "Use a registered client", REGISTERED_HINT))
                div id="slot-registered" data-client-slot="registered" {
                    @if choice != ClientChoice::ClientCredentials { (sub) }
                }
                (radio(values, ClientChoice::ClientCredentials, "Client credentials (no sign-in)", CLIENT_CREDENTIALS_HINT))
                div id="slot-client-credentials" data-client-slot="client_credentials" {
                    @if choice == ClientChoice::ClientCredentials { (sub) }
                }
                @if let Some(error) = errors.get("client_choice").filter(|error| !error.is_empty()) {
                    p id="client_choice-error" class="text-sm text-failed" role="alert" { (error) }
                }
            }
            (field("Scopes (optional)", "mcp_scopes", errors,
                Some("Leave empty to request what the server asks for."),
                html! {
                    input id="mcp_scopes" name="mcp_scopes" type="text" value=(values.mcp_scopes)
                        placeholder="e.g. read write"
                        aria-describedby=[described_by("mcp_scopes", true, errors)]
                        class={(INPUT_CLASS) " font-mono"};
                }))
            div class="space-y-1" x-show="client !== 'client_credentials'"
                style=[(choice == ClientChoice::ClientCredentials).then_some("display: none")] {
                (field_label("redirect-uri-mcp", "Redirect URI"))
                (redirect_uri_copy(redirect, html! {
                    input id="redirect-uri-mcp" type="text" readonly value=(uri) class=(READONLY_INPUT_CLASS);
                }, UriDisplay::Field))
                p class="text-xs text-faint" { "Register this URI when you register a client yourself." }
            }
        }
    }
}

/// The fields of a submitted OAuth form, checked for their shape.
struct Entered {
    url: Url,
    name: String,
    choice: ClientChoice,
    private_network: bool,
    authorization_server: Option<String>,
    client_id: String,
    auth: TokenEndpointAuth,
    secret_ref: Option<SecretRef>,
    scopes: Vec<String>,
}

/// Checks the shape of the OAuth fields of `form`; no request is made. `url` is the validated
/// server URL.
fn entered(form: &ServerForm, url: Url, state: &WebState) -> Result<Entered, FormErrors> {
    let mut errors = FormErrors::default();
    let choice = ClientChoice::from_form(&form.client_choice);
    if choice.is_none() {
        errors.add("client_choice", "Choose how the client is registered.");
    }
    let choice = choice.unwrap_or(ClientChoice::Register);
    let auth = match (choice, form.client_auth.as_str()) {
        (ClientChoice::Register, _) | (ClientChoice::Registered, "none") => TokenEndpointAuth::None,
        (_, "client_secret_post") => TokenEndpointAuth::Post,
        (_, "" | "client_secret_basic") => TokenEndpointAuth::Basic,
        _ => {
            errors.add("client_auth", "Choose one of the offered authentications.");
            TokenEndpointAuth::None
        }
    };
    let with_client = choice != ClientChoice::Register;
    let client_id = form.mcp_client_id.trim().to_owned();
    let authorization_server = form.authorization_server.trim();
    let secret_ref = if with_client && auth != TokenEndpointAuth::None {
        match client_secret_ref(&mut errors, &form.mcp_secret_input(), &state.secrets) {
            Ok(None) => {
                errors.add("mcp_secret_ref_rest", "Enter the client secret reference.");
                None
            }
            Ok(secret) => secret,
            Err(_reported) => None,
        }
    } else {
        None
    };
    if with_client && client_id.is_empty() {
        errors.add("mcp_client_id", "Enter the client ID.");
    }
    if with_client && auth != TokenEndpointAuth::None && authorization_server.is_empty() {
        errors.add(
            "authorization_server",
            "Enter the authorization server the client secret belongs to.",
        );
    }
    errors.into_result(Entered {
        url,
        name: form.name.trim().to_owned(),
        choice,
        private_network: !form.private_network.is_empty(),
        authorization_server: (with_client && !authorization_server.is_empty())
            .then(|| authorization_server.to_owned()),
        client_id,
        auth,
        secret_ref,
        scopes: split_scopes(&form.mcp_scopes),
    })
}

/// The field of the server form a discovery failure shows at.
fn failure_field(failure: &DiscoveryFailure, entered: &Entered) -> &'static str {
    match failure.field {
        DiscoveryField::AuthorizationServer if entered.authorization_server.is_some() => {
            "authorization_server"
        }
        // Without an entered server the person can only change the MCP server URL.
        DiscoveryField::Url | DiscoveryField::AuthorizationServer => "url",
        DiscoveryField::Client => "client_choice",
    }
}

/// The authentication of a client that has a secret; HTTP Basic where the client has none.
fn secret_auth(auth: TokenEndpointAuth) -> SecretAuth {
    auth.with_secret().unwrap_or(SecretAuth::Basic)
}

/// The client of a saved credential that the form leaves as it is: the stored client with the new
/// "Private network" and client secret reference; `None` when discovery has to run again.
fn unchanged(
    entered: &Entered,
    stored: &OAuthState,
    client: &oauth_clients::Client,
) -> Option<McpOAuthInput> {
    let same_choice = ClientChoice::of_state(stored) == entered.choice;
    let same_client = entered.choice == ClientChoice::Register
        || (entered.client_id == client.client_id
            && entered
                .authorization_server
                .as_ref()
                .is_none_or(|server| *server == client.issuer));
    let same_url =
        canonical_of(entered.url.as_ref()) == client.resource.as_deref().and_then(canonical_of);
    if entered.choice == ClientChoice::ClientCredentials
        || !same_choice
        || !same_client
        || !same_url
        || entered.scopes != client.scopes
    {
        return None;
    }
    let (secret, auth) = match entered.choice {
        ClientChoice::Register => (McpClientSecret::Unchanged, client.auth),
        _ => (
            entered
                .secret_ref
                .clone()
                .map_or(McpClientSecret::None, McpClientSecret::Reference),
            entered.auth,
        ),
    };
    Some(McpOAuthInput {
        resource: client.resource.clone()?,
        issuer: client.issuer.clone(),
        authorization_endpoint: client.authorization_endpoint.clone(),
        token_endpoint: client.token_endpoint.clone(),
        client_id: client.client_id.clone(),
        scopes: client.scopes.clone(),
        grant_type: GrantType::AuthorizationCode,
        auth,
        secret,
        block_private_addresses: !entered.private_network,
        registered_automatically: stored.registered_automatically,
    })
}

/// The state and client of the OAuth credential reference `owned` that the server owns.
async fn stored_of(
    state: &WebState,
    owned: Option<Uuid>,
) -> Result<Option<(OAuthState, oauth_clients::Client)>, Failed> {
    let Some(owned) = owned else {
        return Ok(None);
    };
    let internal =
        |error: &dyn std::fmt::Display| Failed::Response(Box::new(internal_error(error)));
    let states = df_db::catalog::oauth_states(&state.pool)
        .await
        .map_err(|e| internal(&e))?;
    let client = oauth_clients::get_by_credential(&state.pool, owned)
        .await
        .map_err(|e| internal(&e))?;
    Ok(states
        .into_iter()
        .find(|s| s.credential_id == owned)
        .zip(client))
}

/// Saves the server `input` (URL and name validated) with "OAuth": steps 1 to 4 of design D3.
pub(super) async fn save(
    state: &WebState,
    user: &CurrentUser,
    id: Option<Uuid>,
    record: Option<&McpServerRecord>,
    form: &ServerForm,
    input: &McpServerInput,
    taken_names: &[&str],
) -> Result<McpServerRecord, Failed> {
    let url = Url::parse(&input.url)
        .map_err(|_invalid| Failed::Errors(single("url", "Enter a valid URL.".to_owned())))?;
    let entered = entered(form, url, state).map_err(Failed::Errors)?;
    let owned_id = record
        .filter(|record| record.owns_credential)
        .map(|record| record.input.credential_ref_id);
    let credential_id = if let Some(owned) = owned_id {
        owned
    } else {
        let credential = owned_credential_name(&entered.name);
        if taken_names.contains(&credential.as_str()) {
            return Err(Failed::Errors(single(
                "name",
                format!("A credential reference named `{credential}` already exists."),
            )));
        }
        new_credential_id(state, &form.credential_id).await?
    };
    let stored = stored_of(state, owned_id).await?;
    let client = if let Some(client) = stored
        .as_ref()
        .and_then(|(row, client)| unchanged(&entered, row, client))
    {
        client
    } else {
        discover_and_register(state, &entered, credential_id).await?
    };
    let tokens = if entered.choice == ClientChoice::ClientCredentials {
        Some(first_token(state, &client).await?)
    } else {
        None
    };
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    let owned = OwnedOAuth {
        new_credential_id: credential_id,
        client,
        expected_generation: stored.map(|(_, client)| client.generation),
        tokens: tokens.as_ref(),
    };
    match df_db::mcp_servers::save_oauth_mcp_server(
        &state.pool,
        &state.data_keys,
        actor,
        id,
        input,
        owned,
    )
    .await
    {
        Ok(saved) => Ok(saved),
        Err(DbError::NotFound(_)) => Err(Failed::Response(Box::new(not_found("The MCP server")))),
        Err(DbError::McpServer(McpServerConflict::Name(message))) => {
            Err(Failed::Errors(single("name", message)))
        }
        Err(DbError::McpServer(conflict)) => {
            Err(Failed::Errors(single("", conflict.message().to_owned())))
        }
        Err(error) => Err(Failed::Response(Box::new(internal_error(&error)))),
    }
}

/// Steps 1 to 4 of design D4 of `mcp-oauth-servers` for a client the form changes.
async fn discover_and_register(
    state: &WebState,
    entered: &Entered,
    credential_id: Uuid,
) -> Result<McpOAuthInput, Failed> {
    let discovered = state
        .oauth
        .discover(&DiscoverRequest {
            url: entered.url.clone(),
            private_network: entered.private_network,
            authorization_server: entered.authorization_server.clone(),
            scopes: entered.scopes.clone(),
            client_credentials_auth: (entered.choice == ClientChoice::ClientCredentials)
                .then(|| secret_auth(entered.auth)),
        })
        .await
        .map_err(|failure| {
            Failed::Errors(single(failure_field(&failure, entered), failure.message))
        })?;
    let base = McpOAuthInput {
        resource: discovered.resource.clone(),
        issuer: discovered.issuer.clone(),
        authorization_endpoint: discovered.authorization_endpoint.clone(),
        token_endpoint: discovered.token_endpoint.clone(),
        client_id: entered.client_id.clone(),
        scopes: discovered.scopes.clone(),
        grant_type: GrantType::AuthorizationCode,
        auth: entered.auth,
        secret: entered
            .secret_ref
            .clone()
            .map_or(McpClientSecret::None, McpClientSecret::Reference),
        block_private_addresses: !entered.private_network,
        registered_automatically: false,
    };
    match entered.choice {
        ClientChoice::Registered => Ok(base),
        ClientChoice::Register => register(state, discovered, base, credential_id).await,
        ClientChoice::ClientCredentials => Ok(McpOAuthInput {
            authorization_endpoint: None,
            grant_type: GrantType::ClientCredentials,
            ..base
        }),
    }
}

/// Registers Dark Factory with the redirect URI of the credential reference being created.
async fn register(
    state: &WebState,
    discovered: Discovered,
    base: McpOAuthInput,
    credential_id: Uuid,
) -> Result<McpOAuthInput, Failed> {
    let at_client = |message: String| Failed::Errors(single("client_choice", message));
    let Some(redirect) = redirect_uri(state, credential_id) else {
        return Err(at_client(NO_PUBLIC_URL.to_owned()));
    };
    let Some(endpoint) = discovered.registration_endpoint.clone() else {
        return Err(at_client(format!(
            "The authorization server offers no client registration. {NEEDS_REGISTERED_CLIENT} {redirect} there."
        )));
    };
    let registered = state
        .oauth
        .register(&RegisterRequest {
            endpoint,
            redirect_uri: redirect,
            scopes: discovered.scopes,
            private_network: !base.block_private_addresses,
        })
        .await
        .map_err(|failure| at_client(failure.message))?;
    let (secret, auth) = match registered.secret {
        Some((secret, method)) => (
            McpClientSecret::Registered(secret),
            TokenEndpointAuth::from(method),
        ),
        None => (McpClientSecret::None, TokenEndpointAuth::None),
    };
    Ok(McpOAuthInput {
        client_id: registered.client_id,
        auth,
        secret,
        registered_automatically: true,
        ..base
    })
}

/// The first token of a client credentials save, requested before the transaction.
async fn first_token(
    state: &WebState,
    input: &McpOAuthInput,
) -> Result<df_db::oauth_grants::TokenSet, Failed> {
    let McpClientSecret::Reference(secret_ref) = &input.secret else {
        return Err(Failed::Errors(single(
            "mcp_secret_ref_rest",
            "Enter the client secret reference.".to_owned(),
        )));
    };
    state
        .oauth
        .client_credentials_token(&FirstTokenRequest {
            token_endpoint: input.token_endpoint.clone(),
            client_id: input.client_id.clone(),
            auth: secret_auth(input.auth),
            secret_ref: secret_ref.clone(),
            resource: input.resource.clone(),
            scopes: input.scopes.clone(),
            private_network: !input.block_private_addresses,
        })
        .await
        .map_err(|error| {
            // The text shows once below the client fields; the two fields get the border.
            let mut errors = single("client_choice", error.to_string());
            errors.add("mcp_client_id", "");
            errors.add("mcp_secret_ref_rest", "");
            Failed::Errors(errors)
        })
}
