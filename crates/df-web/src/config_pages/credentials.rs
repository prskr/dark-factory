//! Credential reference pages (`specs/configuration-management/spec.md`): the list and the form
//! with its kind, its scheme choice and the check against the store of the scheme (ADR-0067).

use axum::extract::{Form, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Extension, Router};
use df_core::{ApiUrl, CredentialKind, CredentialKindName, CredentialRef, ForgeKind, SecretRef};
use df_db::DbError;
use df_db::catalog::{Actor, CredentialRefInput, OAuthCredentialInput, OAuthState};
use maud::{Markup, html};
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failed, conflict, create_button, form_footer, form_redirect_uri, list_header_with_subtitle,
    list_page, modal, new_credential_id, required, saved, single,
};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::forms::{
    INPUT_CLASS, READONLY_INPUT_CLASS, described_by, field, field_label, invalid as invalid_attr,
};
use crate::components::{
    Cell, FormErrors, ICON_BUTTON_CLASS, Icon, Tone, actions_cell, chip, data_table, empty_panel,
    entry_button_with_chip, entry_tr, form_error, icon, name_cell, separator, text_field, th,
    tone_badge,
};
use crate::htmx::Region;
use crate::layout::{Nav, Shell};
use crate::project_webhook::copy_button;
use crate::responses::{htmx_location, internal_error, invalid, not_found};

const WHOLE_NUMBER: &str = "Enter a whole number above 0.";
const API_URL_CHOICE: &str = "Choose one of the offered API URLs.";
/// The page text of an MCP server OAuth reference that no server owns.
pub(super) const UNOWNED_TEXT: &str =
    "Not owned by an MCP server; delete it, or create the MCP server with OAuth.";

pub(super) fn routes() -> Router<WebState> {
    Router::new()
        .route(
            "/credentials",
            get(credentials_list).post(credential_create),
        )
        .route("/credentials/new", get(credential_new))
        .route(
            "/credentials/{id}",
            get(super::credential_detail::credential_detail)
                .post(credential_update)
                .delete(credential_delete),
        )
        .route("/credentials/{id}/edit", get(credential_edit))
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub(crate) struct CredentialForm {
    name: String,
    /// `token` (the default) or `github-app`.
    kind: String,
    /// GitHub App only; ignored for a token.
    app_id: String,
    installation_id: String,
    api_url: String,
    /// Forgejo OAuth application only: the API URL of the Forgejo route and the client ID.
    forgejo_url: String,
    client_id: String,
    /// `detail` when the form was opened on the credential's page: a save returns there.
    return_to: String,
    /// The scheme of the secret reference, without `://`. Empty when the form shows the fixed
    /// `k8s://` segment (only the Kubernetes store is served).
    secret_ref_scheme: String,
    /// The secret reference after its scheme (for a Forgejo OAuth application the optional
    /// client secret).
    secret_ref_rest: String,
    /// Forgejo OAuth application, new reference only: the ID the reference gets, chosen when the
    /// form was rendered so its redirect URI can be registered before the save (ADR-0071).
    credential_id: String,
    /// The stored reference of an edit whose scheme no secret store serves any more.
    #[serde(skip)]
    unserved_reference: Option<SecretRef>,
}

impl CredentialForm {
    fn is_github_app(&self) -> bool {
        CredentialKindName::from_name(&self.kind) == Some(CredentialKindName::GitHubApp)
    }

    fn is_oauth(&self) -> bool {
        CredentialKindName::from_name(&self.kind) == Some(CredentialKindName::OAuth)
    }
}

/// The API URLs the form offers: those of the GitHub routes for a GitHub App, those of the
/// Forgejo routes for a Forgejo OAuth application.
struct Offered {
    github: Vec<ApiUrl>,
    forgejo: Vec<ApiUrl>,
}

/// What a valid form stores.
enum Validated {
    Reference(CredentialRefInput),
    OAuth(OAuthCredentialInput),
}

const FORGEJO_CHOICE: &str = "Choose one of the offered Forgejo instances.";
const CLIENT_ID_MISSING: &str = "Enter the client ID of the Forgejo application.";
/// The label of kind `oauth` in the kind select and on the credential's page.
pub(super) const OAUTH_KIND_LABEL: &str = "Forgejo OAuth application";
/// What shows instead of the redirect URI while `publicUrl` is not set.
pub(super) const NO_PUBLIC_URL: &str = "Set publicUrl in the instance configuration.";

/// The client ID: 1 to 255 printable characters.
fn client_id(errors: &mut FormErrors, value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 255 || value.chars().any(char::is_control) {
        errors.add("client_id", CLIENT_ID_MISSING);
        return None;
    }
    Some(value.to_owned())
}

/// An error was added at the field.
pub(super) struct Reported;

/// The optional client secret reference of a Forgejo OAuth application or of an MCP server's
/// OAuth client: `Ok(None)` for a public client.
pub(super) fn client_secret_ref(
    errors: &mut FormErrors,
    input: &SecretInput<'_>,
    stores: &df_core::SecretStores,
) -> Result<Option<SecretRef>, Reported> {
    let entered = input.rest.trim();
    if entered.is_empty() {
        return Ok(None);
    }
    let scheme = submitted_scheme(errors, input, stores).ok_or(Reported)?;
    let secret_ref = SecretRef::parse(&format!("{scheme}://{entered}")).map_err(|error| {
        errors.add(input.field, error.to_string());
        Reported
    })?;
    stores.check(&secret_ref).map_err(|error| {
        match error {
            df_core::SecretError::InvalidReference { reason, .. } => {
                errors.add(input.field, reason);
            }
            other => errors.add(input.field, other.to_string()),
        }
        Reported
    })?;
    Ok(Some(secret_ref))
}

/// A submitted secret reference: its field (also the key of its errors), the scheme and the rest.
pub(super) struct SecretInput<'a> {
    pub(super) field: &'static str,
    pub(super) scheme: &'a str,
    pub(super) rest: &'a str,
}

impl CredentialForm {
    /// The secret reference of the token, GitHub App and Forgejo OAuth kinds.
    fn secret_input(&self) -> SecretInput<'_> {
        SecretInput {
            field: "secret_ref_rest",
            scheme: &self.secret_ref_scheme,
            rest: &self.secret_ref_rest,
        }
    }
}

/// Checks the form of a Forgejo OAuth application.
fn validate_oauth(
    form: &CredentialForm,
    stores: &df_core::SecretStores,
    forgejo: &[ApiUrl],
) -> Result<OAuthCredentialInput, FormErrors> {
    let mut errors = FormErrors::default();
    let name = required(&mut errors, "name", &form.name, "Name");
    let issuer = ApiUrl::parse(&form.forgejo_url)
        .ok()
        .filter(|submitted| forgejo.contains(submitted));
    if issuer.is_none() {
        errors.add("forgejo_url", FORGEJO_CHOICE);
    }
    let client_id = client_id(&mut errors, &form.client_id);
    let secret = client_secret_ref(&mut errors, &form.secret_input(), stores);
    let (Some(issuer), Some(client_id), Ok(secret)) = (issuer, client_id, secret) else {
        return Err(errors);
    };
    let client = df_core::forge::forgejo_oauth_client(&issuer, secret.is_some());
    errors.into_result(OAuthCredentialInput {
        new_id: None,
        name,
        issuer,
        client_id,
        client_secret_ref: secret,
        authorization_endpoint: client.authorization_endpoint,
        token_endpoint: client.token_endpoint,
        scopes: client.scopes,
    })
}

/// The scheme a submitted credential form chose: the submitted one if a store serves it, the only
/// one served when the form had the fixed segment. `None` after an error at the field.
fn submitted_scheme<'a>(
    errors: &mut FormErrors,
    input: &'a SecretInput<'a>,
    stores: &'a df_core::SecretStores,
) -> Option<&'a str> {
    match (input.scheme, stores.only_scheme()) {
        ("", Some(only)) => Some(only),
        ("", None) => {
            errors.add(input.field, "Choose a scheme.");
            None
        }
        (chosen, _) => {
            let found = stores.schemes().iter().find(|s| *s == chosen);
            if found.is_none() {
                errors.add(
                    input.field,
                    "No secret store of this instance serves this scheme.",
                );
            }
            found.map(String::as_str)
        }
    }
}

/// The values of the GitHub App fields of a form.
struct AppFields {
    app_id: u64,
    installation_id: u64,
    api_url: ApiUrl,
}

/// A positive integer, or an error at `field`.
fn whole_number(errors: &mut FormErrors, field: &'static str, value: &str) -> Option<u64> {
    let number = value.trim().parse::<u64>().ok().filter(|n| *n > 0);
    if number.is_none() {
        errors.add(field, WHOLE_NUMBER);
    }
    number
}

/// The App ID, the installation ID and the API URL, which must be one of `api_urls`. `None` after
/// an error at one of the fields.
fn app_fields(
    errors: &mut FormErrors,
    form: &CredentialForm,
    api_urls: &[ApiUrl],
) -> Option<AppFields> {
    let app_id = whole_number(errors, "app_id", &form.app_id);
    let installation_id = whole_number(errors, "installation_id", &form.installation_id);
    let api_url = ApiUrl::parse(&form.api_url)
        .ok()
        .filter(|submitted| api_urls.contains(submitted));
    if api_url.is_none() {
        errors.add("api_url", API_URL_CHOICE);
    }
    Some(AppFields {
        app_id: app_id?,
        installation_id: installation_id?,
        api_url: api_url?,
    })
}

/// Checks the form: the kind and its fields, the grammar of the secret reference, then the static
/// check of the store that serves the scheme. `api_urls` are the API URLs the form offers.
fn validate_credential(
    form: &CredentialForm,
    stores: &df_core::SecretStores,
    offered: &Offered,
) -> Result<Validated, FormErrors> {
    let api_urls = &offered.github;
    let mut errors = FormErrors::default();
    // No kind is a token: the form of a browser without the select.
    let kind = if form.kind.is_empty() {
        Some(CredentialKindName::Token)
    } else {
        CredentialKindName::from_name(&form.kind)
    };
    if kind == Some(CredentialKindName::OAuth) {
        return validate_oauth(form, stores, &offered.forgejo).map(Validated::OAuth);
    }
    let name = required(&mut errors, "name", &form.name, "Name");
    let app = match kind {
        Some(CredentialKindName::Token) => None,
        Some(CredentialKindName::GitHubApp) => Some(app_fields(&mut errors, form, api_urls)),
        Some(CredentialKindName::OAuth) | None => {
            errors.add("kind", "Choose a kind.");
            None
        }
    };
    let entered = required(
        &mut errors,
        "secret_ref_rest",
        &form.secret_ref_rest,
        if form.is_github_app() {
            "Private key"
        } else {
            "Secret reference"
        },
    );
    let secret_input = form.secret_input();
    let scheme = submitted_scheme(&mut errors, &secret_input, stores);
    let secret_ref = scheme.map(|scheme| SecretRef::parse(&format!("{scheme}://{entered}")));
    match secret_ref {
        Some(Ok(secret_ref)) => match stores.check(&secret_ref) {
            Ok(()) => {
                let kind = match app {
                    None => CredentialKind::Token { secret_ref },
                    Some(Some(fields)) => CredentialKind::GitHubApp {
                        secret_ref,
                        app_id: fields.app_id,
                        installation_id: fields.installation_id,
                        api_url: fields.api_url,
                    },
                    Some(None) => return Err(errors),
                };
                errors.into_result(Validated::Reference(CredentialRefInput { name, kind }))
            }
            Err(df_core::SecretError::InvalidReference { reason, .. }) => {
                errors.add("secret_ref_rest", reason);
                Err(errors)
            }
            Err(other) => {
                errors.add("secret_ref_rest", other.to_string());
                Err(errors)
            }
        },
        Some(Err(error)) => {
            if !entered.is_empty() {
                errors.add("secret_ref_rest", error.to_string());
            }
            Err(errors)
        }
        None => Err(errors),
    }
}

/// The form of a new reference: the default secret store's scheme preselected, the kind "Token"
/// and the first offered API URL.
fn new_credential_values(stores: &df_core::SecretStores, offered: &Offered) -> CredentialForm {
    CredentialForm {
        kind: CredentialKindName::Token.as_str().to_owned(),
        api_url: offered.github.first().map_or_default(ToString::to_string),
        forgejo_url: offered.forgejo.first().map_or_default(ToString::to_string),
        secret_ref_scheme: stores.default_scheme().to_owned(),
        credential_id: Uuid::now_v7().to_string(),
        ..CredentialForm::default()
    }
}

/// The form of a stored reference: its kind, its scheme and the rest. A reference whose scheme no
/// secret store serves (its plugin was removed) gives an empty input, the default scheme and a
/// note.
fn credential_values(
    c: &CredentialRef,
    stores: &df_core::SecretStores,
    offered: &Offered,
    oauth: Option<&OAuthState>,
) -> CredentialForm {
    let mut values = CredentialForm {
        name: c.name.clone(),
        kind: c.kind.kind_name().as_str().to_owned(),
        ..new_credential_values(stores, offered)
    };
    if let CredentialKind::OAuth { issuer, .. } = &c.kind {
        values.forgejo_url = issuer.clone().unwrap_or_default();
        values.client_id = oauth
            .and_then(|state| state.client_id.clone())
            .unwrap_or_default();
        // The client secret reference: its scheme and the rest, as a secret reference of a token.
        let reference = oauth
            .and_then(|state| state.client_secret_ref.as_deref())
            .and_then(|text| SecretRef::parse(text).ok());
        return match reference {
            Some(reference) => with_reference(values, &reference, stores),
            None => values,
        };
    }
    let Some(secret_ref) = c.secret_ref() else {
        return values;
    };
    if let CredentialKind::GitHubApp {
        app_id,
        installation_id,
        api_url,
        ..
    } = &c.kind
    {
        values = CredentialForm {
            app_id: app_id.to_string(),
            installation_id: installation_id.to_string(),
            api_url: api_url.to_string(),
            ..values
        };
    }
    with_reference(values, secret_ref, stores)
}

/// `values` with the scheme and the rest of `secret_ref`; a scheme no store serves gives an empty
/// input, the default scheme and a note.
fn with_reference(
    values: CredentialForm,
    secret_ref: &SecretRef,
    stores: &df_core::SecretStores,
) -> CredentialForm {
    let scheme = secret_ref.scheme();
    if !stores.schemes().iter().any(|s| s == scheme) {
        return CredentialForm {
            unserved_reference: Some(secret_ref.clone()),
            ..values
        };
    }
    CredentialForm {
        secret_ref_scheme: scheme.to_owned(),
        secret_ref_rest: secret_ref
            .as_str()
            .strip_prefix(&format!("{scheme}://"))
            .unwrap_or_default()
            .to_owned(),
        ..values
    }
}

/// The scheme part of the field "Secret reference": the fixed `k8s://` segment while only the
/// Kubernetes store is served, else a `select` of the served schemes.
pub(super) fn scheme_part(
    name: &'static str,
    selected: &str,
    stores: &df_core::SecretStores,
) -> Markup {
    let segment_class = "flex shrink-0 select-none items-center border-r border-border-strong bg-sunk pl-3 pr-2.5 font-mono text-base text-muted";
    if let Some(only) = stores.only_scheme() {
        return html! { span class=(segment_class) { (only) "://" } };
    }
    // The native arrow ignores `padding-right` and sits on the divider: draw our own chevron.
    html! {
        span class="relative flex shrink-0 border-r border-border-strong bg-sunk text-muted" {
            select name=(name) id=(name) aria-label="Scheme"
                class="cursor-pointer appearance-none border-0 bg-transparent pl-3 pr-9 font-mono text-base text-muted" {
                @for scheme in stores.schemes() {
                    option value=(scheme) selected[*scheme == selected] { (scheme) "://" }
                }
            }
            span class="pointer-events-none absolute inset-y-0 right-3 flex items-center" {
                (icon(Icon::ChevronDown))
            }
        }
    }
}

/// One text per kind (`token`, `github-app`, `oauth`); Alpine shows the one of the chosen kind,
/// `current` is the kind the server renders before it runs.
fn by_kind(current: &str, texts: [(&'static str, Markup); 3]) -> Markup {
    html! {
        @for (kind, text) in texts {
            span x-show={"kind === '" (kind) "'"} style=[(kind != current).then_some("display: none")] { (text) }
        }
    }
}

/// The field "Secret reference" (for a GitHub App "Private key"): the scheme part and the input
/// for the rest.
fn secret_reference_field(
    values: &CredentialForm,
    errors: &FormErrors,
    stores: &df_core::SecretStores,
) -> Markup {
    const HINT_FIXED: &str =
        "Secret name and key in the instance namespace, for example claude/token.";
    const HINT_CHOICE: &str = "k8s: Secret name and key in the instance namespace, for example claude/token. Other schemes: as the secret store plugin describes it.";
    const HINT_APP: &str = "Secret reference to the App's private key (PEM).";
    const HINT_OAUTH: &str = "Leave empty for a public client; PKCE protects it.";
    let border = if errors.get("secret_ref_rest").is_some() {
        "border-failed"
    } else {
        "border-border-strong"
    };
    let hint = if stores.only_scheme().is_some() {
        HINT_FIXED
    } else {
        HINT_CHOICE
    };
    let described_by = {
        let note = values
            .unserved_reference
            .as_ref()
            .map(|_| "secret_ref_rest-note");
        let ids: Vec<String> = described_by("secret_ref_rest", true, errors)
            .into_iter()
            .chain(note.map(str::to_owned))
            .collect();
        (!ids.is_empty()).then(|| ids.join(" "))
    };
    let current = if values.is_github_app() {
        "github-app"
    } else if values.is_oauth() {
        "oauth"
    } else {
        "token"
    };
    html! {
        div class="space-y-1" {
            (by_kind(
                current,
                [
                    ("token", field_label("secret_ref_rest", "Secret reference")),
                    ("github-app", field_label("secret_ref_rest", "Private key")),
                    ("oauth", field_label("secret_ref_rest", "Client secret (optional)")),
                ],
            ))
            div class={"flex min-h-11 items-stretch overflow-hidden rounded-lg border bg-panel lg:min-h-10 " (border)} {
                (scheme_part("secret_ref_scheme", &values.secret_ref_scheme, stores))
                input id="secret_ref_rest" name="secret_ref_rest" type="text" value=(values.secret_ref_rest)
                    aria-invalid=[invalid_attr("secret_ref_rest", errors)]
                    aria-describedby=[described_by]
                    class="min-w-0 flex-1 border-0 bg-transparent px-3 font-mono text-base text-text";
            }
            @if let Some(stored) = &values.unserved_reference {
                p id="secret_ref_rest-note" class="text-sm text-status-limited-fg" {
                    span class="font-mono" { (stored.as_str()) }
                    " is not served by any secret store of this instance. Enter a new reference."
                }
            }
            p id="secret_ref_rest-hint" class="text-xs text-faint" {
                (by_kind(
                    current,
                    [
                        ("token", html! { (hint) }),
                        ("github-app", html! { (HINT_APP) }),
                        ("oauth", html! { (HINT_OAUTH) }),
                    ],
                ))
            }
            @if let Some(error) = errors.get("secret_ref_rest").filter(|error| !error.is_empty()) {
                p id="secret_ref_rest-error" class="text-sm text-failed" role="alert" { (error) }
            }
        }
    }
}

/// A full-width select in the input style with a chevron at the right.
fn chevron_select(
    label: &str,
    name: &str,
    options: &[(String, String)],
    selected: &str,
    hint: Option<&str>,
    errors: &FormErrors,
    x_model: Option<&str>,
) -> Markup {
    let border = if errors.get(name).is_some() {
        "border-2 border-failed"
    } else {
        "border-border-strong"
    };
    field(
        label,
        name,
        errors,
        hint,
        html! {
            div class="relative" {
                select id=(name) name=(name) x-model=[x_model]
                    aria-invalid=[invalid_attr(name, errors)]
                    aria-describedby=[described_by(name, hint.is_some(), errors)]
                    class={(INPUT_CLASS) " cursor-pointer appearance-none pr-9 " (border)} {
                    @for (value, text) in options {
                        // An empty value is the placeholder of an empty list: it cannot be submitted.
                        option value=(value) selected[value == selected] disabled[value.is_empty()] { (text) }
                    }
                }
                span class="pointer-events-none absolute inset-y-0 right-3 flex items-center text-muted" {
                    (icon(Icon::ChevronDown))
                }
            }
        },
    )
}

/// A numeric input of the GitHub App fields.
fn number_field(label: &str, name: &str, value: &str, errors: &FormErrors) -> Markup {
    let border = if errors.get(name).is_some() {
        "border-2 border-failed"
    } else {
        "border-border-strong"
    };
    field(
        label,
        name,
        errors,
        None,
        html! {
            input id=(name) name=(name) type="text" inputmode="numeric" value=(value)
                aria-invalid=[invalid_attr(name, errors)]
                aria-describedby=[described_by(name, false, errors)]
                class={(INPUT_CLASS) " " (border)};
        },
    )
}

/// The GitHub App fields; Alpine shows them for the kind "GitHub App".
fn github_app_fields(values: &CredentialForm, errors: &FormErrors, api_urls: &[ApiUrl]) -> Markup {
    let mut options: Vec<(String, String)> = api_urls
        .iter()
        .map(|url| (url.to_string(), url.to_string()))
        .collect();
    if options.is_empty() {
        options.push((String::new(), "No GitHub forge is configured".to_owned()));
    }
    html! {
        div x-show="kind === 'github-app'" style=[(!values.is_github_app()).then_some("display: none")] class="space-y-4" {
            div class="grid grid-cols-1 gap-3 sm:grid-cols-2" {
                (number_field("App ID", "app_id", &values.app_id, errors))
                (number_field("Installation ID", "installation_id", &values.installation_id, errors))
            }
            (chevron_select(
                "API URL",
                "api_url",
                &options,
                &values.api_url,
                Some("The API URLs of this instance's GitHub forges."),
                errors,
                None,
            ))
        }
    }
}

/// The Forgejo fields before the client secret; Alpine shows them for the kind "Forgejo OAuth
/// application".
fn oauth_fields(values: &CredentialForm, errors: &FormErrors, forgejo: &[ApiUrl]) -> Markup {
    let mut options: Vec<(String, String)> = forgejo
        .iter()
        .map(|url| (url.to_string(), url.to_string()))
        .collect();
    if options.is_empty() {
        options.push((String::new(), "No Forgejo forge is configured".to_owned()));
    }
    html! {
        div x-show="kind === 'oauth'" style=[(!values.is_oauth()).then_some("display: none")] class="space-y-4" {
            (chevron_select(
                "Forgejo",
                "forgejo_url",
                &options,
                &values.forgejo_url,
                Some("Board members' browsers must reach this Forgejo URL."),
                errors,
                None,
            ))
            (text_field("Client ID", "client_id", &values.client_id, errors, None))
        }
    }
}

/// What shows the redirect URI next to its copy button.
#[derive(Debug, Clone, Copy)]
pub(super) enum UriDisplay {
    /// A read-only field: the button is centred on the field, also when the value wraps and the
    /// field grows.
    Field,
    /// A line of text in a key-value row: the button is centred on the line without growing the
    /// row.
    Text,
}

/// The redirect URI `uri` with its copy button (shown where the browser has a secure clipboard);
/// `inner` is the part that shows the value. The `secretField` component only copies here.
pub(super) fn redirect_uri_copy(uri: Option<&str>, inner: Markup, display: UriDisplay) -> Markup {
    let component = format!(
        "secretField('', {}, '')",
        serde_json::Value::from(uri.unwrap_or_default().to_owned())
    );
    let button = html! { @if uri.is_some() { (copy_button("Copy redirect URI", "url")) } };
    html! {
        @match display {
            UriDisplay::Field => div class="flex items-center gap-1" x-data=(component) {
                (inner) (button)
            },
            // A box as high as the text line, the button centred in it and overflowing it.
            UriDisplay::Text => div class="flex items-start gap-1" x-data=(component) {
                (inner) div class="flex h-5 shrink-0 items-center" { (button) }
            },
        }
    }
}

/// The redirect URI to register in Forgejo and the scopes Dark Factory requests; read-only.
fn oauth_registration(values: &CredentialForm, redirect_uri: Option<&str>) -> Markup {
    let scopes = df_core::forge::FORGEJO_OAUTH_SCOPES.join(" ");
    let uri = redirect_uri.unwrap_or(NO_PUBLIC_URL);
    html! {
        div x-show="kind === 'oauth'" style=[(!values.is_oauth()).then_some("display: none")] class="space-y-4" {
            div class="space-y-1" {
                (field_label("redirect-uri", "Redirect URI"))
                // The value wraps inside the field and the field grows; the copy button stays
                // centred on the field.
                (redirect_uri_copy(redirect_uri, html! {
                    div id="redirect-uri" class={(READONLY_INPUT_CLASS) " break-all"} { (uri) }
                }, UriDisplay::Field))
                p class="text-xs text-faint" { "Register this URI in the Forgejo application." }
            }
            div class="space-y-1" {
                (field_label("scopes", "Scopes"))
                p id="scopes" class="font-mono text-meta text-text" { (scopes) }
                p class="text-xs text-faint" { "Forgejo limits the token to these scopes." }
            }
        }
    }
}

fn credential_form(
    action: &str,
    values: &CredentialForm,
    errors: &FormErrors,
    submit: &str,
    context: &FormContext<'_>,
) -> Markup {
    let FormContext {
        stores,
        offered,
        redirect_uri,
        stored,
    } = context;
    // An `oauth` reference keeps its kind and others never turn into it: only a new reference
    // chooses the Forgejo OAuth application, and only where a Forgejo route exists.
    let editing = stored.is_some();
    let fixed_oauth = *stored == Some(CredentialKindName::OAuth);
    let kinds: Vec<(String, String)> = CredentialKindName::ALL
        .into_iter()
        .filter(|kind| match kind {
            CredentialKindName::OAuth => !editing && !offered.forgejo.is_empty(),

            _ => true,
        })
        .map(|kind| {
            let label = match kind {
                CredentialKindName::OAuth => OAUTH_KIND_LABEL,
                other => other.label(),
            };
            (kind.as_str().to_owned(), label.to_owned())
        })
        .collect();
    let state = serde_json::json!({ "kind": values.kind }).to_string();
    html! {
        form id=(Region::Form.id()) class="space-y-4" hx-post=(action) hx-target=(Region::Form.selector()) hx-swap="outerHTML" x-data=(state) {
            (form_error(errors))
            @if !values.return_to.is_empty() {
                input type="hidden" name="return_to" value=(values.return_to);
            }
            @if !editing {
                input type="hidden" name="credential_id" value=(values.credential_id);
            }
            (text_field("Name", "name", &values.name, errors, None))
            @if fixed_oauth {
                input type="hidden" name="kind" value="oauth";
                div class="space-y-1" {
                    (field_label("kind-text", "Kind"))
                    p id="kind-text" class="text-base text-text" { (OAUTH_KIND_LABEL) }
                    p class="text-xs text-faint" { "The kind of a reference cannot change." }
                    @if let Some(error) = errors.get("kind") {
                        p id="kind-error" class="text-sm text-failed" role="alert" { (error) }
                    }
                }
            } @else {
                (chevron_select("Kind", "kind", &kinds, &values.kind, None, errors, Some("kind")))
            }
            (github_app_fields(values, errors, &offered.github))
            (oauth_fields(values, errors, &offered.forgejo))
            (secret_reference_field(values, errors, stores))
            (oauth_registration(values, redirect_uri.as_deref()))
            @if fixed_oauth {
                p class="text-xs text-faint" {
                    "Saving a new Forgejo instance or client ID deletes the token; connect again afterwards."
                }
            }
            (form_footer(submit))
        }
    }
}

/// What the credential form needs besides its values.
struct FormContext<'a> {
    stores: &'a df_core::SecretStores,
    offered: &'a Offered,
    /// `<publicUrl>/oauth/callback/<credential-id>`; `None` without `publicUrl`.
    redirect_uri: Option<String>,
    /// The kind of the stored reference the form edits; `None` for a new one.
    stored: Option<CredentialKindName>,
}

/// The host of an issuer URL, or the URL itself when it has none.
fn issuer_host(issuer: &str) -> String {
    url::Url::parse(issuer)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| issuer.to_owned())
}

/// The connection state of an `oauth` reference in a list row: plain text, or a chip in the
/// failed tone when authorization is needed.
fn oauth_state_text(state: Option<&OAuthState>) -> Markup {
    match state {
        Some(s) if s.needs_authorization.is_some() => {
            tone_badge(Tone::Failed, "Authorization needed")
        }
        Some(OAuthState {
            connected: true,
            account: Some(account),
            ..
        }) => html! { "Connected as " (account) },
        Some(OAuthState {
            connected: true, ..
        }) => html! { "Connected" },
        _ => html! { "Not connected" },
    }
}

/// The second line of a list row: the secret reference, and for a GitHub App its IDs. For an
/// `oauth` reference the host of its Forgejo and its connection state.
fn details(c: &CredentialRef, oauth: &[OAuthState]) -> Markup {
    if c.kind.is_connected_by_flow() {
        let state = oauth.iter().find(|s| s.credential_id == c.id.as_uuid());
        return html! {
            @if let Some(resource) = state.and_then(|s| s.resource.as_deref()) {
                span class="font-mono" { (resource) }
                (separator("·"))
            } @else if let Some(issuer) = state.and_then(|s| s.issuer.as_deref()) {
                span class="font-mono" { (issuer_host(issuer)) }
                (separator("·"))
            }
            (oauth_state_text(state))
        };
    }
    html! {
        @if let Some(secret_ref) = c.secret_ref() {
            span class="font-mono" { (secret_ref.as_str()) }
        }
        @if let CredentialKind::GitHubApp { app_id, installation_id, .. } = &c.kind {
            (separator("·"))
            span class="font-mono" { "App " (app_id) " / " (installation_id) }
        }
    }
}

/// The name line of an `oauth` row: a link to the credential's page, which connects it.
fn oauth_name(c: &CredentialRef) -> Markup {
    html! {
        a href=(format!("/credentials/{}", c.id))
            class="flex w-full items-center gap-2 text-left font-medium outline-none group-hover:underline after:absolute after:inset-0 row-focus" {
            // The name never truncates (design boards): it wraps, the chip keeps its size.
            span class="min-w-0 break-words" { (c.name) }
            span class="shrink-0" { (chip(c.kind.kind_name().label())) }
        }
    }
}

/// The delete button of a row: an icon button that names the reference for a screen reader and
/// asks before it deletes.
fn delete_button(c: &CredentialRef) -> Markup {
    html! {
        button type="button" hx-delete={"/credentials/" (c.id)} hx-target=(Region::ConfigList.selector()) hx-swap="outerHTML"
            hx-confirm={"Delete credential reference " (c.name) "?"}
            aria-label={"Delete credential reference " (c.name)} title="Delete" class=(ICON_BUTTON_CLASS) {
            (icon(Icon::Trash))
        }
    }
}

/// The refusal of a delete between the page header and the table (danger-soft alert).
fn refusal_alert(text: &str) -> Markup {
    html! {
        p class="mb-4 flex items-center gap-2 rounded-lg bg-danger-soft px-3 py-2 text-sm text-failed" role="alert" {
            (icon(Icon::CircleAlert))
            span { (text) }
        }
    }
}

fn credentials_region(
    refs: &[CredentialRef],
    oauth: &[OAuthState],
    notice: Option<&str>,
) -> Markup {
    html! {
        div id=(Region::ConfigList.id()) {
            (list_header_with_subtitle(
                "Credentials",
                refs.len(),
                Some("References to secrets in a secret store, and OAuth connections with encrypted tokens."),
                create_button("/credentials/new", "New credential reference"),
                None,
            ))
            @if let Some(notice) = notice { (refusal_alert(notice)) }
            @if refs.is_empty() {
                (empty_panel(
                    "No credential references yet",
                    "A credential reference names a secret in a secret store that holds a token, for private repositories or a harness login. The value itself is never entered here.",
                    create_button("/credentials/new", "New credential reference"),
                ))
            } @else {
                (data_table(
                    html! {
                        (th(Cell::First, html! { "Name" }))
                        (th(Cell::Actions, html! { span class="sr-only" { "Actions" } }))
                    },
                    html! {
                        @for c in refs {
                            @let entry = if c.kind.is_connected_by_flow() {
                                oauth_name(c)
                            } else {
                                entry_button_with_chip(
                                    &format!("/credentials/{}/edit", c.id),
                                    &format!("Edit credential reference {}", c.name),
                                    &c.name,
                                    chip(c.kind.kind_name().label()),
                                )
                            };
                            (entry_tr(html! {
                                (name_cell(entry, details(c, oauth)))
                                (actions_cell(delete_button(c)))
                            }))
                        }
                    },
                ))
            }
        }
    }
}

async fn credentials_markup(
    state: &WebState,
    notice: Option<&str>,
) -> Result<Markup, Box<Response>> {
    let refs = df_db::catalog::list_credential_refs(&state.pool)
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    let oauth = df_db::catalog::oauth_states(&state.pool)
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    Ok(credentials_region(&refs, &oauth, notice))
}

async fn credentials_list(State(state): State<WebState>, shell: Shell) -> Response {
    match credentials_markup(&state, None).await {
        Ok(region) => list_page("Credentials", Nav::Credentials, &shell, region),
        Err(response) => *response,
    }
}

/// The API URLs of the GitHub and Forgejo forges of this instance, which the form offers.
fn offered(state: &WebState) -> Offered {
    Offered {
        github: state.forges.api_urls(&ForgeKind::GitHub),
        forgejo: state.forges.api_urls(&ForgeKind::Forgejo),
    }
}

async fn credential_new(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to("/credentials").into_response();
    }
    let offered = offered(&state);
    let values = new_credential_values(&state.secrets, &offered);
    modal(
        "New credential reference",
        credential_form(
            "/credentials",
            &values,
            &FormErrors::default(),
            "Create credential reference",
            &FormContext {
                stores: &state.secrets,
                offered: &offered,
                redirect_uri: form_redirect_uri(&state, &values.credential_id),
                stored: None,
            },
        ),
    )
}

/// What a request to change an MCP server's OAuth credential reference gets: it is changed in the
/// form of its server (`409`), or no server owns it.
async fn mcp_reference_refusal(state: &WebState, id: Uuid) -> Result<Option<Response>, Response> {
    let owner = df_db::mcp_servers::owner_of(&state.pool, id)
        .await
        .map_err(|e| internal_error(&e))?;
    // An owned reference has no client after the migration deleted an automatic one.
    if owner.is_none() {
        let client = df_db::oauth_clients::get_by_credential(&state.pool, id)
            .await
            .map_err(|e| internal_error(&e))?;
        if !client.is_some_and(|client| client.is_mcp_server_oauth()) {
            return Ok(None);
        }
    }
    let text = owner.map_or_else(
        || UNOWNED_TEXT.to_owned(),
        |owner| {
            format!(
                "Change this credential reference in the form of MCP server {}.",
                owner.name
            )
        },
    );
    Ok(Some(
        (axum::http::StatusCode::CONFLICT, text).into_response(),
    ))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EditQuery {
    /// `detail`: opened on the credential's page.
    from: String,
}

async fn credential_edit(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(query): Query<EditQuery>,
) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to("/credentials").into_response();
    }
    match mcp_reference_refusal(&state, id).await {
        Ok(None) => {}
        Ok(Some(refusal)) | Err(refusal) => return refusal,
    }
    let offered = offered(&state);
    let found = df_db::catalog::get_credential_ref(&state.pool, id).await;
    let oauth = df_db::catalog::oauth_states(&state.pool).await;
    match (found, oauth) {
        (Ok(Some(c)), Ok(states)) => {
            let oauth = states.iter().find(|s| s.credential_id == id);
            let values = CredentialForm {
                return_to: query.from,
                ..credential_values(&c, &state.secrets, &offered, oauth)
            };
            modal(
                "Edit credential reference",
                credential_form(
                    &format!("/credentials/{id}"),
                    &values,
                    &FormErrors::default(),
                    "Save",
                    &FormContext {
                        stores: &state.secrets,
                        offered: &offered,
                        redirect_uri: crate::oauth_connect::redirect_uri(&state, id),
                        stored: Some(c.kind.kind_name()),
                    },
                ),
            )
        }
        (Ok(None), Ok(_)) => not_found("The credential reference"),
        (Err(e), _) | (_, Err(e)) => internal_error(&e),
    }
}

async fn credential_create(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    form: Form<CredentialForm>,
) -> Response {
    save_credential(state, user, None, form.0).await
}

async fn credential_update(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    Path(id): Path<Uuid>,
    form: Form<CredentialForm>,
) -> Response {
    save_credential(state, user, Some(id), form.0).await
}

async fn save_credential(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    id: Option<Uuid>,
    form: CredentialForm,
) -> Response {
    let action = id.map_or_else(
        || "/credentials".to_string(),
        |id| format!("/credentials/{id}"),
    );
    let submit = if id.is_some() {
        "Save"
    } else {
        "Create credential reference"
    };
    if let Some(id) = id {
        match mcp_reference_refusal(&state, id).await {
            Ok(None) => {}
            Ok(Some(refusal)) | Err(refusal) => return refusal,
        }
    }
    let offered = offered(&state);
    let outcome = match validate_credential(&form, &state.secrets, &offered) {
        // An edit never changes the kind to one the form does not offer (a forged kind value).
        Err(_)
            if id.is_some()
                && !form.kind.is_empty()
                && CredentialKindName::from_name(&form.kind).is_none() =>
        {
            Err(Failed::Errors(single(
                "kind",
                df_db::catalog::KIND_FIXED.to_owned(),
            )))
        }
        Ok(input) => match new_id(&state, id, &form).await {
            Ok(new_id) => store_credential(&state, &user, id, new_id, input).await,
            Err(failed) => Err(failed),
        },
        Err(errors) => Err(Failed::Errors(errors)),
    };
    let errors = match outcome {
        Ok(saved_id) => {
            // An OAuth credential is connected on its page; a form opened there returns there.
            if form.is_oauth() || form.return_to == "detail" {
                return htmx_location(&format!("/credentials/{saved_id}"));
            }
            return match credentials_markup(&state, None).await {
                Ok(region) => saved(region),
                Err(response) => *response,
            };
        }
        Err(Failed::Response(response)) => return *response,
        Err(Failed::Errors(errors)) => errors,
    };
    let stored = match stored_kind(&state, id).await {
        Ok(kind) => kind,
        Err(response) => return *response,
    };
    let redirect_uri = match id {
        Some(id) => crate::oauth_connect::redirect_uri(&state, id),
        None => form_redirect_uri(&state, &form.credential_id),
    };
    invalid(credential_form(
        &action,
        &form,
        &errors,
        submit,
        &FormContext {
            stores: &state.secrets,
            offered: &offered,
            redirect_uri,
            stored,
        },
    ))
}

/// The ID a new Forgejo OAuth application gets: the one its form showed in the redirect URI.
/// `None` for any other save (an edit, a token, a GitHub App).
async fn new_id(
    state: &WebState,
    id: Option<Uuid>,
    form: &CredentialForm,
) -> Result<Option<Uuid>, Failed> {
    if id.is_some() || !form.is_oauth() {
        return Ok(None);
    }
    new_credential_id(state, &form.credential_id)
        .await
        .map(Some)
}

/// The kind of the stored reference `id`, for the form that shows an error; `None` for a new one.
async fn stored_kind(
    state: &WebState,
    id: Option<Uuid>,
) -> Result<Option<CredentialKindName>, Box<Response>> {
    let Some(id) = id else {
        return Ok(None);
    };
    Ok(df_db::catalog::get_credential_ref(&state.pool, id)
        .await
        .map_err(|e| Box::new(internal_error(&e)))?
        .map(|c| c.kind.kind_name()))
}

/// `DELETE /credentials/{id}`: deletes a reference nothing uses (DF-190); a refusal shows as an
/// alert above the table.
async fn credential_delete(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<Uuid>,
) -> Response {
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    let notice = match df_db::catalog::delete_credential_ref(&state.pool, actor, id).await {
        Ok(()) => None,
        Err(DbError::CredentialInUse(text)) => Some(text),
        Err(DbError::NotFound(_)) => return not_found("The credential reference"),
        Err(e) => return internal_error(&e),
    };
    match credentials_markup(&state, notice.as_deref()).await {
        Ok(markup) => markup.into_response(),
        Err(response) => *response,
    }
}

/// Stores the validated form; returns the ID of the reference.
async fn store_credential(
    state: &WebState,
    user: &CurrentUser,
    id: Option<Uuid>,
    new_id: Option<Uuid>,
    input: Validated,
) -> Result<Uuid, Failed> {
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    let saved = match input {
        Validated::Reference(input) => {
            df_db::catalog::save_credential_ref(&state.pool, actor, id, &input).await
        }
        Validated::OAuth(input) => {
            let input = OAuthCredentialInput { new_id, ..input };
            let kind = CredentialKind::OAuth {
                issuer: Some(input.issuer.to_string()),
                resource: None,
            };
            let fits = |repo_url: &str| state.forges.fits(repo_url, &kind);
            df_db::catalog::save_oauth_credential(&state.pool, actor, id, &input, fits).await
        }
    };
    match saved {
        Ok(saved) => Ok(saved.id.as_uuid()),
        Err(DbError::NotFound(_)) => Err(Failed::Response(Box::new(not_found(
            "The credential reference",
        )))),
        Err(DbError::CredentialKind(message)) => Err(Failed::Errors(single("kind", message))),
        Err(DbError::ProjectOnAnotherForge(key)) => Err(Failed::Errors(single(
            "forgejo_url",
            format!("Project `{key}` is on another forge."),
        ))),
        Err(e) => {
            let mut errors = FormErrors::default();
            match conflict(&mut errors, "name", e) {
                Some(response) => Err(Failed::Response(Box::new(response))),
                None => Err(Failed::Errors(errors)),
            }
        }
    }
}
