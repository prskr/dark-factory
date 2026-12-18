//! Configuration pages: credential references, projects and personas
//! (`specs/configuration-management/spec.md`).

use axum::extract::{Form, Path, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Extension, Router};
use df_core::routing::{ForgeRoutes, ForgeServing};
use df_core::webhooks::WebhookWake;
use df_core::{ContinuationSummary, CredentialRef, ProjectImage, RewritePolicy, StatusSet};
use df_db::DbError;
use df_db::catalog::{Actor, ProjectInput, ProjectRecord};
use df_db::push_checks::PushPolicy;
use df_db::task_views::ProjectStatusCount;
use maud::{Markup, html};
use serde::Deserialize;
use url::Url;
use uuid::Uuid;

use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::forms::{INPUT_CLASS, field, form_group, select_field_with_hint};
use crate::components::{
    self, ButtonKind, Cell, DialogStyle, FormErrors, HostRole, ICON_BUTTON_CLASS, Icon, TabItem,
    TabsStyle, Tone, action_class, data_table, dialog_with, empty_panel, entry_link, entry_tr,
    forge_icon, form_error, icon, issue_role, name_cell, page_header_with_subtitle,
    phone_profile_menu, project_forge_kind, readonly_field, role_icon, select_field, status_dot,
    submit_button, td, text_field, th,
};
use crate::htmx::Region;
use crate::layout::{Nav, Shell, layout};
use crate::responses::{htmx_location, internal_error, invalid, not_found};
use crate::task_pages::StatusFilter;
use crate::{project_subscriptions, project_webhook};

mod agent_runs;
mod branches;
mod credential_detail;
mod credentials;
mod image_source;
mod mcp_servers;
mod memory_tab;
mod persona_page;
mod personas;
mod project_page;
mod providers;
mod push_policy;
mod routines;
mod signing_key;
mod skill_choice;
mod skill_files;
mod skill_page;
mod skills;

use push_policy::PushPolicyForm;

/// Layout of a task count link in the project list.
const COUNT_CLASS: &str = "inline-flex min-h-11 min-w-7 items-center justify-end gap-1.5 rounded-md px-2 font-mono text-sm tabular-nums lg:min-h-9";

/// The forms are fragments that open as a modal over their list; a plain browser request for one
/// (no `HX-Request` header) goes to the list instead.
pub(crate) fn routes() -> Router<WebState> {
    Router::new()
        .merge(providers::routes())
        .merge(mcp_servers::routes())
        .merge(memory_tab::routes())
        .merge(credentials::routes())
        .route("/projects", get(projects_list).post(project_create))
        .route("/projects/new", get(project_new))
        .route("/projects/forge", get(project_forge))
        .route(
            "/projects/{key}",
            get(project_page::page).post(project_update),
        )
        .merge(personas::routes())
        .merge(routines::routes())
        .merge(skills::routes())
}

// ---------------------------------------------------------------------------------------------
// Validation (pure)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub(crate) struct ProjectForm {
    key: String,
    name: String,
    repo_url: String,
    issue_tracker_url: String,
    /// The image reference of the source `image`.
    image: String,
    /// `image`, `build` or `default`; empty (a form without the choice) means `image`.
    image_source: String,
    base_branch: String,
    adapter_command: String,
    forge_credential_id: String,
    webhook_wake: String,
    /// `never` or `with-lease`; empty when the form doesn't carry the field (the stored value
    /// stays on an edit, the default applies to a new project).
    branch_rewrite_policy: String,
    /// `human` or `parent-agent`; empty like `branch_rewrite_policy`.
    subtask_merge: String,
    /// `mechanical` or `minion`; empty like `branch_rewrite_policy`.
    continuation_summary: String,
    /// One glob per line; missing when the form doesn't carry the field (the stored globs stay on
    /// an edit, the defaults apply to a new project). An empty field means no agent branches.
    agent_branch_globs: Option<String>,
    /// The tab the settings page showed when it was saved; it stays open afterwards.
    tab: String,
    /// The push policy of the "Security" tab of the edit form.
    #[serde(flatten)]
    push: PushPolicyForm,
    /// The checkboxes of the Skills tab (`skills_tab`, `skill_<id>`); keep it after `push`, which
    /// takes its fields first.
    #[serde(flatten)]
    skills: std::collections::HashMap<String, String>,
}

fn required(errors: &mut FormErrors, field: &'static str, value: &str, label: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        errors.add(field, format!("{label} is required."));
    }
    value.to_string()
}

/// Checks that `value` is a URL with a host and the scheme `https`, or `http` when
/// `network.allowPlainHttp` is on.
fn forge_url(errors: &mut FormErrors, field: &'static str, value: &str, allow_plain_http: bool) {
    match Url::parse(value) {
        Ok(url)
            if (url.scheme() == "https" || (allow_plain_http && url.scheme() == "http"))
                && url.host_str().is_some() => {}
        _ if allow_plain_http => errors.add(
            field,
            "Must be an HTTP or HTTPS URL, for example https://git.example.org/o/r.git.",
        ),
        _ => errors.add(
            field,
            "Must be an HTTPS URL, for example https://git.example.org/o/r.git.",
        ),
    }
}

fn optional_uuid(
    errors: &mut FormErrors,
    field: &'static str,
    value: &str,
    known: &[Uuid],
) -> Option<Uuid> {
    if value.is_empty() {
        return None;
    }
    match Uuid::parse_str(value) {
        Ok(id) if known.contains(&id) => Some(id),
        _ => {
            errors.add(field, "Unknown credential reference.");
            None
        }
    }
}

fn validate_project(
    form: &ProjectForm,
    credentials: &[Uuid],
    state: &WebState,
    stored: Option<&ProjectImage>,
) -> Result<ProjectInput, FormErrors> {
    let allow_plain_http = state.allow_plain_http;
    let mut errors = FormErrors::default();
    let key = form.key.trim().to_string();
    if df_core::ProjectKey::new(key.clone()).is_err() {
        errors.add(
            "key",
            "Use 2 to 10 uppercase letters or digits, starting with a letter.",
        );
    }
    let name = required(&mut errors, "name", &form.name, "Name");
    let repo_url = form.repo_url.trim().to_string();
    forge_url(&mut errors, "repo_url", &repo_url, allow_plain_http);
    let issue_tracker_url =
        Some(form.issue_tracker_url.trim().to_string()).filter(|u| !u.is_empty());
    if let Some(url) = &issue_tracker_url {
        forge_url(&mut errors, "issue_tracker_url", url, allow_plain_http);
    }
    let image = image_source::validate(
        &state.image_sources,
        stored,
        &form.image_source,
        &form.image,
        &mut errors,
    );
    let base_branch = required(&mut errors, "base_branch", &form.base_branch, "Base branch");
    let forge_credential_id = optional_uuid(
        &mut errors,
        "forge_credential_id",
        &form.forge_credential_id,
        credentials,
    );
    let adapter_command = shlex::split(&form.adapter_command).unwrap_or_else(|| {
        errors.add("adapter_command", "The quotes are not closed.");
        Vec::new()
    });
    let webhook_wake = form.webhook_wake.parse().unwrap_or_else(|_unknown| {
        errors.add("webhook_wake", "Choose who wakes tasks.");
        WebhookWake::default()
    });
    let branch_rewrite_policy = if form.branch_rewrite_policy.is_empty() {
        RewritePolicy::default()
    } else {
        form.branch_rewrite_policy
            .parse()
            .unwrap_or_else(|_unknown| {
                errors.add("branch_rewrite_policy", "Choose a branch rewrite policy.");
                RewritePolicy::default()
            })
    };
    let subtask_merge = branches::parse_subtask_merge(&mut errors, &form.subtask_merge);
    let continuation_summary = agent_runs::parse(&mut errors, &form.continuation_summary);
    let agent_branch_globs =
        branches::parse_agent_branches(&mut errors, form.agent_branch_globs.as_deref());
    errors.into_result(ProjectInput {
        key,
        name,
        repo_url,
        issue_tracker_url,
        image,
        base_branch,
        // Empty means the instance's harness image and adapter.
        adapter_command,
        forge_credential_id,
        webhook_wake,
        branch_rewrite_policy,
        agent_branch_globs,
        subtask_merge,
        continuation_summary,
    })
}

/// Where a create or edit form posts: the collection and, when editing, the entity. The form
/// carries the id in a hidden field so that a refresh can render it again in the same mode.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FormTarget {
    collection: &'static str,
    id: Option<Uuid>,
}

impl FormTarget {
    fn new(collection: &'static str, id: Option<Uuid>) -> Self {
        Self { collection, id }
    }

    /// From the hidden `entity_id` of a posted form: empty (or not an id) means create.
    fn posted(collection: &'static str, entity_id: &str) -> Self {
        Self::new(collection, entity_id.parse().ok())
    }

    fn is_create(self) -> bool {
        self.id.is_none()
    }

    fn action(self) -> String {
        self.id.map_or_else(
            || self.collection.to_string(),
            |id| format!("{}/{id}", self.collection),
        )
    }

    fn id_field(self) -> Markup {
        html! { input type="hidden" name="entity_id" value=(self.id.map_or_default(|id| id.to_string())); }
    }
}

/// The credential reference that the form of a consumer accepting only tokens (a model provider,
/// an MCP server) submitted as `raw`: its id, or the message for the field.
pub(crate) fn chosen_token(credentials: &[CredentialRef], raw: &str) -> Result<Uuid, &'static str> {
    let chosen = Uuid::parse_str(raw)
        .ok()
        .and_then(|id| credentials.iter().find(|c| c.id.as_uuid() == id));
    match chosen {
        Some(c) if c.kind.is_token() => Ok(c.id.as_uuid()),
        Some(_) => Err("This credential reference is not a token."),
        None => Err("Choose a credential reference."),
    }
}

/// `name (secret reference)`, or the name alone for a reference without one (`oauth`).
fn credential_label(c: &CredentialRef) -> String {
    match c.secret_ref() {
        Some(secret_ref) => format!("{} ({secret_ref})", c.name),
        None => c.name.clone(),
    }
}

/// Puts a database conflict on the field it belongs to; any other error is an error page.
fn conflict(errors: &mut FormErrors, field: &'static str, error: DbError) -> Option<Response> {
    match error {
        DbError::Conflict(message) => {
            errors.add(field, message);
            None
        }
        other => Some(internal_error(&other)),
    }
}

/// Why a valid form was not stored: an answer to send, or errors at fields.
pub(crate) enum Failed {
    Response(Box<Response>),
    Errors(FormErrors),
}

/// Errors with one message at `field`.
pub(crate) fn single(field: &'static str, message: String) -> FormErrors {
    let mut errors = FormErrors::default();
    errors.add(field, message);
    errors
}

/// The redirect URI of the credential reference whose ID (`credential_id`, a hidden field) a form
/// chose when it was rendered (ADR-0071).
pub(crate) fn form_redirect_uri(state: &WebState, credential_id: &str) -> Option<String> {
    Uuid::parse_str(credential_id)
        .ok()
        .and_then(|id| crate::oauth_connect::redirect_uri(state, id))
}

/// The ID a new credential reference gets: the one its form chose. It must be a UUID that no
/// reference has; anything else is refused at the form, nothing stored.
pub(crate) async fn new_credential_id(
    state: &WebState,
    credential_id: &str,
) -> Result<Uuid, Failed> {
    let refused = || Failed::Errors(single("", "Start again: open a new form.".to_owned()));
    let chosen = Uuid::parse_str(credential_id).map_err(|_invalid| refused())?;
    match df_db::catalog::get_credential_ref(&state.pool, chosen).await {
        Ok(None) => Ok(chosen),
        Ok(Some(_)) => Err(refused()),
        Err(e) => Err(Failed::Response(Box::new(internal_error(&e)))),
    }
}

// ---------------------------------------------------------------------------------------------
// Shared: modals, saved lists, plain-browser redirects
// ---------------------------------------------------------------------------------------------

/// A form as modal over its list. `form` carries the `#form` the submit swaps.
pub(crate) fn modal(title: &str, form: Markup) -> Response {
    dialog_with("modal", title, DialogStyle::Form, form).into_response()
}

/// Like [`modal`], 896 px wide, for the model provider form (a form with tabs, [`tabbed_form`]).
pub(crate) fn wider_modal(title: &str, form: Markup) -> Response {
    dialog_with("modal", title, DialogStyle::Wider, form).into_response()
}

/// Answer of a successful save: the updated list replaces the old one and the modal closes.
pub(crate) fn saved(list: Markup) -> Response {
    saved_into(Region::ConfigList.selector(), list)
}

/// [`saved`] for a region other than `#config-list`: `target` is the selector of the region.
pub(crate) fn saved_into(target: &'static str, region: Markup) -> Response {
    let mut response = region.into_response();
    let headers = response.headers_mut();
    headers.insert("HX-Retarget", HeaderValue::from_static(target));
    headers.insert("HX-Reswap", HeaderValue::from_static("outerHTML"));
    headers.insert("HX-Trigger", HeaderValue::from_static("modal-close"));
    response
}

/// A button that opens a form fragment as modal.
pub(crate) fn open_modal(href: &str, label: &str, class: &str, content: Markup) -> Markup {
    html! {
        button type="button" hx-get=(href) hx-target=(Region::ComposerSlot.selector()) hx-swap="innerHTML" aria-label=(label) title=[(!label.is_empty()).then_some(label)] class=(class) { (content) }
    }
}

/// An edit button of a list entry.
pub(crate) fn edit_button(href: &str, label: &str) -> Markup {
    open_modal(href, label, ICON_BUTTON_CLASS, icon(Icon::Pencil))
}

/// The primary create button of a list page.
pub(crate) fn create_button(href: &str, label: &str) -> Markup {
    open_modal(
        href,
        "",
        action_class(ButtonKind::Primary),
        html! { (icon(Icon::Plus)) (label) },
    )
}

/// A list page around its live region (`#config-list`), at the full width of the content area.
pub(crate) fn list_page(title: &str, nav: Nav, shell: &Shell, region: Markup) -> Response {
    layout(title, nav, shell, region).into_response()
}

/// Header of a list: title with the number of entries, the create button and, on phones, the
/// profile menu of `shell`. Part of the live region, so a save updates the count.
pub(crate) fn list_header(
    title: &str,
    count: usize,
    create: Markup,
    shell: Option<&Shell>,
) -> Markup {
    list_header_with_subtitle(title, count, None, create, shell)
}

/// [`list_header`] with a muted line below the title.
pub(crate) fn list_header_with_subtitle(
    title: &str,
    count: usize,
    subtitle: Option<&str>,
    create: Markup,
    shell: Option<&Shell>,
) -> Markup {
    page_header_with_subtitle(
        title,
        Some(count),
        subtitle,
        html! {
            div class="flex items-center gap-2" {
                (create)
                @if let Some(shell) = shell { (phone_profile_menu(shell)) }
            }
        },
    )
}

/// Hides a save button of a settings page while a tab without save (`data-nosave`) is open: the
/// page's root is the group `page`, the open tab is the one with `aria-selected`, which Alpine keeps
/// current.
const HIDE_SAVE: &str = "group-has-[[data-nosave][aria-selected=true]]/page:hidden";

/// The back link of a settings page: the list it belongs to.
pub(crate) struct SettingsBack<'a> {
    pub(crate) href: &'a str,
    pub(crate) label: &'a str,
}

/// The frame of a settings page (project, model provider): the back link, the header row with the
/// `heading` markup, the `#save-status` live region and the save button bound to `form="form"`,
/// then `body` (the form). `id` is the id of the page's root element. The frame starts next to the
/// settings sidebar and is at most 1280 px wide, so the save button stays near the fields on wide
/// screens.
pub(crate) fn settings_page_frame(
    id: &str,
    back: SettingsBack<'_>,
    heading: Markup,
    save_label: &str,
    body: Markup,
) -> Markup {
    html! {
        div id=(id) class="group/page max-w-7xl" {
            a href=(back.href) class="mb-3 inline-flex min-h-11 items-center gap-1 text-sm text-muted hover:text-text lg:min-h-9" {
                (icon(Icon::ChevronLeft)) (back.label)
            }
            div class="mb-5 flex flex-wrap items-center justify-between gap-x-4 gap-y-2" {
                (heading)
                div class="flex items-center gap-3" {
                    div id="save-status" role="status" aria-live="polite" class="text-sm" {}
                    span class="hidden md:block" {
                        button type="submit" form="form" class={(action_class(ButtonKind::Primary)) " " (HIDE_SAVE)} { (save_label) }
                    }
                }
            }
            (body)
        }
    }
}

/// The answer of a successful save on a settings page: the re-rendered `form` and, out of band,
/// the `heading` (the name may have changed; `heading_id` is its id) and the `message` in the
/// `#save-status` live region of [`settings_page_frame`].
pub(crate) fn saved_response(
    form: Markup,
    heading_id: &str,
    heading: Markup,
    message: &str,
) -> Response {
    saved_markup(form, heading_id, heading, message).into_response()
}

/// The body of [`saved_response`], for a page that adds more out-of-band parts.
pub(crate) fn saved_markup(
    form: Markup,
    heading_id: &str,
    heading: Markup,
    message: &str,
) -> Markup {
    html! {
        (form)
        template hx type="partial" hx-target={"#" (heading_id)} hx-swap="outerHTML" { (heading) }
        template hx type="partial" hx-target="#save-status" hx-swap="innerHTML" {
            span class="inline-flex items-center gap-1.5 text-accent-strong" { (icon(Icon::Check)) (message) }
        }
    }
}

/// The rows of a modal form: one column on phones, two from 768 px.
pub(crate) fn form_grid(fields: Markup) -> Markup {
    html! { div class="grid grid-cols-1 gap-4 md:grid-cols-2" { (fields) } }
}

/// A field that takes the whole row of a [`form_grid`].
pub(crate) fn full_row(field: Markup) -> Markup {
    html! { div class="md:col-span-2" { (field) } }
}

/// Bottom right of a modal form: Cancel (closes the dialog) and the primary action.
pub(crate) fn form_footer(submit_label: &str) -> Markup {
    footer("mt-5 border-t border-border pt-3", submit_label)
}

fn footer(class: &str, submit_label: &str) -> Markup {
    html! {
        div class={"flex justify-end gap-2 " (class)} {
            button type="button" "x-on:click"="$el.closest('dialog').close()" class=(action_class(ButtonKind::Secondary)) { "Cancel" }
            (submit_button(ButtonKind::Primary, submit_label))
        }
    }
}

/// A tab of a [`tabbed_form`].
pub(crate) struct Tab {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    /// Whether the form's save buttons show while the tab is open; a tab with its own dialogs and
    /// actions has none (`data-nosave`).
    pub(crate) saves: bool,
    pub(crate) panel: Markup,
}

/// A form with tabs, one panel per tab; `open` is the id of the tab shown first. The Alpine
/// component `tabs` (`scripts/tabs.ts`) switches them. `style` is [`TabsStyle::Underline`] on a
/// page: the open tab is in the URL (`?tab=`, see `scripts/tabs.ts`) and posted as `tab`, the
/// submit button of the page's header (`form="form"`) saves, and below 768 px a full-width one
/// ends the form instead. [`TabsStyle::Side`] is a wide modal: the tabs on the left (on top below
/// 768 px) and the footer with Cancel across the full width.
pub(crate) fn tabbed_form(
    action: &str,
    errors: &FormErrors,
    tabs: &[Tab],
    open: &str,
    submit: &str,
    style: TabsStyle,
) -> Markup {
    render_tabbed_form(action, errors, tabs, open, (submit, style), None)
}

/// [`tabbed_form`] of a page whose phone footer is `phone_footer` instead of the full-width save
/// button: the page's own buttons (`type="submit"` saves the form).
pub(crate) fn tabbed_page_form(
    action: &str,
    errors: &FormErrors,
    tabs: &[Tab],
    open: &str,
    phone_footer: Markup,
) -> Markup {
    let style = TabsStyle::Underline;
    render_tabbed_form(action, errors, tabs, open, ("", style), Some(phone_footer))
}

fn render_tabbed_form(
    action: &str,
    errors: &FormErrors,
    tabs: &[Tab],
    open: &str,
    (submit, style): (&str, TabsStyle),
    phone_footer: Option<Markup>,
) -> Markup {
    let page = style == TabsStyle::Underline;
    let (form_class, content_class) = if page {
        (
            "md:rounded-xl md:border md:border-border md:bg-panel",
            "min-w-0 flex-1 space-y-4 py-5 md:px-6",
        )
    } else {
        ("", "min-w-0 flex-1 space-y-4 px-4 py-5 md:px-6")
    };
    let panel_ids: Vec<String> = tabs.iter().map(|t| format!("panel-{}", t.id)).collect();
    let items: Vec<TabItem<'_>> = tabs
        .iter()
        .zip(&panel_ids)
        .map(|(tab, panel_id)| TabItem {
            id: tab.id,
            panel_id,
            label: tab.label,
            count: None,
            no_save: !tab.saves,
        })
        .collect();
    html! {
        form id=(Region::Form.id()) class=(form_class) hx-post=(action) hx-target=(Region::Form.selector()) hx-swap="outerHTML"
            x-data={"tabs(" (serde_json::Value::from(open).to_string()) ", " (page) ")"} {
            @if page { input type="hidden" name="tab" value=(open) ":value"="tab"; }
            div class=(if page { "flex flex-col" } else { "flex flex-col md:flex-row" }) {
                (components::tabs("Sections", style, &items, open))
                div class=(content_class) {
                    (form_error(errors))
                    @for tab in tabs {
                        div role="tabpanel" id={"panel-" (tab.id)} aria-labelledby={"tab-" (tab.id)} class="space-y-6"
                            "x-show"={"tab === '" (tab.id) "'"} x-cloak[tab.id != open] { (tab.panel) }
                    }
                }
            }
            @if let Some(footer) = phone_footer {
                (footer)
            } @else if page {
                div class="pt-2 pb-5 md:hidden" {
                    button type="submit" class={(action_class(ButtonKind::Primary)) " w-full " (HIDE_SAVE)} { (submit) }
                }
            } @else {
                (footer("border-t border-border px-4 pt-3 pb-5 md:px-6", submit))
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Projects
// ---------------------------------------------------------------------------------------------

/// The adapter command as the field shows it: arguments with whitespace or quotes are quoted, so
/// that saving the field unchanged stores the same arguments.
fn adapter_command_text(arguments: &[String]) -> String {
    shlex::try_join(arguments.iter().map(String::as_str))
        // Only an argument with a NUL byte fails, and parsing never produces one.
        .unwrap_or_else(|_nul| arguments.join(" "))
}

fn project_values(p: &ProjectRecord, push_policy: &PushPolicy) -> ProjectForm {
    ProjectForm {
        key: p.key.clone(),
        name: p.name.clone(),
        repo_url: p.repo_url.clone(),
        issue_tracker_url: p.issue_tracker_url.clone().unwrap_or_default(),
        image: p.image.reference().unwrap_or_default().to_owned(),
        image_source: p.image.source().to_owned(),
        base_branch: p.base_branch.clone(),
        adapter_command: adapter_command_text(&p.adapter_command),
        forge_credential_id: p.forge_credential_id.map_or_default(|id| id.to_string()),
        webhook_wake: p.webhook_wake.as_str().to_string(),
        branch_rewrite_policy: p.branch_rewrite_policy.as_str().to_string(),
        subtask_merge: p.subtask_merge.as_str().to_string(),
        continuation_summary: p.continuation_summary.as_str().to_string(),
        agent_branch_globs: Some(p.agent_branch_globs.join("\n")),
        tab: String::new(),
        push: PushPolicyForm::from_policy(push_policy),
        skills: std::collections::HashMap::new(),
    }
}

/// The forge credentials a project on `repo_url` may use: every credential the route of the
/// repository accepts (`credential_fits`; a token fits everywhere, an `oauth` credential only the
/// Forgejo route of its issuer).
fn credential_options(
    credentials: &[CredentialRef],
    repo_url: &str,
    forges: &ForgeRoutes,
) -> Vec<(String, String)> {
    credentials
        .iter()
        .filter(|c| !c.kind.is_connected_by_flow() || forges.fits(repo_url, &c.kind))
        .map(|c| (c.id.to_string(), c.name.clone()))
        .collect()
}

fn wake_options() -> Vec<(String, String)> {
    WebhookWake::ALL
        .iter()
        .map(|wake| {
            let label = match wake {
                WebhookWake::None => "Nobody",
                WebhookWake::Members => "Members with write access",
                WebhookWake::Anyone => "Anyone",
            };
            (wake.as_str().to_string(), label.to_string())
        })
        .collect()
}

/// What the forge feedback of the project form shows: an icon per URL field and one hint.
struct ForgeFeedback {
    repo_icon: Markup,
    issue_icon: Markup,
    hint: String,
}

/// The integration the typed URLs map to through the routing table (design D7); an issue tracker
/// on the repository's host uses it too.
fn forge_feedback(forges: &ForgeRoutes, repo_url: &str, issue_url: &str) -> ForgeFeedback {
    let serving = forges.forge_for_repo_url(repo_url);
    let served = serving.kind();
    // A typed but unparsable tracker URL still shows the issue icon.
    let issue_icon = if issue_url.trim().is_empty() {
        html! {}
    } else {
        let role = issue_role(served.as_ref(), repo_url, issue_url)
            .map_or(HostRole::IssueTracker, |(_, r)| r);
        role_icon(&role)
    };
    let hint = match (&serving, serving.plugin_kind()) {
        (ForgeServing::Served { .. }, Some(kind)) => format!(
            "Served by the {} integration; pull requests and issues use it.",
            kind.label()
        ),
        (ForgeServing::NotLoaded { default: false, .. }, Some(kind)) => format!(
            "The {} integration claims this host but is not loaded: pull request and issue features are unavailable.",
            kind.label()
        ),
        (ForgeServing::NotLoaded { default: true, .. }, Some(kind)) => format!(
            "The default {} integration is not loaded: pull request and issue features are unavailable.",
            kind.label()
        ),
        (ForgeServing::Unrouted, _) | (_, None) => {
            "No forge integration applies: pull request and issue features are unavailable."
                .to_string()
        }
    };
    ForgeFeedback {
        repo_icon: forge_icon(served.as_ref()),
        issue_icon,
        hint,
    }
}

/// A URL field with the forge icon inside it; typing refreshes the icons and the hint.
fn url_field(
    label: &str,
    name: &str,
    icon_id: &str,
    value: &str,
    errors: &FormErrors,
    icon: &Markup,
    hint: Option<&str>,
) -> Markup {
    let mut describedby = vec![];
    if hint.is_some() {
        describedby.push(format!("{name}-hint"));
    }
    if errors.get(name).is_some() {
        describedby.push(format!("{name}-error"));
    }
    field(
        label,
        name,
        errors,
        hint,
        html! {
            div class="relative" {
                span id=(icon_id) class="pointer-events-none absolute inset-y-0 left-3 flex items-center text-muted" { (icon) }
                input id=(name) name=(name) type="text" value=(value) class={(INPUT_CLASS) " pl-10"}
                    hx-get="/projects/forge" hx-trigger="keyup changed delay:300ms"
                    hx-include="[name=repo_url],[name=issue_tracker_url]" hx-swap="none"
                    aria-invalid=[errors.get(name).map(|_| "true")]
                    aria-describedby=[(!describedby.is_empty()).then(|| describedby.join(" "))];
            }
        },
    )
}

/// Who the project form is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Editing {
    /// A new project: the groups of "General" in a modal, without tabs.
    No,
    /// An existing project, on its settings page: the tabs "General" and "Security".
    AsMember,
    /// An existing project, edited by an admin: also the tab "Integrations".
    AsAdmin,
}

impl Editing {
    fn of(existing: bool, user: &CurrentUser) -> Self {
        match (existing, user.has_role(crate::auth::ADMIN_ROLE)) {
            (false, _) => Self::No,
            (true, false) => Self::AsMember,
            (true, true) => Self::AsAdmin,
        }
    }
}

/// The groups Project, Repository, Sandbox, Forge events and Agent runs: the "General" tab and the
/// new-project form.
fn general_groups(
    values: &ProjectForm,
    errors: &FormErrors,
    credentials: &[CredentialRef],
    state: &WebState,
    context: &FormContext<'_>,
) -> Markup {
    let editing = context.editing;
    let feedback = forge_feedback(&state.forges, &values.repo_url, &values.issue_tracker_url);
    let repo_hint = (!state.allow_plain_http).then_some("HTTPS only.");
    html! {
        (form_group("Project", form_grid(html! {
            (key_field(&values.key, errors, editing != Editing::No))
            (text_field("Name", "name", &values.name, errors, None))
        })))
        (form_group("Repository", form_grid(html! {
            (full_row(html! {
                (url_field("Repository URL", "repo_url", "repo-forge", &values.repo_url, errors, &feedback.repo_icon, repo_hint))
                p id="forge-hint" aria-live="polite" class="mt-1 text-xs text-muted" { (feedback.hint) }
            }))
            (text_field("Base branch", "base_branch", &values.base_branch, errors, None))
            (select_field("Forge credential", "forge_credential_id", &credential_options(credentials, &values.repo_url, &state.forges),
                &values.forge_credential_id, Some("None"), errors))
            (full_row(url_field("Issue tracker URL", "issue_tracker_url", "issue-forge", &values.issue_tracker_url, errors, &feedback.issue_icon, Some("Optional."))))
        })))
        (form_group("Sandbox", form_grid(html! {
            (full_row(project_image(values, errors, state, context)))
            (full_row(text_field("Adapter command (optional)", "adapter_command", &values.adapter_command, errors,
                Some("Leave empty to use the instance's harness image. Set it when the project image already contains the adapter. Arguments use shell-style quoting: 'two words' is one argument."))))
        })))
        (form_group("Forge events", form_grid(html! {
            (full_row(select_field_with_hint("Wake tasks on reviews and mentions", "webhook_wake", &wake_options(),
                &values.webhook_wake, None,
                Some("Reviews and @mentions of the bot account wake the task. Merged or closed PRs and failed checks apply regardless."),
                errors)))
        })))
        (form_group("Agent runs", form_grid(html! {
            (full_row(agent_runs::field(&values.continuation_summary, context.minion_on, errors)))
        })))
    }
}

/// The choice of the project image and, for a stored project, its builds: the build list shows
/// while "Build from repository" is chosen, also before it is saved.
fn project_image(
    values: &ProjectForm,
    errors: &FormErrors,
    state: &WebState,
    context: &FormContext<'_>,
) -> Markup {
    let stored = context.project.map(|project| &project.image);
    html! {
        div x-data=(image_source::source_state(&values.image_source)) class="space-y-4" {
            (image_source::choices(
                &state.image_sources,
                &image_source::Values { source: &values.image_source, image: &values.image, stored },
                errors,
            ))
            @if let Some(project) = context.project {
                div "x-show"="source === 'build'" x-cloak[values.image_source != "build"] {
                    (crate::image_builds::section(
                        &crate::image_builds::Section {
                            project,
                            builds: context.builds,
                            enabled: state.image_sources.build.enabled(),
                            refusal: None,
                        },
                        jiff::Timestamp::now(),
                    ))
                }
            }
        }
    }
}

/// What the project form is rendered for.
#[derive(Clone, Copy)]
struct FormContext<'a> {
    editing: Editing,
    /// The stored project; the Integrations tab describes it, not the values typed into the form.
    project: Option<&'a ProjectRecord>,
    /// The builds of the stored project, newest first.
    builds: &'a [df_db::image_builds::ImageBuild],
    /// The tab to open (the URL's or the posted one); a re-rendered form with errors opens the tab
    /// of its first error instead.
    tab: &'a str,
    /// The skills and the checked ones of the Skills tab; none for a new project.
    skills: Option<&'a skill_choice::SkillChoice>,
    /// The filters of the Memory tab in the page's URL.
    memory_filters: Option<&'a memory_tab::Filters>,
    /// Whether the instance has a factory minion model (the field "Continuation summary").
    minion_on: bool,
}

/// The project form: untabbed for a new project, the tabs of the settings page otherwise.
fn project_form(
    action: &str,
    values: &ProjectForm,
    errors: &FormErrors,
    credentials: &[CredentialRef],
    state: &WebState,
    context: FormContext<'_>,
) -> Markup {
    let FormContext {
        editing,
        project,
        tab: requested_tab,
        skills,
        memory_filters,
        ..
    } = context;
    let general = general_groups(values, errors, credentials, state, &context);
    if editing == Editing::No {
        return html! {
            form id=(Region::Form.id()) class="space-y-4" hx-post=(action) hx-target=(Region::Form.selector()) hx-swap="outerHTML" {
                (form_error(errors))
                div class="space-y-6" { (general) }
                (form_footer("Create project"))
            }
        };
    }
    let mut tabs = vec![
        Tab {
            id: "general",
            label: "General",
            saves: true,
            panel: general,
        },
        Tab {
            id: "security",
            label: "Security",
            saves: true,
            panel: html! {
                (form_group("Push checks", push_policy::panel(&values.push, errors)))
                (form_group("Branches", branches::group(
                    &values.branch_rewrite_policy,
                    &values.subtask_merge,
                    values.agent_branch_globs.as_deref().unwrap_or_default(),
                    errors,
                )))
            },
        },
    ];
    if let Some(project) = project {
        tabs.push(Tab {
            id: "egress",
            label: "Egress",
            saves: false,
            panel: crate::egress::project_tab::placeholder(&project.key),
        });
    }
    if let (Editing::AsAdmin, Some(project)) = (editing, project) {
        tabs.push(Tab {
            id: "integrations",
            label: "Integrations",
            saves: true,
            panel: html! {
                (project_subscriptions::lifecycle_group(&values.key))
                (project_webhook::group(state, project))
            },
        });
    }
    if let (Editing::AsAdmin, Some(project)) = (editing, project) {
        tabs.push(Tab {
            id: "mcp-servers",
            label: "MCP servers",
            saves: false,
            panel: mcp_servers::project_tab::panel(&project.key),
        });
    }
    if let Some(skills) = skills {
        tabs.push(Tab {
            id: "skills",
            label: "Skills",
            saves: true,
            panel: skills.panel(
                "Every run of a task in this project gets the checked skills, whatever its persona. Built-in skills reach every run.",
                false,
            ),
        });
    }
    tabs.extend(project.map(|project| memory_tab::tab(&project.key, memory_filters)));
    let open = if errors.is_empty() {
        tabs.iter()
            .find(|tab| tab.id == requested_tab)
            .map_or("general", |tab| tab.id)
    } else if errors.fields().all(|f| push_policy::FIELDS.contains(&f)) {
        "security"
    } else {
        "general"
    };
    tabbed_form(
        action,
        errors,
        &tabs,
        open,
        "Save project",
        TabsStyle::Underline,
    )
}

/// The key: typed when a project is created, shown read-only afterwards (it never changes).
fn key_field(value: &str, errors: &FormErrors, locked: bool) -> Markup {
    if locked {
        readonly_field(
            "Key",
            "key",
            value,
            errors,
            Some("The key cannot change after creation."),
        )
    } else {
        text_field(
            "Key",
            "key",
            value,
            errors,
            Some("For example DF; tasks become DF-1, DF-2."),
        )
    }
}

fn new_project_values() -> ProjectForm {
    ProjectForm {
        base_branch: "main".into(),
        webhook_wake: WebhookWake::default().as_str().to_string(),
        continuation_summary: ContinuationSummary::default().as_str().to_string(),
        ..ProjectForm::default()
    }
}

/// `GET /projects/forge?repo_url=..&issue_tracker_url=..`: the icons and the hint of the project
/// form for the typed URLs, as htmx partials. The query is read leniently because htmx sends the
/// field it fires from twice.
async fn project_forge(State(state): State<WebState>, RawQuery(query): RawQuery) -> Response {
    let value = |name: &str| {
        url::form_urlencoded::parse(query.as_deref().unwrap_or_default().as_bytes())
            .find(|(key, _)| key == name)
            .map_or_default(|(_, v)| v.into_owned())
    };
    let feedback = forge_feedback(
        &state.forges,
        &value("repo_url"),
        &value("issue_tracker_url"),
    );
    html! {
        template hx type="partial" hx-target="#repo-forge" hx-swap="innerHTML" { (feedback.repo_icon) }
        template hx type="partial" hx-target="#issue-forge" hx-swap="innerHTML" { (feedback.issue_icon) }
        template hx type="partial" hx-target="#forge-hint" hx-swap="innerHTML" { (feedback.hint) }
    }
    .into_response()
}

/// The four counters of the project list: the task list filter each one links to (its label,
/// query value and statuses) and its dot color.
const COLUMNS: [(StatusFilter, Tone); 4] = [
    (StatusFilter::Queued, Tone::Queued),
    (StatusFilter::Running, Tone::Running),
    (StatusFilter::Waiting, Tone::Waiting),
    (StatusFilter::Done, Tone::Completed),
];

/// Number of tasks of a project per column of the project list.
struct Counts([i64; 4]);

impl Counts {
    /// Folds the grouped counts of one project into the four columns (design D6).
    fn of(project: &ProjectRecord, counts: &[ProjectStatusCount]) -> Self {
        Self(COLUMNS.map(|(filter, _tone)| {
            let statuses = filter.group().map_or(&[][..], StatusSet::statuses);
            counts
                .iter()
                .filter(|c| c.project_id == project.id && statuses.contains(&c.status))
                .map(|c| c.count)
                .sum()
        }))
    }

    /// `(task list filter, dot color, count)` per column.
    fn columns(&self) -> [(StatusFilter, Tone, i64); 4] {
        let [n0, n1, n2, n3] = self.0;
        let [(f0, t0), (f1, t1), (f2, t2), (f3, t3)] = COLUMNS;
        [(f0, t0, n0), (f1, t1, n1), (f2, t2, n2), (f3, t3, n3)]
    }
}

/// The link target and the accessible name of a count: the task list of the project with exactly
/// the statuses of the count.
fn count_target(project: &str, status: &str, label: &str, count: i64) -> (String, String) {
    (
        format!("/tasks?project={project}&status={status}"),
        format!(
            "{label}: {count} {} of {project}",
            if count == 1 { "task" } else { "tasks" }
        ),
    )
}

/// A count in the desktop table: a link above the row's cover (`relative z-10`). A zero is no
/// link, it is only announced.
fn count_link_desktop(project: &str, status: &str, label: &str, count: i64) -> Markup {
    let (href, name) = count_target(project, status, label, count);
    if count == 0 {
        return html! { span class="sr-only" { (name) } };
    }
    html! {
        a href=(href) aria-label=(name) class={"relative z-10 " (COUNT_CLASS) " text-accent-strong underline"} { (count) }
    }
}

/// A count in the phone card: "<dot> <number> <state>", a zero is muted.
fn count_link_phone(project: &str, status: &str, label: &str, count: i64, dot: Tone) -> Markup {
    let (href, name) = count_target(project, status, label, count);
    let tone = if count == 0 {
        "text-faint"
    } else {
        "text-accent-strong underline"
    };
    html! {
        a href=(href) aria-label=(name) class={(COUNT_CLASS) " " (tone)} {
            (status_dot(dot))
            span { (count) }
            span class="font-sans text-meta" { (label.to_lowercase()) }
        }
    }
}

/// A repository URL as the desktop list shows it: `https://` or `http://` and a trailing `.git`
/// removed. Other forms (`ssh://`, `git@host:path`) stay as they are.
fn repo_display(url: &str) -> &str {
    let host_and_path = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    host_and_path.map_or(url, |rest| rest.strip_suffix(".git").unwrap_or(rest))
}

/// The edit action of a project in the list: a link to its settings page.
fn project_link(key: &str, class: &str) -> Markup {
    html! {
        a href={"/projects/" (key)} aria-label={"Edit project " (key)} title={"Edit project " (key)} class=(class) {
            (icon(Icon::Pencil))
        }
    }
}

fn projects_region(
    projects: &[ProjectRecord],
    counts: &[ProjectStatusCount],
    forges: &ForgeRoutes,
    shell: &Shell,
) -> Markup {
    html! {
        div id=(Region::ConfigList.id()) {
            (list_header("Projects", projects.len(), create_button("/projects/new", "New project"), Some(shell)))
            @if projects.is_empty() {
                (empty_panel(
                    "No projects yet",
                    "A project ties a repository and a sandbox image to the tasks that run on it.",
                    html! {
                        (create_button("/projects/new", "New project"))
                        p class="text-sm text-muted" {
                            "Private repositories need a forge token: add it as a "
                            a href="/credentials" class="text-accent-strong underline" { "credential reference" } " first."
                        }
                    },
                ))
            } @else {
                div class="hidden min-w-0 md:block" {
                    (data_table(
                        html! {
                            (th(Cell::Text, html! { span class="sr-only" { "Key" } })) (th(Cell::First, html! { "Project" }))
                            @for (filter, tone) in COLUMNS {
                                (th(Cell::Number, html! {
                                    span class="inline-flex items-center gap-1.5" {
                                        (status_dot(tone))
                                        (filter.label())
                                    }
                                }))
                            }
                        },
                        html! {
                            @for p in projects {
                                @let c = Counts::of(p, counts);
                                (entry_tr(html! {
                                    td class="py-3.5 pr-0 pl-5" {
                                        span class="rounded-md bg-sunk px-2 py-0.5 font-mono text-xs font-medium text-muted group-hover:bg-panel" { (p.key) }
                                    }
                                    (name_cell(entry_link(&format!("/projects/{}", p.key), &p.name), html! {
                                        span class="flex items-center gap-1.5" {
                                            (forge_icon(project_forge_kind(forges, p).as_ref()))
                                            span class="min-w-0 truncate font-mono" { (repo_display(&p.repo_url)) }
                                            (icon(Icon::Git))
                                            span class="shrink-0 font-mono" { (p.base_branch) }
                                        }
                                    }))
                                    @for (filter, _tone, n) in c.columns() { (td(Cell::Number, count_link_desktop(&p.key, filter.as_str(), filter.label(), n))) }
                                }))
                            }
                        },
                    ))
                }
                ul class="divide-y divide-border rounded-xl border border-border bg-panel md:hidden" {
                    @for p in projects {
                        @let c = Counts::of(p, counts);
                        li class="flex items-stretch" {
                            div class="min-w-0 flex-1 space-y-2 py-3.5 pr-1 pl-4" {
                                div class="flex items-center gap-2.5" {
                                    span class="rounded-md bg-sunk px-2 py-0.5 font-mono text-xs font-medium text-muted" { (p.key) }
                                    a href={"/projects/" (p.key)} class="min-w-0 flex-1 truncate text-base font-medium" { (p.name) }
                                    a href={"/tasks?status=all&project=" (p.key)} aria-label={"Tasks of " (p.name)}
                                        class="inline-flex min-h-11 items-center gap-0.5 text-meta font-medium text-accent-strong" { "Tasks" (icon(Icon::ChevronRight)) }
                                }
                                div class="flex items-center gap-2 font-mono text-xs text-muted" {
                                    (forge_icon(project_forge_kind(forges, p).as_ref()))
                                    span class="truncate" { (p.repo_url) }
                                }
                                div class="flex flex-wrap gap-x-3.5" {
                                    @for (filter, tone, n) in c.columns() { (count_link_phone(&p.key, filter.as_str(), filter.label(), n, tone)) }
                                }
                            }
                            (project_link(&p.key, "flex w-12 shrink-0 items-center justify-center self-stretch text-muted"))
                        }
                    }
                }
            }
        }
    }
}

async fn projects_markup(state: &WebState, user: &CurrentUser) -> Result<Markup, Box<Response>> {
    let (projects, counts) = tokio::try_join!(
        df_db::catalog::list_projects(&state.pool),
        df_db::task_views::project_status_counts(&state.pool)
    )
    .map_err(|e| Box::new(internal_error(&e)))?;
    Ok(projects_region(
        &projects,
        &counts,
        &state.forges,
        &Shell::new(user, state).await,
    ))
}

async fn projects_list(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
) -> Response {
    match projects_markup(&state, &user).await {
        Ok(region) => list_page(
            "Projects",
            Nav::Projects,
            &Shell::new(&user, &state).await,
            region,
        ),
        Err(response) => *response,
    }
}

async fn project_new(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to("/projects").into_response();
    }
    let credentials = match df_db::catalog::list_credential_refs(&state.pool).await {
        Ok(c) => c,
        Err(e) => return internal_error(&e),
    };
    modal(
        "New project",
        project_form(
            "/projects",
            &new_project_values(),
            &FormErrors::default(),
            &credentials,
            &state,
            FormContext {
                editing: Editing::No,
                project: None,
                builds: &[],
                tab: "",
                skills: None,
                memory_filters: None,
                minion_on: crate::minion_pages::is_on(&state).await,
            },
        ),
    )
}

async fn project_create(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    form: Form<ProjectForm>,
) -> Response {
    save_project(state, user, None, form.0).await
}

async fn project_update(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    Path(key): Path<String>,
    form: Form<ProjectForm>,
) -> Response {
    save_project(state, user, Some(key), form.0).await
}

/// A form without the fields of the Security tab's "Branches" group or the select "Continuation
/// summary" keeps the stored values.
fn keep_stored_branch_settings(form: &mut ProjectForm, stored: &ProjectRecord) {
    if form.branch_rewrite_policy.is_empty() {
        stored
            .branch_rewrite_policy
            .as_str()
            .clone_into(&mut form.branch_rewrite_policy);
    }
    if form.subtask_merge.is_empty() {
        stored
            .subtask_merge
            .as_str()
            .clone_into(&mut form.subtask_merge);
    }
    if form.agent_branch_globs.is_none() {
        form.agent_branch_globs = Some(stored.agent_branch_globs.join("\n"));
    }
    if form.continuation_summary.is_empty() {
        stored
            .continuation_summary
            .as_str()
            .clone_into(&mut form.continuation_summary);
    }
}

/// The skills of the stored project with the boxes as posted; none for a new project.
async fn skill_choice_of(
    state: &WebState,
    existing: Option<&ProjectRecord>,
    form: &ProjectForm,
) -> Result<Option<skill_choice::SkillChoice>, DbError> {
    match existing {
        Some(project) => skill_choice::SkillChoice::of_project(
            &state.pool,
            project.id,
            skill_choice::posted_ids(&form.skills),
        )
        .await
        .map(Some),
        None => Ok(None),
    }
}

/// What a re-rendered form shows of the stored project besides its fields: the skills with the
/// boxes as posted and the image builds, newest first; none for a new project.
async fn stored_choices(
    state: &WebState,
    existing: Option<&ProjectRecord>,
    form: &ProjectForm,
) -> Result<
    (
        Option<skill_choice::SkillChoice>,
        Vec<df_db::image_builds::ImageBuild>,
    ),
    DbError,
> {
    let skills = skill_choice_of(state, existing, form).await?;
    let builds = match existing {
        Some(project) => df_db::image_builds::list_builds(&state.pool, project.id.into()).await?,
        None => Vec::new(),
    };
    Ok((skills, builds))
}

/// Saves the project. A credential of another forge never serves this repository
/// (`credential_fits`); the database checks it under the lock of the credential reference.
async fn store_project(
    state: &WebState,
    user: &CurrentUser,
    id: Option<Uuid>,
    input: &ProjectInput,
    push_policy: Option<&PushPolicy>,
    posted_skills: &std::collections::HashMap<String, String>,
) -> Result<ProjectRecord, DbError> {
    let skills = skill_choice::posted_known(&state.pool, posted_skills).await?;
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    let fits = |kind: &df_core::CredentialKind, url: &str| state.forges.fits(url, kind);
    match id {
        Some(id) => {
            df_db::catalog::update_project_checked(
                &state.pool,
                actor,
                id,
                input,
                push_policy,
                skills.as_deref(),
                &fits,
            )
            .await
        }
        None => df_db::catalog::save_project_checked(&state.pool, actor, id, input, &fits).await,
    }
}

async fn save_project(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    existing_key: Option<String>,
    form: ProjectForm,
) -> Response {
    let credentials = match df_db::catalog::list_credential_refs(&state.pool).await {
        Ok(c) => c,
        Err(e) => return internal_error(&e),
    };
    let existing = match &existing_key {
        Some(key) => match df_db::catalog::get_project_by_key(&state.pool, key).await {
            Ok(Some(project)) => Some(project),
            Ok(None) => return not_found("The project"),
            Err(e) => return internal_error(&e),
        },
        None => None,
    };
    // The key is set at creation and never changes (df-db enforces it as well): an edit that
    // carries another key is refused, next to the other errors, and the form shows the stored key.
    let key_changed = existing.as_ref().is_some_and(|e| form.key.trim() != e.key);
    let mut form = match &existing {
        Some(e) if key_changed => ProjectForm {
            key: e.key.clone(),
            ..form
        },
        _ => form,
    };
    if let Some(e) = &existing {
        keep_stored_branch_settings(&mut form, e);
    }
    let known: Vec<Uuid> = credentials.iter().map(|c| c.id.as_uuid()).collect();
    let mut errors = FormErrors::default();
    let input = validate_project(&form, &known, &state, existing.as_ref().map(|p| &p.image))
        .map_err(|e| errors.extend(e))
        .ok();
    let push_policy = match &existing {
        Some(project) => match push_policy::validate(&form.push) {
            Ok(Some(policy)) => Some(policy),
            // Without the tab's fields the stored policy stays; a re-rendered form shows it.
            Ok(None) => match df_db::push_checks::push_policy(&state.pool, project.id).await {
                Ok(stored) => {
                    form.push = PushPolicyForm::from_policy(&stored);
                    None
                }
                Err(e) => return internal_error(&e),
            },
            Err(e) => {
                errors.extend(e);
                None
            }
        },
        None => None,
    };
    if key_changed {
        errors.add("key", "The key cannot change after creation.");
    }
    if let Some(input) = input.filter(|_| errors.is_empty()) {
        let stored = store_project(
            &state,
            &user,
            existing.as_ref().map(|p| p.id),
            &input,
            push_policy.as_ref(),
            &form.skills,
        )
        .await;
        match stored {
            Ok(record) if existing.is_some() => {
                return project_page::saved(&state, &user, &record, &credentials, &form.tab).await;
            }
            Ok(record) => return htmx_location(&format!("/projects/{}", record.key)),
            Err(DbError::CredentialOnAnotherForge) => errors.add(
                "forge_credential_id",
                "This credential belongs to another forge.",
            ),
            Err(e) => {
                if let Some(response) = conflict(&mut errors, "key", e) {
                    return response;
                }
            }
        }
    }
    let action = existing_key
        .as_ref()
        .map_or_else(|| "/projects".to_string(), |k| format!("/projects/{k}"));
    let (choice, builds) = match stored_choices(&state, existing.as_ref(), &form).await {
        Ok(stored) => stored,
        Err(e) => return internal_error(&e),
    };
    invalid(project_form(
        &action,
        &form,
        &errors,
        &credentials,
        &state,
        FormContext {
            editing: Editing::of(existing.is_some(), &user),
            project: existing.as_ref(),
            builds: &builds,
            tab: &form.tab,
            skills: choice.as_ref(),
            memory_filters: None,
            minion_on: crate::minion_pages::is_on(&state).await,
        },
    ))
}

#[cfg(test)]
mod tests;
