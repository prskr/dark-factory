//! The list of the Sidecars tab: a table from `md`, stacked rows on a phone, the totals of the
//! effective resources and the delete confirmations.

use df_core::config::{SandboxResources, quantity_nanos};
use df_core::sidecar::{SidecarSpec, effective_resources};
use maud::{Markup, html};

use super::{list_path, page_path};
use crate::components::dialog::{Confirm, DIALOG_TEXT_CLASS, DialogFrame, confirm_dialog};
use crate::components::forms::form_group;
use crate::components::lists::SMALL_HEADING_CLASS;
use crate::components::{
    ButtonKind, ICON_BUTTON_CLASS, Icon, Tone, action_class, empty_panel, icon, tone_badge,
};
use crate::htmx::Region;

const INTRO: &str = "Containers that start in every task run's pod before the agent, in this order, reachable at localhost. Chats start without them. Changes apply to the next run.";
const EMPTY_TEXT: &str = "Sidecars are containers next to the agent: a headless browser with an MCP server, a database to test against. Each starts before the agent in every task run's pod and is reachable at localhost.";

/// One sidecar with what the list shows of it.
struct Row<'a> {
    spec: &'a SidecarSpec,
    index: usize,
    last: bool,
    /// The values its container gets.
    resources: SandboxResources,
}

impl Row<'_> {
    fn ports(&self) -> String {
        let ports: Vec<_> = self.spec.ports.iter().map(ToString::to_string).collect();
        ports.join(", ")
    }

    /// Whether every value is the instance default.
    fn all_defaults(&self) -> bool {
        self.spec.resources.requests.is_empty() && self.spec.resources.limits.is_empty()
    }
}

fn add_link(key: &str, kind: ButtonKind) -> Markup {
    html! {
        a href={(list_path(key)) "/new"} class={(action_class(kind)) " inline-flex items-center gap-1.5"} {
            (icon(Icon::Plus)) "Add sidecar"
        }
    }
}

pub(super) fn content(key: &str, sidecars: &[SidecarSpec], defaults: &SandboxResources) -> Markup {
    let rows: Vec<Row<'_>> = sidecars
        .iter()
        .enumerate()
        .map(|(index, spec)| Row {
            spec,
            index,
            last: index + 1 == sidecars.len(),
            resources: effective_resources(&spec.resources, Some(defaults)),
        })
        .collect();
    html! {
        div id=(Region::SidecarsList.id()) class="space-y-4 text-text" x-data {
            (form_group("Sidecars", html! {
                p class="text-sm text-muted" { (INTRO) }
                @if rows.is_empty() {
                    (empty_panel("No sidecars yet", EMPTY_TEXT, add_link(key, ButtonKind::Primary)))
                } @else {
                    div class="flex items-center justify-between gap-3" {
                        p class="text-meta font-medium" { "Sidecars " span class="text-faint" { (rows.len()) } }
                        (add_link(key, ButtonKind::Secondary))
                    }
                    (table(key, &rows))
                    (stacked(key, &rows))
                    (totals(&rows))
                }
            }))
            @for row in &rows { (delete_dialog(key, row)) }
        }
    }
}

fn table(key: &str, rows: &[Row<'_>]) -> Markup {
    let head = |width: &str, label: &str| {
        html! { th scope="col" class={"px-3 py-3 font-medium " (width)} { (label) } }
    };
    html! {
        div class="relative hidden min-w-0 overflow-x-auto rounded-xl border border-border bg-panel md:block" {
            table class="w-full border-collapse text-left text-sm" {
                thead {
                    tr class=(SMALL_HEADING_CLASS) {
                        (head("w-60", "Sidecar"))
                        (head("w-full", "Image"))
                        (head("w-25", "Ports"))
                        (head("w-45", "Requests / limits"))
                        th scope="col" class="w-40 px-3 py-3" { span class="sr-only" { "Actions" } }
                    }
                }
                tbody {
                    @for row in rows {
                        tr class="border-t border-border" {
                            td class="px-3 py-3" { (name(key, row)) }
                            td class="max-w-0 truncate px-3 py-3 font-mono text-xs text-muted" title=(row.spec.image) { (row.spec.image) }
                            td class="px-3 py-3 font-mono text-xs" { (row.ports()) }
                            td class="whitespace-nowrap px-3 py-3 font-mono text-xs" {
                                div { (amounts(&row.resources.requests)) }
                                div { (amounts(&row.resources.limits)) }
                                @if row.all_defaults() { div class="font-sans text-faint" { "instance defaults" } }
                            }
                            td class="px-3 py-2" { (actions(key, row)) }
                        }
                    }
                }
            }
        }
    }
}

fn stacked(key: &str, rows: &[Row<'_>]) -> Markup {
    html! {
        ul class="divide-y divide-border rounded-xl border border-border bg-panel md:hidden" {
            @for row in rows {
                li class="space-y-1 px-4 py-3" {
                    (name(key, row))
                    div class="truncate font-mono text-xs text-muted" { (row.spec.image) }
                    div class="text-xs" {
                        (row.ports()) " · "
                        @if row.all_defaults() {
                            "instance defaults"
                        } @else {
                            (amounts(&row.resources.requests)) " / " (amounts(&row.resources.limits))
                        }
                    }
                    (actions(key, row))
                }
            }
        }
    }
}

fn name(key: &str, row: &Row<'_>) -> Markup {
    html! {
        div class="flex items-center gap-2" {
            a href=(page_path(key, &row.spec.name)) class="truncate text-meta font-medium hover:underline" { (row.spec.name) }
            @if row.spec.mcp.is_some() { (tone_badge(Tone::Running, "MCP")) }
        }
    }
}

fn actions(key: &str, row: &Row<'_>) -> Markup {
    let name = &row.spec.name;
    let class = format!("{ICON_BUTTON_CLASS} disabled:opacity-40");
    let step = |label: &str, dir: &str, disabled: bool, glyph: Markup| {
        html! {
            button type="button" class=(class) aria-label={(label) " " (name)} title=(label) disabled[disabled]
                hx-post={(page_path(key, name)) "/move?dir=" (dir)} hx-target=(Region::SidecarsList.selector()) hx-swap="outerHTML" { (glyph) }
        }
    };
    html! {
        div class="flex items-center justify-end gap-1" {
            (step("Move up", "up", row.index == 0, icon(Icon::ArrowUp)))
            (step("Move down", "down", row.last, html! { span class="rotate-180" { (icon(Icon::ArrowUp)) } }))
            a href=(page_path(key, name)) class=(class) aria-label={"Edit " (name)} title="Edit" { (icon(Icon::Pencil)) }
            button type="button" class=(class) aria-label={"Delete " (name)} title="Delete"
                "x-on:click"={"$refs.delete" (row.index) ".showModal()"} { (icon(Icon::Trash)) }
        }
    }
}

fn delete_dialog(key: &str, row: &Row<'_>) -> Markup {
    let name = &row.spec.name;
    let x_ref = format!("delete{}", row.index);
    let title_id = format!("delete-sidecar-{}-title", row.index);
    confirm_dialog(&Confirm {
        frame: DialogFrame {
            x_ref: &x_ref,
            title_id: &title_id,
            title: html! { "Delete sidecar " (name) "?" },
            open_on_load: false,
        },
        body: html! {
            p class=(DIALOG_TEXT_CLASS) { "Task runs created from now on start without it. Runs that are already active keep it until they end." }
        },
        keep_label: "Keep sidecar",
        confirm: html! {
            button type="button" class=(action_class(ButtonKind::Danger)) hx-delete=(page_path(key, name))
                hx-target=(Region::SidecarsList.selector()) hx-swap="outerHTML" { "Delete" }
        },
    })
}

fn totals(rows: &[Row<'_>]) -> Markup {
    let sum = |limits: bool, resource: &str| -> i128 {
        rows.iter()
            .filter_map(|row| {
                let values = if limits {
                    &row.resources.limits
                } else {
                    &row.resources.requests
                };
                quantity_nanos(values.get(resource)?)
            })
            .sum()
    };
    let line = |limits| {
        format!(
            "{} CPU · {}",
            cpu(sum(limits, "cpu")),
            memory(sum(limits, "memory"))
        )
    };
    let count = rows.len();
    let noun = if count == 1 { "sidecar" } else { "sidecars" };
    html! {
        div class="flex flex-col gap-1 md:flex-row md:flex-wrap md:items-baseline md:gap-x-4" {
            p class="text-meta font-medium" { "Total for " (count) " " (noun) }
            p class="font-mono text-xs text-muted" { "Requests " (line(false)) }
            p class="font-mono text-xs text-muted" { "Limits " (line(true)) }
            p class="text-xs text-faint" { "Added to the agent's resources in every task run's pod." }
        }
    }
}

/// `<cpu> CPU · <memory>` of one side of the resources; a value nobody set is a dash.
fn amounts(values: &std::collections::BTreeMap<String, String>) -> String {
    let value = |name: &str| values.get(name).map_or("–", String::as_str);
    format!("{} CPU · {}", value("cpu"), value("memory"))
}

/// A sum of CPU quantities, in cores or millicores.
fn cpu(nanos: i128) -> String {
    let millis = nanos / 1_000_000;
    if millis % 1000 == 0 {
        format!("{}", millis / 1000)
    } else {
        format!("{millis}m")
    }
}

/// A sum of memory quantities, in the largest binary unit that holds it exactly.
fn memory(nanos: i128) -> String {
    let bytes = nanos / 1_000_000_000;
    [("Gi", 1_i128 << 30), ("Mi", 1 << 20), ("Ki", 1 << 10)]
        .into_iter()
        .find(|(_, size)| bytes > 0 && bytes % size == 0)
        .map_or_else(
            || bytes.to_string(),
            |(unit, size)| format!("{}{unit}", bytes / size),
        )
}
