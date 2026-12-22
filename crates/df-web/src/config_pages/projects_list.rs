//! The projects list, `/projects`: the table with the task counters of every project and the
//! phone cards. The counters link to the task list filtered by project and status.

use axum::Extension;
use axum::extract::State;
use axum::response::Response;
use df_core::StatusSet;
use df_core::routing::ForgeRoutes;
use df_db::catalog::ProjectRecord;
use df_db::task_views::ProjectStatusCount;
use maud::{Markup, html};

use super::{create_button, list_header, list_page};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::{
    Cell, Icon, Tone, data_table, empty_panel, entry_link, entry_tr, forge_icon, icon, name_cell,
    project_forge_kind, status_dot, td, th,
};
use crate::htmx::Region;
use crate::layout::{Nav, Shell};
use crate::responses::internal_error;
use crate::task_pages::StatusFilter;

/// Layout of a task count link in the project list.
const COUNT_CLASS: &str = "inline-flex min-h-11 min-w-7 items-center justify-end gap-1.5 rounded-md px-2 font-mono text-sm tabular-nums lg:min-h-9";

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
pub(super) fn repo_display(url: &str) -> &str {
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

/// `GET /projects`: the list page.
pub(super) async fn list(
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
