//! Credential reference pages (`specs/configuration-management/spec.md`): the list and the form
//! with its scheme choice and the check against the store of the scheme (ADR-0067).

use axum::extract::{Form, Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Extension, Router};
use df_core::{CredentialRef, SecretRef};
use df_db::DbError;
use df_db::catalog::{Actor, CredentialRefInput};
use maud::{Markup, html};
use serde::Deserialize;
use uuid::Uuid;

use super::{
    conflict, create_button, form_footer, list_header_with_subtitle, list_page, modal, required,
    saved,
};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::forms::{described_by, field, invalid as invalid_attr};
use crate::components::{
    Cell, FormErrors, Icon, data_table, empty_panel, entry_button, entry_tr, form_error, icon,
    name_cell, text_field, th,
};
use crate::htmx::Region;
use crate::layout::{Nav, Shell};
use crate::responses::{internal_error, invalid, not_found};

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
    /// The scheme of the secret reference, without `://`. Empty when the form shows the fixed
    /// `k8s://` segment (only the Kubernetes store is served).
    secret_ref_scheme: String,
    /// The secret reference after its scheme.
    secret_ref_rest: String,
    /// The stored reference of an edit whose scheme no secret store serves any more.
    #[serde(skip)]
    unserved_reference: Option<SecretRef>,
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

/// Checks the form: the grammar, then the static check of the store that serves the scheme.
fn validate_credential(
    form: &CredentialForm,
    stores: &df_core::SecretStores,
) -> Result<CredentialRefInput, FormErrors> {
    let mut errors = FormErrors::default();
    let name = required(&mut errors, "name", &form.name, "Name");
    let entered = required(
        &mut errors,
        "secret_ref_rest",
        &form.secret_ref_rest,
        "Secret reference",
    );
    let scheme = submitted_scheme(&mut errors, form, stores);
    let secret_ref = scheme.map(|scheme| SecretRef::parse(&format!("{scheme}://{entered}")));
    match secret_ref {
        Some(Ok(secret_ref)) => match stores.check(&secret_ref) {
            Ok(()) => errors.into_result(CredentialRefInput { name, secret_ref }),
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

/// The form of a new reference: the default secret store's scheme preselected.
fn new_credential_values(stores: &df_core::SecretStores) -> CredentialForm {
    CredentialForm {
        secret_ref_scheme: stores.default_scheme().to_owned(),
        ..CredentialForm::default()
    }
}

/// The form of a stored reference: its scheme and the rest. A reference whose scheme no secret
/// store serves (its plugin was removed) gives an empty input, the default scheme and a note.
fn credential_values(c: &CredentialRef, stores: &df_core::SecretStores) -> CredentialForm {
    let scheme = c.secret_ref.scheme();
    if !stores.schemes().iter().any(|s| s == scheme) {
        return CredentialForm {
            unserved_reference: Some(c.secret_ref.clone()),
            name: c.name.clone(),
            ..new_credential_values(stores)
        };
    }
    CredentialForm {
        name: c.name.clone(),
        secret_ref_scheme: scheme.to_owned(),
        secret_ref_rest: c
            .secret_ref
            .as_str()
            .strip_prefix(&format!("{scheme}://"))
            .unwrap_or_default()
            .to_owned(),
        unserved_reference: None,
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

/// The field "Secret reference": the scheme part and the input for the rest.
fn secret_reference_field(
    values: &CredentialForm,
    errors: &FormErrors,
    stores: &df_core::SecretStores,
) -> Markup {
    const HINT_FIXED: &str =
        "Secret name and key in the instance namespace, for example claude/token.";
    const HINT_CHOICE: &str = "k8s: Secret name and key in the instance namespace, for example claude/token. Other schemes: as the secret store plugin describes it.";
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
    field(
        "Secret reference",
        "secret_ref_rest",
        errors,
        Some(hint),
        html! {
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
        },
    )
}

fn credential_form(
    action: &str,
    values: &CredentialForm,
    errors: &FormErrors,
    submit: &str,
    stores: &df_core::SecretStores,
) -> Markup {
    html! {
        form id=(Region::Form.id()) class="space-y-4" hx-post=(action) hx-target=(Region::Form.selector()) hx-swap="outerHTML" {
            (form_error(errors))
            (text_field("Name", "name", &values.name, errors, None))
            (secret_reference_field(values, errors, stores))
            (form_footer(submit))
        }
    }
}

fn credentials_region(refs: &[CredentialRef]) -> Markup {
    html! {
        div id=(Region::ConfigList.id()) {
            (list_header_with_subtitle(
                "Credentials",
                refs.len(),
                Some("References to secrets in a secret store. The values never reach the control plane database."),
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
                            (entry_tr(html! {
                                (name_cell(
                                    entry_button(&format!("/credentials/{}/edit", c.id), &format!("Edit credential reference {}", c.name), &c.name),
                                    html! { span class="font-mono" { (c.secret_ref.as_str()) } },
                                ))
                            }))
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
    Ok(credentials_region(&refs))
}

async fn credentials_list(State(state): State<WebState>, shell: Shell) -> Response {
    match credentials_markup(&state).await {
        Ok(region) => list_page("Credentials", Nav::Credentials, &shell, region),
        Err(response) => *response,
    }
}

async fn credential_new(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to("/credentials").into_response();
    }
    modal(
        "New credential reference",
        credential_form(
            "/credentials",
            &new_credential_values(&state.secrets),
            &FormErrors::default(),
            "Create credential reference",
            &state.secrets,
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
    match df_db::catalog::get_credential_ref(&state.pool, id).await {
        Ok(Some(c)) => modal(
            "Edit credential reference",
            credential_form(
                &format!("/credentials/{id}"),
                &credential_values(&c, &state.secrets),
                &FormErrors::default(),
                "Save",
                &state.secrets,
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
    let errors = match validate_credential(&form, &state.secrets) {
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
    ))
}
