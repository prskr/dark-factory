//! The credential form kind "MCP server OAuth" (`specs/configuration-management`, design D4, D6
//! and D12): the fields, the checks of a submitted form, discovery, registration and the save.

use std::collections::HashSet;

use df_core::SecretRef;
use df_core::mcp::{canonical_of, validate_url};
use df_core::oauth_connect::{
    DiscoverRequest, Discovered, DiscoveryFailure, DiscoveryField, FirstTokenRequest,
    RegisterRequest, SecretAuth,
};
use df_db::DbError;
use df_db::catalog::{
    ADMIN_ROLE, Actor, McpClientSecret, McpOAuthInput, McpOAuthRefusal, OAuthState,
    save_mcp_oauth_credential, store_client_credentials_grant,
};
use df_db::oauth_clients::{self, GrantType, TokenEndpointAuth};
use maud::{Markup, html};
use url::Url;
use uuid::Uuid;

use super::{
    CredentialForm, Failed, client_secret_ref, conflict, redirect_uri_copy, required, single,
};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::forms::{
    INPUT_CLASS, READONLY_INPUT_CLASS, described_by, field, field_label, invalid as invalid_attr,
};
use crate::components::{FormErrors, text_field};
use crate::oauth_connect::redirect_uri;

/// The form value of the kind; the stored kind is `oauth`.
pub(super) const KIND: &str = "mcp-oauth";
/// The label of the kind in the select and on the credential's page.
pub(crate) const KIND_LABEL: &str = "MCP server OAuth";
const KIND_FIXED: &str = "Create a new credential reference for another kind.";
const NEEDS_REGISTERED_CLIENT: &str =
    "Choose “Use a registered client” and register the redirect URI";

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
    fn from_form(value: &str) -> Option<Self> {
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

/// The values of the form of a stored MCP server OAuth credential reference.
pub(super) fn stored_values(values: CredentialForm, state: &OAuthState) -> CredentialForm {
    let choice = ClientChoice::of_state(state);
    CredentialForm {
        kind: KIND.to_owned(),
        mcp_url: state.resource.clone().unwrap_or_default(),
        private_network: if state.private_network { "on" } else { "" }.to_owned(),
        client_choice: choice.as_str().to_owned(),
        authorization_server: if choice == ClientChoice::Register {
            String::new()
        } else {
            state.issuer.clone().unwrap_or_default()
        },
        mcp_client_id: if choice == ClientChoice::Register {
            String::new()
        } else {
            state.client_id.clone().unwrap_or_default()
        },
        client_auth: state
            .token_endpoint_auth
            .unwrap_or(TokenEndpointAuth::None)
            .as_str()
            .to_owned(),
        mcp_scopes: state.scopes.join(" "),
        ..values
    }
}

const REGISTER_HINT: &str = "For servers that offer dynamic client registration.";
const REGISTERED_HINT: &str = "A client you registered at the authorization server.";
const CLIENT_CREDENTIALS_HINT: &str = "For machine clients, such as an MCP gateway.";
const PRIVATE_NETWORK_HINT: &str = "Allow the MCP server and its authorization server on private addresses. Only for servers in networks you control.";
const PRIVATE_NETWORK_HINT_READONLY: &str = "Only admins change this. Allows the MCP server and its authorization server on private addresses.";

fn radio(values: &CredentialForm, choice: ClientChoice, label: &str, hint: &str) -> Markup {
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
/// block of the chosen option is shown, below it and indented.
fn sub_fields(
    values: &CredentialForm,
    errors: &FormErrors,
    stores: &df_core::SecretStores,
) -> Markup {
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
        div id="mcp-sub-fields" x-data="mcpSubFields" class="space-y-4 pl-6"
            x-show="client !== 'register'"
            style=[(choice == ClientChoice::Register).then_some("display: none")] {
            (text_field("Authorization server", "authorization_server", &values.authorization_server, errors, None))
            (text_field("Client ID", "mcp_client_id", &values.mcp_client_id, errors, None))
            div class="space-y-1" {
                (field_label("client_auth", "Client authentication"))
                select id="client_auth" name="client_auth" x-model="auth" class=(INPUT_CLASS) {
                    @for (value, label) in auth_options {
                        option value=(value) selected[values.client_auth == value]
                            x-show={@if value == "none" { "client === 'registered'" } @else { "true" }}
                            { (label) }
                    }
                }
            }
            div class="space-y-1" x-show="client === 'client_credentials' || auth !== 'none'"
                style=[(!secret_shown).then_some("display: none")] {
                (field_label("mcp_secret_ref_rest", "Client secret"))
                div class={"flex min-h-11 items-stretch overflow-hidden rounded-lg border bg-panel lg:min-h-10 " (secret_border)} {
                    (super::scheme_part("mcp_secret_ref_scheme", &values.mcp_secret_ref_scheme, stores))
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

/// The fields of the kind: URL, "Private network" and "Client" with its sub-fields.
pub(super) fn fields(
    values: &CredentialForm,
    errors: &FormErrors,
    admin: bool,
    stores: &df_core::SecretStores,
) -> Markup {
    let active = values.kind == KIND;
    let choice = ClientChoice::from_form(&values.client_choice).unwrap_or(ClientChoice::Register);
    let private_on = !values.private_network.is_empty();
    let sub = sub_fields(values, errors, stores);
    html! {
        div x-show={"kind === '" (KIND) "'"} style=[(!active).then_some("display: none")] class="space-y-4" {
            (field("MCP server URL", "mcp_url", errors,
                Some("MCP Streamable HTTP endpoint. Saving discovers its authorization server."),
                html! {
                    input id="mcp_url" name="mcp_url" type="text" value=(values.mcp_url)
                        placeholder="https://mcp.example.com/mcp"
                        aria-invalid=[invalid_attr("mcp_url", errors)]
                        aria-describedby=[described_by("mcp_url", true, errors)]
                        class={(INPUT_CLASS) " font-mono"};
                }))
            div class="space-y-1" {
                label class={"inline-flex min-h-11 items-center gap-2 text-sm font-medium " @if admin { "cursor-pointer" } @else { "opacity-60" }} for="private_network" {
                    // A disabled checkbox is not submitted: the save keeps the stored value.
                    input id="private_network" name="private_network" type="checkbox" value="on"
                        checked[private_on] disabled[!admin]
                        aria-invalid=[invalid_attr("private_network", errors)]
                        aria-describedby="private_network-hint"
                        class="size-4 accent-accent-strong";
                    "Private network"
                }
                p id="private_network-hint" class={"text-xs text-faint" @if !admin { " opacity-60" }} {
                    @if admin { (PRIVATE_NETWORK_HINT) } @else { (PRIVATE_NETWORK_HINT_READONLY) }
                }
                @if let Some(error) = errors.get("private_network") {
                    p id="private_network-error" class="text-sm text-failed" role="alert" { (error) }
                }
            }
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
        }
    }
}

/// The scopes and the redirect URI to register, after the client secret.
pub(super) fn scopes_and_redirect(
    values: &CredentialForm,
    errors: &FormErrors,
    redirect: Option<&str>,
) -> Markup {
    let active = values.kind == KIND;
    let uri = redirect.unwrap_or(super::NO_PUBLIC_URL);
    html! {
        div x-show={"kind === '" (KIND) "'"} style=[(!active).then_some("display: none")] class="space-y-4" {
            (field("Scopes (optional)", "mcp_scopes", errors,
                Some("Leave empty to request what the server asks for."),
                html! {
                    input id="mcp_scopes" name="mcp_scopes" type="text" value=(values.mcp_scopes)
                        placeholder="e.g. read write"
                        aria-describedby=[described_by("mcp_scopes", true, errors)]
                        class={(INPUT_CLASS) " font-mono"};
                }))
            div class="space-y-1" x-show="client !== 'client_credentials'"
                style=[(values.client_choice == ClientChoice::ClientCredentials.as_str()).then_some("display: none")] {
                (field_label("redirect-uri-mcp", "Redirect URI"))
                (redirect_uri_copy(redirect, html! {
                    input id="redirect-uri-mcp" type="text" readonly value=(uri) class=(READONLY_INPUT_CLASS);
                }))
                p class="text-xs text-faint" { "Register this URI when you register a client yourself." }
            }
        }
    }
}

/// The fields of a submitted form, checked for their shape.
struct Entered {
    name: String,
    url: Url,
    choice: ClientChoice,
    private_network: bool,
    authorization_server: Option<String>,
    client_id: String,
    auth: TokenEndpointAuth,
    secret_ref: Option<SecretRef>,
    scopes: Vec<String>,
}

/// Checks the shape of the submitted form; no request is made.
fn entered(form: &CredentialForm, state: &WebState) -> Result<Entered, FormErrors> {
    let mut errors = FormErrors::default();
    let name = required(&mut errors, "name", &form.name, "Name");
    let url = match validate_url(form.mcp_url.trim(), state.allow_plain_http) {
        Ok(url) => Some(url),
        Err(error) => {
            errors.add("mcp_url", error.to_string());
            None
        }
    };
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
    let url = url.ok_or_else(|| errors.clone())?;
    errors.into_result(Entered {
        name,
        url,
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

fn failure_field(failure: &DiscoveryFailure, entered: &Entered) -> &'static str {
    match failure.field {
        DiscoveryField::AuthorizationServer if entered.authorization_server.is_some() => {
            "authorization_server"
        }
        // Without an entered server the person can only change the MCP server URL.
        DiscoveryField::Url | DiscoveryField::AuthorizationServer => "mcp_url",
        DiscoveryField::Client => "client_choice",
    }
}

/// The authentication of a client that has a secret; HTTP Basic where the client has none.
fn secret_auth(auth: TokenEndpointAuth) -> SecretAuth {
    auth.with_secret().unwrap_or(SecretAuth::Basic)
}

/// The client of a saved credential that the form leaves as it is: the stored client with the
/// new "Private network" and client secret reference.
fn unchanged(
    entered: &Entered,
    stored: &OAuthState,
    client: &oauth_clients::Client,
    private_network: bool,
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
        name: entered.name.clone(),
        resource: client.resource.clone()?,
        issuer: client.issuer.clone(),
        authorization_endpoint: client.authorization_endpoint.clone(),
        token_endpoint: client.token_endpoint.clone(),
        client_id: client.client_id.clone(),
        scopes: client.scopes.clone(),
        grant_type: GrantType::AuthorizationCode,
        auth,
        secret,
        block_private_addresses: !private_network,
        registered_automatically: stored.registered_automatically,
    })
}

/// Saves the form: discovery, registration or the first token before the transaction.
pub(super) async fn save(
    state: &WebState,
    user: &CurrentUser,
    id: Option<Uuid>,
    form: &CredentialForm,
) -> Result<Uuid, Failed> {
    let entered = entered(form, state).map_err(Failed::Errors)?;
    // The form checks the role first, for its field messages and before any request to the
    // servers; `df_db::catalog::save_mcp_oauth_credential` enforces the same rule on save.
    let admin = user.has_role(ADMIN_ROLE);
    let stored = stored_of(state, id).await?;
    let private_network = effective_private_network(&entered, stored.as_ref(), admin)?;
    let mut left_as_it_is = None;
    if let Some((row, client)) = &stored {
        let same_url =
            canonical_of(entered.url.as_ref()) == client.resource.as_deref().and_then(canonical_of);
        if !admin && row.private_network && !same_url {
            return Err(Failed::Errors(single(
                "mcp_url",
                McpOAuthRefusal::UrlWhilePrivate.message(),
            )));
        }
        left_as_it_is = unchanged(&entered, row, client, private_network);
    }
    let input = match left_as_it_is {
        Some(input) => input,
        None => discover_and_register(state, &entered, private_network).await?,
    };
    store(state, user, id, input, entered.choice).await
}

/// The state and client of the stored reference an edit changes; an error for a reference that
/// is not an MCP server OAuth credential.
async fn stored_of(
    state: &WebState,
    id: Option<Uuid>,
) -> Result<Option<(OAuthState, oauth_clients::Client)>, Failed> {
    let Some(id) = id else {
        return Ok(None);
    };
    let internal = |error: &dyn std::fmt::Display| {
        Failed::Response(Box::new(crate::responses::internal_error(error)))
    };
    let states = df_db::catalog::oauth_states(&state.pool)
        .await
        .map_err(|e| internal(&e))?;
    let client = oauth_clients::get_by_credential(&state.pool, id)
        .await
        .map_err(|e| internal(&e))?;
    match (states.into_iter().find(|s| s.credential_id == id), client) {
        (Some(row), Some(client)) if client.is_mcp_server_oauth() => Ok(Some((row, client))),
        _ => match df_db::catalog::get_credential_ref(&state.pool, id).await {
            Ok(Some(_)) => Err(Failed::Errors(single("kind", KIND_FIXED.to_owned()))),
            Ok(None) => Err(Failed::Response(Box::new(crate::responses::not_found(
                "The credential reference",
            )))),
            Err(e) => Err(internal(&e)),
        },
    }
}

/// The value of "Private network" a save stores: an admin's choice; for a board member the
/// stored value (a new credential has it off), and a form that turns it on is refused.
fn effective_private_network(
    entered: &Entered,
    stored: Option<&(OAuthState, oauth_clients::Client)>,
    admin: bool,
) -> Result<bool, Failed> {
    if admin {
        return Ok(entered.private_network);
    }
    let was_on = stored.is_some_and(|(row, _)| row.private_network);
    if entered.private_network && !was_on {
        return Err(Failed::Errors(single(
            "private_network",
            McpOAuthRefusal::PrivateNetwork.message(),
        )));
    }
    Ok(was_on)
}

/// Steps 1 to 4 of design D4 (and the first token of D12) for a client the form changes.
async fn discover_and_register(
    state: &WebState,
    entered: &Entered,
    private_network: bool,
) -> Result<McpOAuthInput, Failed> {
    let discovered = state
        .oauth
        .discover(&DiscoverRequest {
            url: entered.url.clone(),
            private_network,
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
        name: entered.name.clone(),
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
        block_private_addresses: !private_network,
        registered_automatically: false,
    };
    match entered.choice {
        ClientChoice::Registered => Ok(base),
        ClientChoice::Register => register(state, discovered, base, private_network).await,
        ClientChoice::ClientCredentials => Ok(McpOAuthInput {
            authorization_endpoint: None,
            grant_type: GrantType::ClientCredentials,
            ..base
        }),
    }
}

async fn register(
    state: &WebState,
    discovered: Discovered,
    base: McpOAuthInput,
    private_network: bool,
) -> Result<McpOAuthInput, Failed> {
    let redirect = redirect_uri(state);
    let no_registration = |redirect: &str| {
        Failed::Errors(single(
            "client_choice",
            format!(
                "The authorization server offers no client registration. {NEEDS_REGISTERED_CLIENT} {redirect} there."
            ),
        ))
    };
    let (Some(endpoint), Some(redirect)) = (discovered.registration_endpoint.clone(), redirect)
    else {
        return Err(match redirect_uri(state) {
            Some(redirect) => no_registration(&redirect),
            None => Failed::Errors(single("client_choice", super::NO_PUBLIC_URL.to_owned())),
        });
    };
    let registered = state
        .oauth
        .register(&RegisterRequest {
            endpoint,
            redirect_uri: redirect,
            scopes: discovered.scopes,
            private_network,
        })
        .await
        .map_err(|failure| Failed::Errors(single("client_choice", failure.message)))?;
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

/// Writes `input`; for client credentials the first token is requested before.
async fn store(
    state: &WebState,
    user: &CurrentUser,
    id: Option<Uuid>,
    input: McpOAuthInput,
    choice: ClientChoice,
) -> Result<Uuid, Failed> {
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    let saved = if choice == ClientChoice::ClientCredentials {
        let McpClientSecret::Reference(secret_ref) = &input.secret else {
            return Err(Failed::Errors(single(
                "mcp_secret_ref_rest",
                "Enter the client secret reference.".to_owned(),
            )));
        };
        let tokens = state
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
            })?;
        store_client_credentials_grant(&state.pool, &state.data_keys, actor, id, input, &tokens)
            .await
    } else {
        save_mcp_oauth_credential(&state.pool, &state.data_keys, actor, id, input).await
    };
    match saved {
        Ok(saved) => Ok(saved.id.as_uuid()),
        Err(DbError::NotFound(_)) => Err(Failed::Response(Box::new(crate::responses::not_found(
            "The credential reference",
        )))),
        Err(DbError::CredentialKind(message)) => Err(Failed::Errors(single("kind", message))),
        Err(DbError::McpOAuth(refusal)) => Err(Failed::Errors(single(
            match refusal {
                McpOAuthRefusal::PrivateNetwork => "private_network",
                McpOAuthRefusal::UrlWhilePrivate | McpOAuthRefusal::UrlOfUsedCredential(_) => {
                    "mcp_url"
                }
            },
            refusal.message(),
        ))),
        Err(error) => {
            let mut errors = FormErrors::default();
            match conflict(&mut errors, "name", error) {
                Some(response) => Err(Failed::Response(Box::new(response))),
                None => Err(Failed::Errors(errors)),
            }
        }
    }
}
