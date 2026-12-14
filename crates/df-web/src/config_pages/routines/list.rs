//! The routines list: a table from 768 px, cards below, the delete confirmations.

use df_db::catalog::ProjectRecord;
use df_db::routines::{Outcome, Routine};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use maud::{Markup, html};

use crate::components::forms::{INPUT_CLASS, SELECT_CLASS, select_chevron};
use crate::components::{
    ButtonKind, Cell, Confirm, DIALOG_TEXT_CLASS, DialogFrame, ICON_BUTTON_CLASS, Icon,
    action_class, actions_cell, chip, confirm_dialog, data_table, empty_panel, entry_button,
    entry_tr, icon, name_cell, td, th,
};
use crate::config_pages::{create_button, edit_button, list_header_with_subtitle};
use crate::htmx::Region;
use crate::layout::{Shell, item_path};

const SWITCH_TRACK: &str = "absolute inset-0 rounded-full bg-border-strong transition-colors peer-checked:bg-accent-strong peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-accent-strong";
const SWITCH_THUMB: &str = "absolute top-0.5 left-0.5 size-4 rounded-full bg-panel transition-transform peer-checked:translate-x-4";

const SUBTITLE: &str = "Routines create a task on a cron schedule. A firing is skipped while the routine's last task is still open.";

/// `base` with the filter as query, which the routine forms carry back; `with_filter("/routines",
/// filter)` is the list page of project `filter` (all when empty).
pub(super) fn with_filter(base: &str, filter: &str) -> String {
    if filter.is_empty() {
        base.to_owned()
    } else {
        format!("{base}?project={filter}")
    }
}

/// A firing time in the timezone of its routine, like "Dec 15, 02:00".
fn firing_time(at: Timestamp, timezone: &str) -> String {
    let tz = TimeZone::get(timezone).unwrap_or(TimeZone::UTC);
    at.to_zoned_datetime(tz)
        .strftime("%b %-d, %H:%M")
        .to_string()
}

pub(super) fn region(
    rows: &[Routine],
    projects: &[ProjectRecord],
    filter: &str,
    shell: &Shell,
) -> Markup {
    let new = with_filter("/routines/new", filter);
    let create = html! { div class="hidden md:block" { (create_button(&new, "New routine")) } };
    html! {
        div id=(Region::ConfigList.id()) {
            (list_header_with_subtitle("Routines", rows.len(), Some(SUBTITLE), create, Some(shell)))
            (filter_form(projects, filter))
            @if rows.is_empty() {
                (empty_panel(
                    "No routines yet",
                    "A routine creates a task in its project on a schedule, for example a nightly dependency check.",
                    create_button(&new, "New routine"),
                ))
            } @else {
                div x-data {
                    div class="hidden min-w-0 md:block" { (table(rows, filter)) }
                    ul class="divide-y divide-border rounded-xl border border-border bg-panel md:hidden" {
                        @for r in rows { (card(r, filter)) }
                    }
                    @for r in rows { (delete_dialog(r, filter)) }
                }
            }
        }
    }
}

/// The project filter: a select that loads the list of the chosen project.
fn filter_form(projects: &[ProjectRecord], filter: &str) -> Markup {
    html! {
        form method="get" action="/routines" class="mb-4" x-data {
            label for="routine-filter" class="sr-only" { "Project" }
            div class="relative w-full max-w-60" {
                select id="routine-filter" name="project" class={(INPUT_CLASS) " " (SELECT_CLASS)}
                    "x-on:change"="$el.form.submit()" {
                    option value="" selected[filter.is_empty()] { "All projects" }
                    @for p in projects {
                        option value=(p.key) selected[p.key == filter] { (p.key) " · " (p.name) }
                    }
                }
                (select_chevron())
            }
        }
    }
}

fn table(rows: &[Routine], filter: &str) -> Markup {
    data_table(
        html! {
            (th(Cell::First, html! { "Routine" }))
            (th(Cell::Text, html! { "Project" }))
            (th(Cell::Text, html! { "Schedule" }))
            (th(Cell::Text, html! { "Enabled" }))
            (th(Cell::NoWrap, html! { "Next firing" }))
            (th(Cell::NoWrap, html! { "Last firing" }))
            (th(Cell::NoWrap, html! { "Last outcome" }))
            th class="py-3 pr-5 pl-3" { span class="sr-only" { "Actions" } }
        },
        html! {
            @for r in rows {
                @let edit = with_filter(&format!("/routines/{}/edit", r.id), filter);
                (entry_tr(html! {
                    (name_cell(
                        entry_button(&edit, &format!("Edit routine {}", r.input.name), &r.input.name),
                        html! { (r.persona_name) },
                    ))
                    (td(Cell::Text, chip(r.project_key.as_str())))
                    (td(Cell::Text, html! {
                        span class="font-mono text-meta" { (r.input.schedule) }
                        div class="text-xs text-faint" { (r.input.timezone) }
                    }))
                    (td(Cell::Text, html! { div class="relative z-10" { (switch(r, filter)) } }))
                    (td(Cell::NoWrap, next_firing(r)))
                    (td(Cell::NoWrap, last_firing(r)))
                    (td(Cell::NoWrap, outcome(r)))
                    (actions_cell(html! {
                        (run_now_button(r, filter))
                        (edit_button(&edit, &format!("Edit routine {}", r.input.name)))
                        (delete_button(r))
                    }))
                }))
            }
        },
    )
}

fn card(r: &Routine, filter: &str) -> Markup {
    let edit = with_filter(&format!("/routines/{}/edit", r.id), filter);
    html! {
        li class="space-y-2 px-4 py-3.5" {
            div class="flex items-center gap-2.5" {
                button type="button" hx-get=(edit) hx-target=(Region::ComposerSlot.selector()) hx-swap="innerHTML"
                    aria-label={"Edit routine " (r.input.name)} class="min-w-0 flex-1 truncate text-left text-base font-medium" { (r.input.name) }
                (switch(r, filter))
            }
            div class="flex items-center gap-2 text-xs text-muted" {
                (chip(r.project_key.as_str()))
                span class="truncate" { (r.persona_name) }
            }
            div class="text-xs" {
                span class="font-mono" { (r.input.schedule) } span class="ml-2 text-faint" { (r.input.timezone) }
            }
            dl class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-xs" {
                dt class="text-faint" { "Next" } dd { (next_firing(r)) }
                dt class="text-faint" { "Last" } dd { (last_firing(r)) " " (outcome(r)) }
            }
            div class="flex items-center justify-between gap-1" {
                (run_now_button(r, filter))
                div class="flex items-center gap-1" {
                    (edit_button(&edit, &format!("Edit routine {}", r.input.name)))
                    (delete_button(r))
                }
            }
        }
    }
}

/// The enabled switch of a row: it saves on change and the list replaces itself.
fn switch(r: &Routine, filter: &str) -> Markup {
    html! {
        label class="inline-flex min-h-11 shrink-0 cursor-pointer items-center lg:min-h-10" {
            span class="relative h-5 w-9" {
                input name="enabled" type="checkbox" role="switch" value="on" checked[r.input.enabled]
                    hx-post={"/routines/" (r.id) "/enabled"} hx-trigger="change"
                    hx-vals=(serde_json::json!({ "filter": filter }).to_string())
                    hx-target=(Region::ConfigList.selector()) hx-swap="outerHTML"
                    aria-label={"Enabled: " (r.input.name)} class="peer sr-only";
                span aria-hidden="true" class=(SWITCH_TRACK) {}
                span aria-hidden="true" class=(SWITCH_THUMB) {}
            }
        }
    }
}

fn next_firing(r: &Routine) -> Markup {
    html! {
        @if let Some(at) = r.next_fire_at.filter(|_| r.input.enabled) {
            (firing_time(at, &r.input.timezone))
        } @else {
            span class="text-faint" { "—" }
        }
    }
}

fn last_firing(r: &Routine) -> Markup {
    html! {
        @if let Some(at) = r.last_fired_at {
            (firing_time(at, &r.input.timezone))
        } @else {
            span class="text-faint" { "Never" }
        }
    }
}

/// "created DF-41" with the key linked, "skipped: DF-37 still open", or a dash.
fn outcome(r: &Routine) -> Markup {
    let key = |key: &df_core::TaskKey| {
        html! { a href=(item_path(&key.to_string())) class="relative z-10 font-medium text-accent-strong hover:underline" { (key) } }
    };
    match (r.last_outcome, &r.last_task_key) {
        (Some(Outcome::Created), Some(task)) => {
            html! { span class="text-muted" { "created " } (key(task)) }
        }
        (Some(Outcome::Created), None) => html! { span class="text-muted" { "created" } },
        (Some(Outcome::Skipped), Some(task)) => html! {
            span class="text-muted" { "skipped: " } (key(task)) span class="text-muted" { " still open" }
        },
        (Some(Outcome::Skipped), None) => html! { span class="text-muted" { "skipped" } },
        (None, _) => html! { span class="text-faint" { "—" } },
    }
}

fn run_now_button(r: &Routine, filter: &str) -> Markup {
    html! {
        button type="button" hx-post={"/routines/" (r.id) "/run"}
            hx-vals=(serde_json::json!({ "filter": filter }).to_string())
            hx-target=(Region::ConfigList.selector()) hx-swap="outerHTML"
            aria-label={"Run " (r.input.name) " now"} class={(action_class(ButtonKind::Secondary)) " mr-1 whitespace-nowrap"} {
            "Run now"
        }
    }
}

fn delete_button(r: &Routine) -> Markup {
    html! {
        button type="button" "x-on:click"={"$refs." (dialog_ref(r)) ".showModal()"}
            aria-label={"Delete routine " (r.input.name)} title={"Delete routine " (r.input.name)} class=(ICON_BUTTON_CLASS) {
            (icon(Icon::Trash))
        }
    }
}

/// The `x-ref` of the delete confirmation of `r`: a JavaScript identifier.
fn dialog_ref(r: &Routine) -> String {
    format!("delete{}", r.id.as_uuid().simple())
}

/// "Delete <name>?": nothing is deleted until "Delete" is confirmed.
fn delete_dialog(r: &Routine, filter: &str) -> Markup {
    let x_ref = dialog_ref(r);
    confirm_dialog(&Confirm {
        frame: DialogFrame {
            x_ref: &x_ref,
            title_id: &format!("{x_ref}-title"),
            title: html! { "Delete " (r.input.name) "?" },
            open_on_load: false,
        },
        body: html! {
            p class=(DIALOG_TEXT_CLASS) {
                "The routine stops firing and is removed. Tasks it already created stay and keep \"Routine · " (r.input.name) "\" as creator."
            }
        },
        keep_label: "Keep routine",
        confirm: html! {
            button type="button" hx-post={"/routines/" (r.id) "/delete"}
                hx-vals=(serde_json::json!({ "filter": filter }).to_string())
                hx-target=(Region::ConfigList.selector()) hx-swap="outerHTML"
                "x-on:click"={"$refs." (x_ref) ".close()"} class=(action_class(ButtonKind::Danger)) { "Delete" }
        },
    })
}
