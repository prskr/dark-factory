//! Shared page shell: head, navigation rail or bottom bar, and the vendored scripts.

use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use maud::{DOCTYPE, Markup, html};

use crate::WebState;
use crate::assets::{asset_url, get_asset};
use crate::auth::CurrentUser;
use crate::components::shell::is_settings;
use crate::components::{
    CreateAction, Icon, ToastTone, bottom_bar, error_toast, floating_create, icon, rail,
    settings_sidebar, toast,
};
use crate::htmx::Region;
use df_db::board_alerts::CredentialAlert;

/// The scripts in `scripts/` that load on every page before Alpine starts, compiled to
/// `<name>.js`: the Alpine components (`Alpine.data` on `alpine:init`) and the
/// plain scripts (`PLAIN_SCRIPTS` below), which listen on `document` instead.
pub(crate) const COMPONENT_SCRIPTS: [&str; 27] = [
    "archiveModal.js",
    "artifactSplit.js",
    "buildLog.js",
    "chatLayout.js",
    "columnResize.js",
    "composer.js",
    "copy-values.js",
    "deleteDialog.js",
    "editorLoader.js",
    "egress-log.js",
    "egress-rule.js",
    "focusAfterSwap.js",
    "heldCountdown.js",
    "htmxErrors.js",
    "markdown.js",
    "markdownField.js",
    "mcp-sub-fields.js",
    "minionSuggest.js",
    "pageView.js",
    "persona-avatar.js",
    "questionOther.js",
    "requestCards.js",
    "secret-field.js",
    "skillFiles.js",
    "tabs.js",
    "transcriptScroll.js",
    "workspace.js",
];

/// The entries of `COMPONENT_SCRIPTS` that are not Alpine components.
#[cfg(test)]
pub(crate) const PLAIN_SCRIPTS: [&str; 3] =
    ["editorLoader.js", "focusAfterSwap.js", "htmxErrors.js"];

/// The diagram renderer, loaded by the `mermaidDiagram` component when a page has a diagram.
const MERMAID_ASSET: &str = "vendor/mermaid.min.js";

/// The highlighting editor, loaded by the `markdownField` component when a page has a Markdown
/// field; a build without it has no `data-editor-src` and the field stays a text field.
const EDITOR_ASSET: &str = "editor.js";

/// htmx keeps the `open` state of `<details>` (tool calls, the runs list) when it morphs an
/// updated element, and the `aria-expanded` that Alpine sets on the head of a tool call group.
/// No settle step: after a delay it resets each swapped element that has the
/// `id` of an old one to the server's attributes, dropping what Alpine bound in the meantime
/// (`data-tab` of the details after switching tasks).
const HTMX_CONFIG: &str = r#"{"morphIgnore":["data-htmx-powered","open","style","aria-current","aria-expanded"],"defaultSettleDelay":0}"#;

/// The page of a task or chat: `/tasks/<KEY>`, or `/chats/<KEY>` for the key of a chat. The
/// routes below it (messages, stop, artifacts, ...) have the same names under both.
pub(crate) fn item_path(key: &str) -> String {
    if df_core::is_chat_key(key) {
        format!("/chats/{key}")
    } else {
        format!("/tasks/{key}")
    }
}

/// The navigation entry a page belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    /// The chat pages.
    Chats,
    Tasks,
    Projects,
    /// The settings page of one project: a page of the settings area (sidebar marks Projects), and
    /// on phones a full page without the bottom bar and the create button.
    ProjectSettings,
    Personas,
    Credentials,
    ModelProviders,
    /// MCP servers.
    McpServers,
    /// The settings page of one model provider: a page of the settings area (sidebar marks Model
    /// providers) without the phone navigation, like [`Nav::ProjectSettings`].
    ModelProviderSettings,
    /// The settings page of one persona: a page of the settings area (sidebar marks Personas)
    /// without the phone navigation, like [`Nav::ProjectSettings`].
    PersonaSettings,
    /// Skills.
    Skills,
    /// The settings page of one skill: a page of the settings area (sidebar marks Skills) without
    /// the phone navigation, like [`Nav::PersonaSettings`].
    SkillSettings,
    /// Pending questions and approval requests.
    Requests,
    /// Routines: tasks created on a schedule.
    Routines,
    /// Egress rules (desktop only).
    Allowlist,
    /// Network traffic (desktop only).
    EgressLog,
    /// Pages outside the navigation (login errors, 403).
    None,
}

impl Nav {
    /// The entry of the settings sidebar this page belongs to: a project's settings page is part
    /// of Projects, a model provider's of Model providers, every other entry is its own.
    pub(crate) const fn settings_section(self) -> Self {
        match self {
            Self::ProjectSettings => Self::Projects,
            Self::ModelProviderSettings => Self::ModelProviders,
            Self::PersonaSettings => Self::Personas,
            Self::SkillSettings => Self::Skills,
            other => other,
        }
    }
}

/// Which screen of the task workspace a phone shows; larger screens show both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    List,
    Task,
    /// A page of its own that fills the phone screen (an artifact): hides the bottom bar like
    /// `Task` but is not a screen of the workspace, so it keeps the padding and no popstate rule.
    Detail,
}

impl View {
    const fn as_str(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Task | Self::Detail => "task",
        }
    }
}

/// Who is signed in and which version runs: what the profile menu shows. Handlers of pages get it
/// as an extractor.
#[derive(Debug, Clone, Default)]
pub struct Shell {
    pub display_name: String,
    pub version: String,
    /// URL of the code theme stylesheet; none, no link.
    pub code_theme_url: Option<String>,
    /// The open board alerts, shown above the main content of every full page.
    pub alerts: Vec<CredentialAlert>,
    /// A toast the page shows once on load, in the toast region.
    pub toast: Option<String>,
}

impl Shell {
    /// The shell of a full page: loads the open board alerts (one query on the partial index).
    pub async fn new(user: &CurrentUser, state: &WebState) -> Self {
        let alerts = df_db::board_alerts::list(&state.pool)
            .await
            .inspect_err(|error| tracing::warn!(%error, "loading the board alerts failed"))
            .unwrap_or_default();
        Self {
            display_name: user.display_name.clone(),
            version: state.version.clone(),
            code_theme_url: state.code_theme.url().map(str::to_owned),
            alerts,
            toast: None,
        }
    }
}

/// The board alert on a page: one open alert names its credential and links to it, several link
/// to the credentials list. `role="alert"` makes screen readers announce it.
fn board_alert(alerts: &[CredentialAlert], workspace: bool) -> Markup {
    let (message, href, action) = match alerts {
        [] => return html! {},
        [one] => (
            html! { "Credential " span class="font-mono" { (one.name) } " needs authorization." },
            format!("/credentials/{}", one.credential_id),
            if one.client_credentials {
                "Open credential"
            } else {
                "Connect again"
            },
        ),
        several => (
            html! { (several.len()) " credentials need authorization." },
            "/credentials".to_owned(),
            "Review",
        ),
    };
    let margins = if workspace {
        "mx-4 mt-3 md:mx-6"
    } else {
        "mb-4"
    };
    html! {
        div role="alert" class={"flex min-h-11 items-center gap-2.5 rounded-lg bg-danger-soft py-0 pl-3 pr-1 text-sm text-failed md:pl-4 md:pr-2 " (margins)} {
            span aria-hidden="true" class="shrink-0" { (icon(Icon::CircleAlert)) }
            p class="min-w-0 flex-1 py-2" { (message) }
            a href=(href) class="inline-flex min-h-11 shrink-0 items-center px-2 font-semibold underline" { (action) }
        }
    }
}

impl FromRequestParts<WebState> for Shell {
    type Rejection = StatusCode;

    fn from_request_parts(
        parts: &mut Parts,
        state: &WebState,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let user = parts.extensions.get::<CurrentUser>().cloned();
        async move {
            match user {
                Some(user) => Ok(Self::new(&user, state).await),
                None => Err(StatusCode::UNAUTHORIZED),
            }
        }
    }
}

/// Renders a full page of the usual width.
pub fn layout(title: &str, nav: Nav, shell: &Shell, body: Markup) -> Markup {
    document(title, nav, None, "/tasks/compose", shell, body)
}

/// Renders the routines page; `new_href` is what its floating button opens.
pub(crate) fn routines_layout(shell: &Shell, new_href: &str, body: Markup) -> Markup {
    document("Routines", Nav::Routines, None, new_href, shell, body)
}

/// Renders a full-width page of the task workspace. `compose_href` opens the composer with the
/// current project filter as default.
pub(crate) fn workspace_layout(
    title: &str,
    view: View,
    compose_href: &str,
    shell: &Shell,
    body: Markup,
) -> Markup {
    document(title, Nav::Tasks, Some(view), compose_href, shell, body)
}

/// Renders a full-width page of the chat workspace. `compose_href` opens the new chat dialog of
/// the selected project; the rail keeps its new-task action.
pub(crate) fn chat_layout(
    title: &str,
    view: View,
    compose_href: &str,
    shell: &Shell,
    body: Markup,
) -> Markup {
    document(title, Nav::Chats, Some(view), compose_href, shell, body)
}

/// Renders a page of the usual width that fills the phone screen: no bottom bar, no create button.
pub(crate) fn detail_layout(title: &str, nav: Nav, shell: &Shell, body: Markup) -> Markup {
    document(
        title,
        nav,
        Some(View::Detail),
        "/tasks/compose",
        shell,
        body,
    )
}

fn document(
    title: &str,
    nav: Nav,
    view: Option<View>,
    compose_href: &str,
    shell: &Shell,
    body: Markup,
) -> Markup {
    // Only the workspace screens follow history navigation and drop the page padding.
    let workspace = view.filter(|view| *view != View::Detail);
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta name="color-scheme" content="light dark";
                meta name="htmx-config" content=(HTMX_CONFIG);
                // Lets countdowns correct for a browser clock that differs from the server's.
                meta name="server-time" content=(jiff::Timestamp::now().as_millisecond());
                title { (title) " - Dark Factory" }
                link rel="icon" type="image/svg+xml" href=(asset_url("logo.svg"));
                link rel="stylesheet" href=(asset_url("app.css"));
                @if let Some(url) = &shell.code_theme_url {
                    link rel="stylesheet" href=(url);
                }
                link rel="preload" as="font" type="font/woff2" crossorigin
                    href=(asset_url("fonts/inter-latin-wght-normal.woff2"));
                // One script, not three: a `defer` script starts htmx on a timer that can fire
                // while a later script still downloads, and htmx would process the page before
                // `hx-sse` is registered, so its `hx-sse:connect` elements never connect. The
                // bundle joins htmx, `sse-cleanup` and `hx-sse` in that order; the path is
                // `HTMX_BUNDLE` in build_assets.rs (a test below keeps the two in sync).
                script src=(asset_url("vendor/htmx-bundle.js")) defer {}
                // Modules run deferred, in document order with the `defer` scripts, so the
                // components register first; each has its own scope (no clashing top-level names).
                @for script in COMPONENT_SCRIPTS {
                    script type="module" src=(asset_url(script)) {}
                }
                script src=(asset_url("vendor/alpine.min.js")) defer {}
            }
            // On a phone, browser Back must show the screen of the URL again: the row click set
            // `data-view` to `task`, and history navigation does not undo that.
            body class="bg-app font-sans text-text antialiased" data-view=[view.map(View::as_str)]
                // Without the renderer (a `cargo` build without the npm packages) the component
                // leaves each diagram as source and says so.
                data-mermaid-src=[get_asset(MERMAID_ASSET).map(|_| asset_url(MERMAID_ASSET))]
                data-editor-src=[get_asset(EDITOR_ASSET).map(|_| asset_url(EDITOR_ASSET))]
                data-toasts=(Region::Toasts.selector())
                data-network-error=(Region::NetworkErrorToast.selector())
                x-data=[workspace.map(|_| "pageView")]
                "x-on:popstate.window"=[workspace.map(|_| "syncView()")] {
                div class="flex min-h-dvh" {
                    // The rail creates tasks everywhere; the compose link of the chat and routine pages is for the floating button.
                    @if nav != Nav::None { (rail(nav, if matches!(nav, Nav::Chats | Nav::Routines) { "/tasks/compose" } else { compose_href }, shell)) }
                    @if is_settings(nav) { (settings_sidebar(nav)) }
                    main class={"min-w-0 flex-1 " (if workspace.is_some() { "" } else { "w-full px-4 py-4 pb-38 md:px-10 md:py-8 md:pb-8" })} {
                        (board_alert(&shell.alerts, workspace.is_some()))
                        (body)
                    }
                }
                @if nav != Nav::None {
                    @if !matches!(nav, Nav::ProjectSettings | Nav::ModelProviderSettings | Nav::PersonaSettings | Nav::SkillSettings) {
                        (bottom_bar(nav))
                        (floating_create(&create_action(nav, compose_href)))
                    }
                    // Live pending count of the navigation (and the inbox list on its page).
                    div hx-sse:connect=(if nav == Nav::Requests { "/requests/events?list=1" } else { "/requests/events" }) hx-swap="none" {}
                }
                div id=(Region::ComposerSlot.id()) {}
                // The toast region is the live region: it announces what a toast puts in. On a
                // phone it sits above the floating create button (80 px offset, 56 px button, 16 px gap).
                div id=(Region::Toasts.id()) role="status" aria-live="polite"
                    class="fixed inset-x-4 bottom-38 z-40 md:inset-x-auto md:right-6 md:bottom-6" {
                    @if let Some(text) = &shell.toast { (toast(ToastTone::Success, html! { (text) })) }
                }
                // What `htmxErrors.ts` shows when a request got no answer.
                template id=(Region::NetworkErrorToast.id()) {
                    (error_toast("Could not reach the server", "Check your connection and try again."))
                }
            }
        }
    }
}

/// What the floating create action does on this screen: a project on Projects, a chat on Chats, a
/// routine on Routines, a task everywhere else.
fn create_action(nav: Nav, compose_href: &str) -> CreateAction<'_> {
    match nav {
        Nav::Projects => CreateAction {
            label: "New project",
            href: "/projects/new",
        },
        Nav::Chats => CreateAction {
            label: "New chat",
            href: compose_href,
        },
        Nav::Routines => CreateAction {
            label: "New routine",
            href: compose_href,
        },
        _ => CreateAction {
            label: "New task",
            href: compose_href,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::tag_around;

    fn nav_html(page: &str, id: &str) -> String {
        let start = page.find(&format!("id=\"{id}\"")).expect(id);
        let end = page[start..].find("</nav>").expect("nav end");
        page[start..start + end].to_string()
    }

    #[test]
    fn morph_keeps_the_open_state_of_details() {
        // The runs `<details>` (`runs_region`) stays open or closed across live updates only
        // because `open` is ignored when morphing.
        let config: serde_json::Value = serde_json::from_str(HTMX_CONFIG).unwrap();
        assert!(
            config["morphIgnore"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a == "open")
        );
    }

    #[test]
    fn morph_keeps_the_expanded_state_alpine_sets_on_a_tool_call_group_head() {
        let config: serde_json::Value = serde_json::from_str(HTMX_CONFIG).unwrap();
        assert!(
            config["morphIgnore"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a == "aria-expanded")
        );
    }

    #[test]
    fn swaps_keep_the_attributes_alpine_binds() {
        // With a settle delay, htmx resets every swapped element that has the `id` of an old one
        // to the server's attributes after Alpine bound its own, e.g. `data-tab` of the details.
        let config: serde_json::Value = serde_json::from_str(HTMX_CONFIG).unwrap();
        assert_eq!(config["defaultSettleDelay"], 0);
    }

    #[test]
    fn mobile_menu_lists_tasks_and_projects_but_no_other_configuration_pages() {
        let page =
            layout("Tasks", Nav::Tasks, &Shell::default(), html! { p { "x" } }).into_string();
        let mobile = nav_html(&page, "mobile-menu");
        assert!(mobile.contains("href=\"/tasks\"") && mobile.contains("href=\"/projects\""));
        assert!(mobile.contains("min-h-11"), "{mobile}");
        for hidden in ["/personas", "/credentials", "/egress", "logout"] {
            assert!(!mobile.contains(hidden), "{hidden} in mobile menu");
        }
        let desktop = nav_html(&page, "desktop-menu");
        for shown in ["/tasks", "/requests", "/egress/log"] {
            assert!(desktop.contains(shown), "{shown} missing on desktop");
        }
        for moved in [
            "/projects",
            "/credentials",
            "/model-providers",
            "/egress/allowlist",
        ] {
            assert!(!desktop.contains(moved), "{moved} left in the rail");
        }
        assert!(page.contains("aria-label=\"Settings\""), "{page}");
    }

    fn sidebar_html(nav: Nav) -> Option<String> {
        let page = layout("T", nav, &Shell::default(), html! {}).into_string();
        let start = page.find("id=\"settings-menu\"")?;
        let end = page[start..].find("</nav>").expect("sidebar end");
        Some(page[start..start + end].to_string())
    }

    #[test]
    fn settings_pages_show_the_sidebar_with_the_open_section_marked() {
        let cases = [
            (Nav::Projects, "/projects"),
            (Nav::Personas, "/personas"),
            (Nav::Skills, "/skills"),
            (Nav::Credentials, "/credentials"),
            (Nav::ModelProviders, "/model-providers"),
            (Nav::McpServers, "/mcp-servers"),
            (Nav::Allowlist, "/egress/allowlist"),
        ];
        for (nav, current) in cases {
            let sidebar = sidebar_html(nav).expect("sidebar");
            assert!(sidebar.contains("Settings"), "{sidebar}");
            for (_, href) in cases {
                assert!(sidebar.contains(&format!("href=\"{href}\"")), "{href}");
            }
            for label in [
                "Projects",
                "Personas",
                "Skills",
                "Credentials",
                "Model providers",
                "MCP servers",
                "Egress rules",
            ] {
                assert!(
                    sidebar.contains(&format!(">{label}</a>"))
                        || sidebar.contains(&format!("</svg>{label}")),
                    "{label}"
                );
            }
            assert_eq!(sidebar.matches("<svg").count(), 7, "an icon per entry");
            assert_eq!(sidebar.matches("aria-current=\"page\"").count(), 1);
            let marked = &sidebar[sidebar.find("aria-current").unwrap()..];
            assert!(marked.contains("before:bg-accent"), "{sidebar}");
            let link = &sidebar[..sidebar.find("aria-current").unwrap()];
            assert!(
                link.ends_with(&format!("<a href=\"{current}\" ")),
                "{current}: {sidebar}"
            );
        }
    }

    #[test]
    fn projects_page_has_the_settings_sidebar_and_marks_settings_in_the_rail() {
        let page = layout("P", Nav::Projects, &Shell::default(), html! {}).into_string();
        let sidebar = sidebar_html(Nav::Projects).expect("sidebar");
        let first = &sidebar[sidebar.find("<a ").unwrap()..];
        assert!(
            first.starts_with("<a href=\"/projects\" aria-current=\"page\""),
            "{sidebar}"
        );
        assert!(
            page.contains("href=\"/projects\" aria-label=\"Settings\" title=\"Settings\" aria-current=\"page\""),
            "{page}"
        );
        let bar = nav_html(&page, "mobile-menu");
        for label in ["Tasks", "Requests", "Projects"] {
            assert!(bar.contains(label), "{label}");
        }
    }

    #[test]
    fn a_project_settings_page_has_the_sidebar_but_no_bottom_bar_and_no_create_button() {
        let page = layout("DF", Nav::ProjectSettings, &Shell::default(), html! {}).into_string();
        let sidebar = sidebar_html(Nav::ProjectSettings).expect("sidebar");
        let marked = &sidebar[..sidebar.find("aria-current").unwrap()];
        assert!(marked.ends_with("<a href=\"/projects\" "), "{sidebar}");
        assert!(
            page.contains("href=\"/projects\" aria-label=\"Settings\" title=\"Settings\" aria-current=\"page\""),
            "{page}"
        );
        assert!(!page.contains("id=\"mobile-menu\""), "{page}");
        assert!(!page.contains("fixed bottom-20"), "{page}");
        assert!(!page.contains("aria-label=\"New project\""), "{page}");
    }

    #[test]
    fn a_model_provider_settings_page_marks_model_providers_and_has_no_bottom_bar() {
        let page =
            layout("P", Nav::ModelProviderSettings, &Shell::default(), html! {}).into_string();
        let sidebar = sidebar_html(Nav::ModelProviderSettings).expect("sidebar");
        let marked = &sidebar[..sidebar.find("aria-current").unwrap()];
        assert!(
            marked.ends_with("<a href=\"/model-providers\" "),
            "{sidebar}"
        );
        assert!(!page.contains("id=\"mobile-menu\""), "{page}");
        assert!(!page.contains("fixed bottom-20"), "{page}");
    }

    #[test]
    fn a_persona_settings_page_marks_personas_and_has_no_bottom_bar() {
        let page = layout("P", Nav::PersonaSettings, &Shell::default(), html! {}).into_string();
        let sidebar = sidebar_html(Nav::PersonaSettings).expect("sidebar");
        let marked = &sidebar[..sidebar.find("aria-current").unwrap()];
        assert!(marked.ends_with("<a href=\"/personas\" "), "{sidebar}");
        assert!(!page.contains("id=\"mobile-menu\""), "{page}");
        assert!(!page.contains("fixed bottom-20"), "{page}");
    }

    #[test]
    fn the_sidebar_is_desktop_only_and_other_pages_have_none() {
        let page = layout("T", Nav::Personas, &Shell::default(), html! {}).into_string();
        let aside = &page[..page.find("id=\"settings-menu\"").unwrap()];
        let aside = &aside[aside.rfind("<aside").unwrap()..];
        assert!(
            aside.contains("hidden") && aside.contains("md:flex"),
            "{aside}"
        );
        for nav in [Nav::Tasks, Nav::Requests, Nav::EgressLog, Nav::None] {
            assert!(sidebar_html(nav).is_none(), "{nav:?}");
        }
    }

    #[test]
    fn every_page_carries_the_server_time_in_milliseconds() {
        let before = jiff::Timestamp::now().as_millisecond();
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        let start = page
            .find("name=\"server-time\" content=\"")
            .expect("server-time meta")
            + "name=\"server-time\" content=\"".len();
        let millis: i64 = page[start..].split('"').next().unwrap().parse().unwrap();
        assert!(millis >= before && millis <= jiff::Timestamp::now().as_millisecond());
    }

    #[test]
    fn phone_navigation_has_the_inbox_with_its_count_and_every_page_streams_it() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        let bar = nav_html(&page, "mobile-menu");
        assert!(
            bar.contains("href=\"/requests\"") && bar.contains("id=\"request-count-bar\""),
            "{bar}"
        );
        let rail = nav_html(&page, "desktop-menu");
        assert!(
            rail.contains("href=\"/requests\"") && rail.contains("id=\"request-count-rail\""),
            "{rail}"
        );
        assert!(page.contains("hx-sse:connect=\"/requests/events\""));
        // The inbox page also streams its list.
        let inbox = layout("Requests", Nav::Requests, &Shell::default(), html! {}).into_string();
        assert!(inbox.contains("hx-sse:connect=\"/requests/events?list=1\""));
    }

    #[test]
    fn egress_entries_are_named_after_what_they_show() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        let desktop = nav_html(&page, "desktop-menu");
        let link =
            "<a href=\"/egress/log\" aria-label=\"Network traffic\" title=\"Network traffic\"";
        assert!(desktop.contains(link), "{link} in {desktop}");
        let sidebar = sidebar_html(Nav::Allowlist).expect("sidebar");
        assert!(sidebar.contains("Egress rules"), "{sidebar}");
        assert!(!page.contains("Egress allowlist") && !page.contains("Egress log"));
    }

    #[test]
    fn rail_on_the_task_page_marks_tasks_current() {
        let page = layout("Tasks", Nav::Tasks, &Shell::default(), html! {}).into_string();
        let desktop = nav_html(&page, "desktop-menu");
        assert_eq!(
            desktop.matches("aria-current=\"page\"").count(),
            1,
            "{desktop}"
        );
        assert!(page.contains("aria-label=\"New task\"") && page.contains("hx-post=\"/logout\""));
    }

    #[test]
    fn the_page_declares_the_svg_favicon_and_the_rail_starts_with_the_logo() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        assert!(
            page.contains("<link rel=\"icon\" type=\"image/svg+xml\" href=\"/assets/logo.svg?v="),
            "{page}"
        );
        let rail_at = page.find("<aside").unwrap();
        let first_link = &page[rail_at..];
        let first_link = &first_link[first_link.find("<a ").unwrap()..];
        assert!(
            first_link.starts_with("<a href=\"/tasks\" aria-label=\"Dark Factory\""),
            "{first_link}"
        );
    }

    #[test]
    fn create_action_follows_the_screen() {
        let projects = layout("P", Nav::Projects, &Shell::default(), html! {}).into_string();
        assert!(!nav_html(&projects, "mobile-menu").contains("hx-get"));
        let button = floating_button(&projects);
        assert!(
            button.contains("aria-label=\"New project\"")
                && button.contains("hx-get=\"/projects/new\"")
        );
        // The rail keeps the new-task action on every page.
        assert!(projects.contains("aria-label=\"New task\""));
        let tasks = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        assert!(floating_button(&tasks).contains("aria-label=\"New task\""));
    }

    /// The floating create button: the `fixed` button after the bottom bar.
    fn floating_button(page: &str) -> &str {
        let bar = page.find("id=\"mobile-menu\"").unwrap();
        let rest = &page[bar + page[bar..].find("</nav>").unwrap()..];
        &rest[..rest.find("</button>").unwrap()]
    }

    #[test]
    fn main_pads_the_bottom_for_the_bar_and_the_floating_button_on_phones() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        assert!(page.contains("pb-38 md:px-10 md:py-8 md:pb-8"), "{page}");
    }

    #[test]
    fn pages_outside_the_navigation_have_no_menu() {
        let page = layout("Forbidden", Nav::None, &Shell::default(), html! {}).into_string();
        assert!(!page.contains("mobile-menu") && !page.contains("desktop-menu"));
        assert!(page.contains("<title>Forbidden - Dark Factory</title>"));
    }

    #[test]
    #[cfg_attr(
        not(all(df_web_styles, df_web_scripts, df_web_vendor)),
        ignore = "needs compiled app.css, compiled scripts and the third-party scripts: tailwindcss and swc on PATH, pnpm install --frozen-lockfile in crates/df-web"
    )]
    fn page_loads_the_scripts_stylesheet_and_fonts_with_hashes() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        for asset in [
            "app.css",
            crate::build_assets::HTMX_BUNDLE,
            "vendor/alpine.min.js",
            "fonts/inter-latin-wght-normal.woff2",
        ] {
            assert!(page.contains(&format!("/assets/{asset}?v=")), "{asset}");
        }
    }

    #[test]
    #[cfg(df_web_vendor)]
    fn body_names_the_diagram_renderer_for_the_mermaid_component() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        assert!(
            page.contains("data-mermaid-src=\"/assets/vendor/mermaid.min.js?v="),
            "{page}"
        );
        // The renderer itself is loaded by the component, not by every page.
        assert!(
            !page.contains("<script src=\"/assets/vendor/mermaid"),
            "{page}"
        );
    }

    #[test]
    #[cfg(df_web_editor)]
    fn body_names_the_editor_bundle_for_the_markdown_field() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        assert!(
            page.contains("data-editor-src=\"/assets/editor.js?v="),
            "{page}"
        );
        // The bundle is loaded by the field, not by every page.
        assert!(!page.contains("<script src=\"/assets/editor.js"), "{page}");
    }

    #[test]
    #[cfg(not(df_web_editor))]
    fn body_has_no_editor_source_without_the_editor_bundle() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        assert!(!page.contains("data-editor-src"), "{page}");
        assert!(!page.contains("editor.js"), "{page}");
    }

    #[test]
    #[cfg(not(df_web_vendor))]
    fn body_has_no_renderer_source_without_the_mermaid_asset() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        assert!(!page.contains("data-mermaid-src"), "{page}");
        assert!(!page.contains("vendor/mermaid"), "{page}");
    }

    #[test]
    #[cfg_attr(
        not(all(df_web_scripts, df_web_vendor)),
        ignore = "needs compiled scripts and the third-party scripts: swc on PATH, pnpm install --frozen-lockfile in crates/df-web"
    )]
    fn htmx_and_its_sse_extensions_load_as_one_script_before_the_components() {
        // The literal in the template above stays the served path of `HTMX_BUNDLE`.
        assert_eq!("vendor/htmx-bundle.js", crate::build_assets::HTMX_BUNDLE);
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        let bundle = page
            .find(&format!("/assets/{}?v=", crate::build_assets::HTMX_BUNDLE))
            .expect("the page loads the htmx bundle");
        // The parts are still served, but the page loads only the bundle: a defer script
        // starts htmx on a timer that can fire while a later script still downloads, and
        // htmx would process the page before `hx-sse` is registered.
        for part in [
            "vendor/htmx.min.js",
            "sse-cleanup.js",
            "vendor/hx-sse.min.js",
        ] {
            assert!(
                !page.contains(&format!("src=\"/assets/{part}?v=")),
                "{part} is loaded separately: {page}"
            );
        }
        for script in COMPONENT_SCRIPTS {
            let component = page.find(&format!("/assets/{script}?v=")).expect(script);
            assert!(bundle < component, "{script}");
        }
        let alpine = page.find("/assets/vendor/alpine.min.js?v=").unwrap();
        assert!(bundle < alpine, "{page}");
    }

    #[test]
    #[expect(
        deprecated,
        reason = "legacy: compares script text, to be replaced by a browser test"
    )]
    fn sse_cleanup_extension_cancels_the_reader_before_hx_sse_aborts() {
        let js = crate::assets::script_source("sse-cleanup.ts");
        assert!(js.contains("htmx.registerExtension("), "{js}");
        assert!(js.contains("htmx_before_cleanup"), "{js}");
        // The rejection is handled and `hx-sse` finds no reader to cancel again.
        assert!(js.contains("reader.cancel().catch("), "{js}");
        assert!(js.contains("sse.reader = null"), "{js}");
    }

    #[test]
    #[cfg_attr(
        not(all(df_web_scripts, df_web_vendor)),
        ignore = "needs compiled scripts and the third-party scripts: swc on PATH, pnpm install --frozen-lockfile in crates/df-web"
    )]
    fn component_scripts_load_as_modules_before_alpine_starts() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        let alpine = page.find("/assets/vendor/alpine.min.js?v=").unwrap();
        for script in COMPONENT_SCRIPTS {
            let component = page.find(&format!("/assets/{script}?v=")).expect(script);
            assert!(component < alpine, "{script}");
            // A module has its own scope: top-level names of two scripts cannot collide.
            let tag_start = page[..component].rfind("<script").unwrap();
            let tag = &page[tag_start..component + page[component..].find('>').unwrap()];
            assert!(tag.contains("type=\"module\""), "{tag}");
        }
    }

    #[test]
    #[cfg_attr(
        not(df_web_styles),
        ignore = "needs compiled app.css: tailwindcss on PATH (bazel run //:bazel_env)"
    )]
    fn code_theme_stylesheet_is_linked_after_app_css_with_its_hash() {
        let shell = Shell {
            code_theme_url: Some(
                crate::markdown::CodeTheme::new("GitHub Light", "GitHub Dark")
                    .expect("bundled themes")
                    .url()
                    .expect("a configured theme has a stylesheet")
                    .to_owned(),
            ),
            ..Shell::default()
        };
        let page = layout("T", Nav::Tasks, &shell, html! {}).into_string();
        let app = page.find("/assets/app.css?v=").expect("app.css");
        let theme = page.find("/assets/code-theme.css?v=").expect("code theme");
        assert!(app < theme, "{page}");
    }

    #[test]
    fn no_code_theme_link_with_the_default_themes() {
        // "no stylesheet and no link with the defaults" (D7): both defaults are `Dark Factory`.
        assert!(crate::markdown::CodeTheme::default().url().is_none());
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        assert!(!page.contains("code-theme.css"), "{page}");
    }

    #[test]
    fn theme_comes_from_css_only() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        assert!(page.contains("name=\"color-scheme\" content=\"light dark\""));
        // The only inline attributes are Alpine/htmx ones; no script chooses a theme.
        assert!(!page.contains("<script>") && !page.contains("matchMedia"));
    }

    #[test]
    fn workspace_marks_the_view_for_phones() {
        let page = workspace_layout(
            "T",
            View::Task,
            "/tasks/compose",
            &Shell::default(),
            html! {},
        )
        .into_string();
        assert!(page.contains("data-view=\"task\""));
        assert!(
            page.contains("x-data=\"pageView\"")
                && page.contains("x-on:popstate.window=\"syncView()\""),
            "{page}"
        );
        assert!(!page.contains("document.body.dataset"), "{page}");
        // Other pages carry no view: the body has only its classes (and the renderer URL).
        let plain = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        assert!(
            plain.contains("<body class=\"bg-app font-sans text-text antialiased\""),
            "{plain}"
        );
        assert!(!plain.contains("data-view=\"") && !plain.contains("x-on:popstate"));
    }

    #[test]
    fn the_chat_page_marks_chats_in_rail_and_bar_and_floats_new_chat() {
        let page = chat_layout(
            "Chats",
            View::List,
            "/chats/compose?project=DF",
            &Shell::default(),
            html! {},
        )
        .into_string();
        let rail = nav_html(&page, "desktop-menu");
        assert_eq!(rail.matches("aria-current=\"page\"").count(), 1, "{rail}");
        assert!(
            rail.contains(
                "href=\"/chats\" aria-label=\"Chats\" title=\"Chats\" aria-current=\"page\""
            ),
            "{rail}"
        );
        let bar = nav_html(&page, "mobile-menu");
        let current = &bar[bar.find("aria-current").unwrap()..];
        assert!(current.contains("Chats"), "{bar}");
        let button = floating_button(&page);
        assert!(
            button.contains("aria-label=\"New chat\"")
                && button.contains("hx-get=\"/chats/compose?project=DF\""),
            "{button}"
        );
        // The rail creates tasks on every page.
        assert!(
            page.contains("aria-label=\"New task\"") && page.contains("hx-get=\"/tasks/compose\"")
        );
        assert!(page.contains("data-view=\"list\""));
        assert!(
            page.contains("x-data=\"pageView\"")
                && page.contains("x-on:popstate.window=\"syncView()\""),
            "back on a phone follows the history (`pageView.ts` handles both sections)"
        );
    }

    /// The hrefs of the links of a nav element, in order.
    fn hrefs(nav: &str) -> Vec<&str> {
        nav.split("<a href=\"")
            .skip(1)
            .map(|a| &a[..a.find('"').unwrap()])
            .collect()
    }

    #[test]
    fn the_rail_has_routines_below_requests_and_above_network_traffic() {
        let page = layout("R", Nav::Routines, &Shell::default(), html! {}).into_string();
        let rail = nav_html(&page, "desktop-menu");

        assert_eq!(
            hrefs(&rail),
            ["/chats", "/tasks", "/requests", "/routines", "/egress/log"]
        );
        assert!(
            rail.contains(
                "href=\"/routines\" aria-label=\"Routines\" title=\"Routines\" aria-current=\"page\""
            ),
            "{rail}"
        );
        assert_eq!(rail.matches("aria-current=\"page\"").count(), 1, "{rail}");
    }

    #[test]
    fn the_phone_bottom_bar_orders_requests_tasks_chats_routines_projects_with_a_larger_chats() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        let bar = nav_html(&page, "mobile-menu");

        assert_eq!(
            hrefs(&bar),
            ["/requests", "/tasks", "/chats", "/routines", "/projects"]
        );
        let chats = tag_around(&bar, "href=\"/chats\"");
        assert!(
            chats.contains("flex-[86]") && !chats.contains("flex-[72]"),
            "{chats}"
        );
        for href in ["/requests", "/tasks", "/routines", "/projects"] {
            let link = tag_around(&bar, &format!("href=\"{href}\""));
            assert!(
                link.contains("flex-[72]") && !link.contains("flex-[86]"),
                "{href}: {link}"
            );
        }
        // Every icon sits in a 24 px box, so the labels share one baseline.
        assert_eq!(bar.matches("size-6").count(), 5, "{bar}");
        assert!(!bar.contains("hx-get"), "the bar holds no create action");
    }

    #[test]
    fn the_phone_bottom_bar_marks_routines_current_on_the_routines_page() {
        let page = layout("R", Nav::Routines, &Shell::default(), html! {}).into_string();
        let bar = nav_html(&page, "mobile-menu");

        let current = &bar[bar.find("aria-current").unwrap()..];
        assert!(current.contains("Routines"), "{bar}");
        assert_eq!(bar.matches("aria-current=\"page\"").count(), 1, "{bar}");
    }

    #[test]
    fn the_floating_create_button_on_the_routines_page_is_new_routine() {
        let page = routines_layout(&Shell::default(), "/routines/new", html! {}).into_string();

        let button = floating_button(&page);
        assert!(
            button.contains("aria-label=\"New routine\"")
                && button.contains("hx-get=\"/routines/new\""),
            "{button}"
        );
        // The rail keeps the new-task action.
        assert!(page.contains("aria-label=\"New task\""));
    }

    #[test]
    fn task_list_on_a_phone_has_the_bottom_bar_and_no_rail_in_view() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        let bar = nav_html(&page, "mobile-menu");
        assert!(bar.contains("md:hidden"), "bottom bar only below 768 px");
        for label in ["Chats", "Tasks", "Requests", "Projects"] {
            assert!(bar.contains(label), "{label}");
        }
        assert!(!bar.contains("aria-label=\"New task\""));
        // The rail is hidden below 768 px.
        assert!(
            page.contains("class=\"sticky top-0 z-30 hidden h-dvh"),
            "{page}"
        );
    }

    #[test]
    #[cfg_attr(
        not(df_web_styles),
        ignore = "needs compiled app.css: tailwindcss on PATH (bazel run //:bazel_env)"
    )]
    fn the_bottom_bar_hides_on_the_transcript_screen_with_a_rule_that_beats_its_flex_utility() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        let bar = nav_html(&page, "mobile-menu");
        // Same layer as `flex`, later in the sheet because it is a variant: it wins.
        assert!(
            bar.contains("flex") && bar.contains("[body[data-view=task]_&amp;]:hidden"),
            "{bar}"
        );
        let css = crate::app_css().unwrap();
        let rule = css.find("body[data-view=task]").map(|at| &css[at..]);
        let utility = r"\[body\[data-view\=task\]_\&\]\:hidden";
        let rule_at = css.find(utility).expect("variant rule in app.css");
        assert!(css[rule_at..].starts_with(utility), "{rule:?}");
        assert!(
            css[rule_at..][..200].contains("display:none"),
            "hidden by the rule"
        );
        // After the plain `.flex` utility in the stylesheet, so it overrides it.
        assert!(css.find(".flex{").unwrap() < rule_at);
    }

    #[test]
    fn pages_show_the_signed_in_user_and_the_version_in_the_profile_menu() {
        let shell = Shell {
            display_name: "Ada Byron".into(),
            version: "2026.11.0".into(),
            ..Shell::default()
        };
        let page = layout("Tasks", Nav::Tasks, &shell, html! {}).into_string();
        assert!(page.contains("Account menu of Ada Byron"), "{page}");
        assert!(page.contains("Dark Factory 2026.11.0"), "{page}");
    }

    #[test]
    fn every_page_has_one_live_toast_region_and_the_network_error_template() {
        for nav in [Nav::Tasks, Nav::None] {
            let page = layout("T", nav, &Shell::default(), html! {}).into_string();

            assert_eq!(page.matches("id=\"toasts\"").count(), 1, "{page}");
            let region = &page[page.find("id=\"toasts\"").unwrap()..];
            let tag = &region[..region.find('>').unwrap()];
            assert!(
                tag.contains("role=\"status\"") && tag.contains("aria-live=\"polite\""),
                "{tag}"
            );
            assert!(
                page.contains("<template id=\"network-error-toast\">")
                    && page.contains("Could not reach the server"),
                "{page}"
            );
            assert!(
                page.contains("data-toasts=\"#toasts\"")
                    && page.contains("data-network-error=\"#network-error-toast\""),
                "{page}"
            );
        }
    }

    #[test]
    fn composer_slot_exists_for_the_new_task_action() {
        let page = layout("T", Nav::Tasks, &Shell::default(), html! {}).into_string();
        assert!(page.contains("id=\"composer-slot\""));
    }
}
