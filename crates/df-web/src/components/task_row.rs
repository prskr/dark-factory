//! The task row (`PenPot`: `Task row`, built by `task-list-tree`): one `li` of the task list with
//! the key line (needs-you dot, key, badge, subtask chip, avatar, time), the title and one line of
//! detail. The list, the filters and the controls that open subtasks stay in `task_pages::tree`,
//! which builds a [`TaskRow`] from its data.

use jiff::Timestamp;
use maud::{Markup, html};
use uuid::Uuid;

use super::persona_avatar::{AvatarSize, persona_avatar};
use super::short_time;
use crate::htmx::Region;

/// How deep a row sits: a top-level (or scoped) task, or a subtask below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowLevel {
    Top,
    /// A subtask; `last` is the last one below its task.
    Sub {
        last: bool,
    },
}

/// What a row shows. Each field is a slot of the `PenPot` board.
pub struct TaskRow<'a> {
    pub key: &'a str,
    /// The link of the row, with the query of the list.
    pub href: &'a str,
    pub level: RowLevel,
    /// The row is the open task.
    pub current: bool,
    /// The needs-you dot (`needs_you_dot`).
    pub dot: Option<Markup>,
    /// The status badge.
    pub badge: Option<Markup>,
    /// The `done/total` chip of the subtasks (`count_pill`), empty without subtasks.
    pub chip: Markup,
    pub persona_id: Option<Uuid>,
    pub persona_name: &'a str,
    pub updated_at: Timestamp,
    /// The deletion date of a deleted task, shown instead of the update time (the Deleted
    /// filter, `task-retention` 7.2).
    pub deleted_at: Option<Timestamp>,
    pub title: &'a str,
    /// The title is the placeholder the task has until the agent names it.
    pub placeholder_title: bool,
    /// The title is struck through (a completed task).
    pub struck: bool,
    /// "Resumes at …", "N subtasks need you" or the status line.
    pub detail: Option<String>,
    /// "project · persona", on top-level rows only.
    pub meta: Option<String>,
    /// The control in the left gutter that opens the subtasks or scopes the list.
    pub control: Option<Markup>,
}

/// The row as an `li`. Its link swaps the task into the workspace without touching the list; once
/// that load succeeded `aria-current` moves (the live morph ignores it).
pub fn task_row(row: &TaskRow<'_>) -> Markup {
    let sub = matches!(row.level, RowLevel::Sub { .. });
    let divider = match row.level {
        RowLevel::Top | RowLevel::Sub { last: true } => " border-b border-border",
        RowLevel::Sub { last: false } => "",
    };
    let li_class = if sub {
        "relative before:absolute before:inset-y-0 before:left-4 before:w-px before:bg-border"
    } else {
        "relative"
    };
    let link_class = format!(
        "block min-h-11 border-l-[3px] border-l-transparent pr-5 hover:bg-sunk aria-[current=page]:border-l-accent aria-[current=page]:bg-accent-soft{divider} {}",
        if sub {
            "py-3 pl-[55px]"
        } else {
            "py-3.5 pl-[35px]"
        }
    );
    html! {
        li id={"row-" (row.key)} class=(li_class) {
            a href=(row.href) hx-get=(row.href) hx-target=(Region::WsDetail.selector()) hx-select=(Region::WsDetail.selector()) hx-swap="outerHTML" hx-push-url="true"
                data-focus-after-swap=(Region::TaskHead.selector())
                aria-current=[row.current.then_some("page")]
                "x-on:htmx:after:swap.document"="selected($el, $event)"
                class=(link_class) {
                div class="flex items-center gap-2" {
                    @if let Some(dot) = &row.dot { (dot) }
                    span class="font-mono text-xs text-faint" { (row.key) }
                    @if let Some(badge) = &row.badge { (badge) }
                    (row.chip)
                    div class="ml-auto flex items-center gap-1.5" {
                        (persona_avatar(row.persona_id, row.persona_name, AvatarSize::Row))
                        @if let Some(deleted_at) = row.deleted_at {
                            time datetime=(deleted_at.to_string()) class="font-mono text-xs text-faint" { (deleted_at.strftime("%b %d").to_string()) }
                        } @else {
                            time datetime=(row.updated_at.to_string()) class="font-mono text-xs text-faint" { (short_time(row.updated_at)) }
                        }
                    }
                }
                div title=(row.title) class={"mt-0.5 truncate " @if sub { "text-sm" } @else { "text-lead" } " font-medium" @if row.placeholder_title { " italic text-muted" } @if row.struck { " line-through" }} { (row.title) }
                @if let Some(detail) = &row.detail {
                    div class="mt-0.5 truncate text-xs text-muted" { (detail) }
                }
                @if let Some(meta) = &row.meta { div class="mt-1 text-xs text-faint" { (meta) } }
            }
            @if let Some(control) = &row.control { (control) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(level: RowLevel) -> TaskRow<'static> {
        TaskRow {
            key: "DF-7",
            href: "/tasks/DF-7?sort=updated",
            level,
            current: false,
            dot: None,
            badge: None,
            chip: html! {},
            persona_id: None,
            persona_name: "Ada",
            updated_at: Timestamp::from_second(1_700_000_000).unwrap(),
            deleted_at: None,
            title: "Fix the build",
            placeholder_title: false,
            struck: false,
            detail: None,
            meta: Some("Dark Factory · Ada".to_owned()),
            control: None,
        }
    }

    fn html_of(row: &TaskRow<'_>) -> String {
        task_row(row).into_string()
    }

    #[test]
    fn a_top_level_row_has_a_divider_the_wide_indent_and_its_project_line() {
        let html = html_of(&row(RowLevel::Top));

        assert!(
            html.starts_with("<li id=\"row-DF-7\" class=\"relative\">"),
            "{html}"
        );
        assert!(
            html.contains("border-b border-border py-3.5 pl-[35px]"),
            "{html}"
        );
        assert!(html.contains("text-lead font-medium"), "{html}");
        assert!(html.contains("Dark Factory · Ada"), "{html}");
        assert!(
            html.contains("hx-push-url=\"true\"")
                && html.contains("href=\"/tasks/DF-7?sort=updated\""),
            "{html}"
        );
    }

    #[test]
    fn a_subtask_row_has_the_tree_guide_and_only_the_last_one_a_divider() {
        let mut last = row(RowLevel::Sub { last: true });
        let mut middle = row(RowLevel::Sub { last: false });
        last.meta = None;
        middle.meta = None;
        let (last, middle) = (html_of(&last), html_of(&middle));

        for html in [&last, &middle] {
            assert!(
                html.contains(
                    "before:absolute before:inset-y-0 before:left-4 before:w-px before:bg-border"
                ),
                "{html}"
            );
            assert!(
                html.contains("py-3 pl-[55px]") && html.contains("text-sm font-medium"),
                "{html}"
            );
            assert!(
                !html.contains("Dark Factory"),
                "no project line on a subtask: {html}"
            );
        }
        assert!(last.contains("border-b border-border"), "{last}");
        assert!(!middle.contains("border-b"), "{middle}");
    }

    #[test]
    fn the_open_row_is_the_current_page_with_the_accent_edge() {
        let mut open = row(RowLevel::Top);
        open.current = true;
        let (open, closed) = (html_of(&open), html_of(&row(RowLevel::Top)));

        assert!(open.contains("aria-current=\"page\""), "{open}");
        assert!(!closed.contains("aria-current=\"page\""), "{closed}");
        for html in [&open, &closed] {
            assert!(
                html.contains(
                    "aria-[current=page]:border-l-accent aria-[current=page]:bg-accent-soft"
                ),
                "{html}"
            );
        }
    }

    #[test]
    fn a_control_follows_the_link_inside_the_row() {
        let mut with = row(RowLevel::Top);
        with.control = Some(html! { a id="control-DF-7" { "open" } });
        let html = html_of(&with);

        assert!(
            html.contains("</a><a id=\"control-DF-7\">open</a></li>"),
            "{html}"
        );
        assert!(
            !html_of(&row(RowLevel::Top)).contains("control-"),
            "no control without a slot"
        );
    }

    #[test]
    fn a_completed_task_with_a_placeholder_title_is_struck_and_italic_and_shows_its_detail() {
        let mut done = row(RowLevel::Top);
        done.struck = true;
        done.placeholder_title = true;
        done.detail = Some("Resumes at 10:00".to_owned());
        done.dot = Some(html! { span class="dot" {} });
        done.badge = Some(html! { span class="badge" {} });
        let html = html_of(&done);

        assert!(
            html.contains("font-medium italic text-muted line-through"),
            "{html}"
        );
        assert!(
            html.contains(
                "<div class=\"mt-0.5 truncate text-xs text-muted\">Resumes at 10:00</div>"
            ),
            "{html}"
        );
        let at = |needle: &str| {
            html.find(needle)
                .unwrap_or_else(|| panic!("{needle}: {html}"))
        };
        assert!(
            at("class=\"dot\"") < at("DF-7</span>") && at("DF-7</span>") < at("class=\"badge\""),
            "{html}"
        );
    }
}
