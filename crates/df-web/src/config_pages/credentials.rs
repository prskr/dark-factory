//! Credential reference pages (`specs/configuration-management/spec.md`): the list and the form
//! with its kind, its scheme choice and the check against the store of the scheme (ADR-0067).

use axum::extract::{Form, Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Extension, Router};
use df_core::{ApiUrl, CredentialKind, CredentialKindName, CredentialRef, ForgeKind, SecretRef};
use df_db::DbError;
use df_db::catalog::{Actor, CredentialRefInput};
use df_db::oauth_clients::ClientSummary;
use maud::{Markup, html};
use serde::Deserialize;
use uuid::Uuid;

use super::{
    conflict, create_button, form_footer, list_header_with_subtitle, list_page, modal, required,
    saved,
};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::forms::{
    INPUT_CLASS, described_by, field, field_label, invalid as invalid_attr,
};
use crate::components::{
    Cell, FormErrors, Icon, chip, data_table, empty_panel, entry_button_with_chip, entry_tr,
    form_error, icon, name_cell, separator, text_field, th,
};
use crate::htmx::Region;
use crate::layout::{Nav, Shell};
use crate::responses::{internal_error, invalid, not_found};

const WHOLE_NUMBER: &str = "Enter a whole number above 0.";
const API_URL_CHOICE: &str = "Choose one of the offered API URLs.";

pub(super) fn routes() -> Router<WebState> {
    Router::new()
        .route(
            "/credentials",
            get(credentials_list).post(credential_create),
        )
        .route("/credentials/new", get(credential_new))
        .route("/credentials/{id}", axum::routing::post(credential_update))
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
    /// The scheme of the secret reference, without `://`. Empty when the form shows the fixed
    /// `k8s://` segment (only the Kubernetes store is served).
    secret_ref_scheme: String,
    /// The secret reference after its scheme.
    secret_ref_rest: String,
    /// The stored reference of an edit whose scheme no secret store serves any more.
    #[serde(skip)]
    unserved_reference: Option<SecretRef>,
}

impl CredentialForm {
    fn is_github_app(&self) -> bool {
        CredentialKindName::from_name(&self.kind) == Some(CredentialKindName::GitHubApp)
    }
}

/// The scheme a submitted credential form chose: the submitted one if a store serves it, the only
/// one served when the form had the fixed segment. `None` after an error at the field.
fn submitted_scheme<'a>(
    errors: &mut FormErrors,
    form: &'a CredentialForm,
    stores: &'a df_core::SecretStores,
) -> Option<&'a str> {
    let chosen = form.secret_ref_scheme.as_str();
    match (chosen, stores.only_scheme()) {
        ("", Some(only)) => Some(only),
        ("", None) => {
            errors.add("secret_ref_rest", "Choose a scheme.");
            None
        }
        (chosen, _) => {
            let found = stores.schemes().iter().find(|s| *s == chosen);
            if found.is_none() {
                errors.add(
                    "secret_ref_rest",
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
    api_urls: &[ApiUrl],
) -> Result<CredentialRefInput, FormErrors> {
    let mut errors = FormErrors::default();
    let name = required(&mut errors, "name", &form.name, "Name");
    // No kind is a token: the form of a browser without the select.
    let kind = if form.kind.is_empty() {
        Some(CredentialKindName::Token)
    } else {
        CredentialKindName::from_name(&form.kind)
    };
    let app = match kind {
        Some(CredentialKindName::Token) => None,
        Some(CredentialKindName::GitHubApp) => Some(app_fields(&mut errors, form, api_urls)),
        // A kind a connect flow creates (`oauth`) is not this form's to create.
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
    let scheme = submitted_scheme(&mut errors, form, stores);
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
                errors.into_result(CredentialRefInput { name, kind })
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
fn new_credential_values(stores: &df_core::SecretStores, api_urls: &[ApiUrl]) -> CredentialForm {
    CredentialForm {
        kind: CredentialKindName::Token.as_str().to_owned(),
        api_url: api_urls.first().map_or_default(ToString::to_string),
        secret_ref_scheme: stores.default_scheme().to_owned(),
        ..CredentialForm::default()
    }
}

/// The form of a stored reference: its kind, its scheme and the rest. A reference whose scheme no
/// secret store serves (its plugin was removed) gives an empty input, the default scheme and a
/// note.
fn credential_values(
    c: &CredentialRef,
    stores: &df_core::SecretStores,
    api_urls: &[ApiUrl],
) -> CredentialForm {
    let mut values = CredentialForm {
        name: c.name.clone(),
        kind: c.kind.kind_name().as_str().to_owned(),
        ..new_credential_values(stores, api_urls)
    };
    // An `oauth` reference has no form (it is not offered), so it has no secret reference to show.
    let Some(secret_ref) = c.secret_ref() else {
        return values;
    };
    let scheme = secret_ref.scheme();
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
fn scheme_part(values: &CredentialForm, stores: &df_core::SecretStores) -> Markup {
    let segment_class = "flex shrink-0 select-none items-center border-r border-border-strong bg-sunk pl-3 pr-2.5 font-mono text-base text-muted";
    if let Some(only) = stores.only_scheme() {
        return html! { span class=(segment_class) { (only) "://" } };
    }
    // The native arrow ignores `padding-right` and sits on the divider: draw our own chevron.
    html! {
        span class="relative flex shrink-0 border-r border-border-strong bg-sunk text-muted" {
            select name="secret_ref_scheme" id="secret_ref_scheme" aria-label="Scheme"
                class="cursor-pointer appearance-none border-0 bg-transparent pl-3 pr-9 font-mono text-base text-muted" {
                @for scheme in stores.schemes() {
                    option value=(scheme) selected[*scheme == values.secret_ref_scheme] { (scheme) "://" }
                }
            }
            span class="pointer-events-none absolute inset-y-0 right-3 flex items-center" {
                (icon(Icon::ChevronDown))
            }
        }
    }
}

/// Two texts, the first for a token and the second for a GitHub App; Alpine shows the one of the
/// chosen kind, `app` is what the server renders before it runs.
fn by_kind(token: Markup, app_text: Markup, app: bool) -> Markup {
    let hidden = "display: none";
    html! {
        span x-show="kind !== 'github-app'" style=[app.then_some(hidden)] { (token) }
        span x-show="kind === 'github-app'" style=[(!app).then_some(hidden)] { (app_text) }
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
    let app = values.is_github_app();
    html! {
        div class="space-y-1" {
            (by_kind(
                field_label("secret_ref_rest", "Secret reference"),
                field_label("secret_ref_rest", "Private key"),
                app,
            ))
            div class={"flex min-h-11 items-stretch overflow-hidden rounded-lg border bg-panel lg:min-h-10 " (border)} {
                (scheme_part(values, stores))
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
                (by_kind(html! { (hint) }, html! { (HINT_APP) }, app))
            }
            @if let Some(error) = errors.get("secret_ref_rest") {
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

fn credential_form(
    action: &str,
    values: &CredentialForm,
    errors: &FormErrors,
    submit: &str,
    stores: &df_core::SecretStores,
    api_urls: &[ApiUrl],
) -> Markup {
    // No `oauth`: those references are created by the connect flows, not by this form.
    let kinds: Vec<(String, String)> = CredentialKindName::ALL
        .into_iter()
        .filter(|kind| !kind.is_connected_by_flow())
        .map(|kind| (kind.as_str().to_owned(), kind.label().to_owned()))
        .collect();
    let state = serde_json::json!({ "kind": values.kind }).to_string();
    html! {
        form id=(Region::Form.id()) class="space-y-4" hx-post=(action) hx-target=(Region::Form.selector()) hx-swap="outerHTML" x-data=(state) {
            (form_error(errors))
            (text_field("Name", "name", &values.name, errors, None))
            (chevron_select("Kind", "kind", &kinds, &values.kind, None, errors, Some("kind")))
            (github_app_fields(values, errors, api_urls))
            (secret_reference_field(values, errors, stores))
            (form_footer(submit))
        }
    }
}

/// The second line of a list row: the secret reference, and for a GitHub App its IDs. For an
/// `oauth` reference the OAuth client's resource URL, or the host of its token endpoint, or "not
/// connected".
fn details(c: &CredentialRef, oauth: &[ClientSummary]) -> Markup {
    if c.kind.is_connected_by_flow() {
        let client = oauth.iter().find(|s| s.credential_ref_id == c.id.as_uuid());
        return html! {
            @match client {
                Some(client) => span class="font-mono" { (oauth_target(client)) },
                None => span class="italic text-faint" { "not connected" },
            }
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

/// What an OAuth client stands for in the list: its full resource URL, else the host of its token
/// endpoint.
fn oauth_target(client: &ClientSummary) -> String {
    client.resource.clone().unwrap_or_else(|| {
        url::Url::parse(&client.token_endpoint)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_else(|| client.token_endpoint.clone())
    })
}

/// The name line of an `oauth` row: no form edits these references, so it is no button.
fn oauth_name(c: &CredentialRef) -> Markup {
    html! {
        div class="flex w-full items-center gap-2 font-medium" {
            span class="truncate" { (c.name) }
            span class="shrink-0" { (chip(c.kind.kind_name().label())) }
        }
    }
}

fn credentials_region(refs: &[CredentialRef], oauth: &[ClientSummary]) -> Markup {
    html! {
        div id=(Region::ConfigList.id()) {
            (list_header_with_subtitle(
                "Credentials",
                refs.len(),
                Some("References to secrets in a secret store, and OAuth connections with encrypted tokens."),
                create_button("/credentials/new", "New credential reference"),
                None,
            ))
            @if refs.is_empty() {
                (empty_panel(
                    "No credential references yet",
                    "A credential reference names a secret in a secret store that holds a token, for private repositories or a harness login. The value itself is never entered here.",
                    create_button("/credentials/new", "New credential reference"),
                ))
            } @else {
                (data_table(
                    html! { (th(Cell::First, html! { "Name" })) },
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
                            (entry_tr(html! { (name_cell(entry, details(c, oauth))) }))
                        }
                    },
                ))
            }
        }
    }
}

async fn credentials_markup(state: &WebState) -> Result<Markup, Box<Response>> {
    let refs = df_db::catalog::list_credential_refs(&state.pool)
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    let oauth = df_db::oauth_clients::summaries(&state.pool)
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    Ok(credentials_region(&refs, &oauth))
}

async fn credentials_list(State(state): State<WebState>, shell: Shell) -> Response {
    match credentials_markup(&state).await {
        Ok(region) => list_page("Credentials", Nav::Credentials, &shell, region),
        Err(response) => *response,
    }
}

/// The API URLs of the GitHub forges of this instance, which the form offers.
fn offered_api_urls(state: &WebState) -> Vec<ApiUrl> {
    state.forges.api_urls(&ForgeKind::GitHub)
}

async fn credential_new(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to("/credentials").into_response();
    }
    let api_urls = offered_api_urls(&state);
    modal(
        "New credential reference",
        credential_form(
            "/credentials",
            &new_credential_values(&state.secrets, &api_urls),
            &FormErrors::default(),
            "Create credential reference",
            &state.secrets,
            &api_urls,
        ),
    )
}

async fn credential_edit(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to("/credentials").into_response();
    }
    let api_urls = offered_api_urls(&state);
    match df_db::catalog::get_credential_ref(&state.pool, id).await {
        // Connected by its flow, not edited here.
        Ok(Some(c)) if c.kind.is_connected_by_flow() => not_found("The credential reference"),
        Ok(Some(c)) => modal(
            "Edit credential reference",
            credential_form(
                &format!("/credentials/{id}"),
                &credential_values(&c, &state.secrets, &api_urls),
                &FormErrors::default(),
                "Save",
                &state.secrets,
                &api_urls,
            ),
        ),
        Ok(None) => not_found("The credential reference"),
        Err(e) => internal_error(&e),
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
    let api_urls = offered_api_urls(&state);
    let errors = match validate_credential(&form, &state.secrets, &api_urls) {
        Ok(input) => {
            let principal = user.principal();
            let actor = Actor {
                principal: &principal,
                roles: &user.roles,
            };
            match df_db::catalog::save_credential_ref(&state.pool, actor, id, &input).await {
                Ok(_) => {
                    return match credentials_markup(&state).await {
                        Ok(region) => saved(region),
                        Err(response) => *response,
                    };
                }
                Err(DbError::NotFound(_)) => return not_found("The credential reference"),
                Err(DbError::CredentialKind(message)) => {
                    let mut errors = FormErrors::default();
                    errors.add("kind", message);
                    errors
                }
                Err(e) => {
                    let mut errors = FormErrors::default();
                    if let Some(response) = conflict(&mut errors, "name", e) {
                        return response;
                    }
                    errors
                }
            }
        }
        Err(errors) => errors,
    };
    invalid(credential_form(
        &action,
        &form,
        &errors,
        submit,
        &state.secrets,
        &api_urls,
    ))
}
