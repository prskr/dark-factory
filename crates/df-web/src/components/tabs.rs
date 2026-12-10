//! The look of an underline tab (the `PenPot` component `Tab`, style Underline): the selected tab is
//! medium weight with a 2 px accent line, the others are muted and regular. The behavior (roles,
//! keys, selection) is the caller's: the `tabs` component for page and details tabs, the
//! `markdownField` component for the tabs of a text answer.

use maud::{Markup, html};

use super::badges::{count_label, count_pill};

/// Classes every underline tab shares. The caller adds its height, padding and text size. The tab
/// also needs `aria-selected`, which the classes below react to, and holds a [`tab_marker`].
pub const TAB_CLASS: &str = "group relative min-h-11 whitespace-nowrap text-muted aria-selected:font-medium aria-selected:text-text";

/// How far the accent line is inset from the sides of its tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerInset {
    /// The line spans the tab (tabs with little padding).
    None,
    /// 8 px from each side (tabs with padding of their own).
    Narrow,
}

/// The 2 px accent line under the selected tab, shown only while the tab has
/// `aria-selected="true"`. Put it first inside the tab, which carries [`TAB_CLASS`].
pub fn tab_marker(inset: MarkerInset) -> Markup {
    // Full class strings: the stylesheet is built from the literals in the source.
    let class = match inset {
        MarkerInset::None => {
            "absolute inset-x-0 bottom-0 hidden h-0.5 rounded-full bg-accent-strong group-aria-selected:block"
        }
        MarkerInset::Narrow => {
            "absolute inset-x-2 bottom-0 hidden h-0.5 rounded-full bg-accent-strong group-aria-selected:block"
        }
    };
    html! { span aria-hidden="true" class=(class) {} }
}

/// How a tab row looks and where it sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabsStyle {
    /// A page: the row on top with a 2 px accent line under the open tab.
    Underline,
    /// A wide modal: the tabs on the left (on top below 768 px), a 3 px accent bar at the left
    /// edge of the open one.
    Side,
    /// The details column: compact tabs, the open one with the accent line under it.
    Inline,
    /// A card: the open tab joins the panel below it.
    Folder,
}

/// The count after the label of a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabCount {
    /// A plain number ([`count_label`]).
    Plain(usize),
    /// `done/total` of the subtasks, the pill of the task list ([`count_pill`]).
    Progress { done: i64, total: i64 },
}

/// One tab of [`tabs`].
#[derive(Debug, Clone, Copy)]
pub struct TabItem<'a> {
    /// The `data-tab` value and the Alpine state of the tab; the element id is `tab-<id>`.
    pub id: &'a str,
    /// The id of the panel the tab controls.
    pub panel_id: &'a str,
    pub label: &'a str,
    /// A count after the label.
    pub count: Option<TabCount>,
    /// The panel has no fields to save (`data-nosave`).
    pub no_save: bool,
}

/// The classes of one tab of `style`. They react to `aria-selected`, so a link that is a tab
/// carries `aria-selected` and a [`tab_marker`] too. The part the styles share comes from
/// [`TAB_CLASS`]; every class name stays a whole literal in the source, because the stylesheet is
/// built from the literals.
pub fn tab_class(style: TabsStyle) -> String {
    match style {
        TabsStyle::Underline => format!(
            "{TAB_CLASS} flex shrink-0 items-center px-3 text-sm hover:text-text md:px-4"
        ),
        TabsStyle::Side => format!(
            "{TAB_CLASS} flex shrink-0 items-center rounded-lg px-3 text-sm hover:bg-sunk aria-selected:bg-sunk md:min-h-9"
        ),
        TabsStyle::Inline => format!("{TAB_CLASS} flex shrink-0 items-center px-2 lg:min-h-8"),
        TabsStyle::Folder => "-mb-px min-h-9 rounded-t-md border border-transparent px-3 text-sm text-muted hover:text-text aria-selected:border-border aria-selected:border-b-panel aria-selected:bg-panel aria-selected:font-medium aria-selected:text-text".to_owned(),
    }
}

fn list_class(style: TabsStyle) -> &'static str {
    match style {
        TabsStyle::Underline => {
            "flex shrink-0 gap-1 overflow-x-auto scroll-px-3 border-b border-border md:px-4"
        }
        TabsStyle::Side => {
            "flex shrink-0 gap-1 overflow-x-auto scroll-px-3 border-b border-border px-3 py-2 md:w-42 md:flex-col md:overflow-visible md:border-r md:border-b-0 md:py-4"
        }
        TabsStyle::Inline => "flex items-center gap-2 overflow-x-auto text-sm",
        TabsStyle::Folder => "flex shrink-0",
    }
}

fn marker(style: TabsStyle) -> Markup {
    match style {
        TabsStyle::Underline | TabsStyle::Inline => tab_marker(MarkerInset::Narrow),
        TabsStyle::Side => {
            html! { span aria-hidden="true" class="absolute inset-y-2 left-0 hidden w-[3px] rounded-sm bg-accent-strong group-aria-selected:block" {} }
        }
        TabsStyle::Folder => html! {},
    }
}

/// A row of tabs for the Alpine component `tabs` (`scripts/tabs.ts`), which holds the open tab in
/// `tab`. `selected` is the id of the tab that is open until Alpine takes over. The panels, their
/// `x-show` and the component's `x-data` are the caller's.
pub fn tabs(label: &str, style: TabsStyle, items: &[TabItem<'_>], selected: &str) -> Markup {
    html! {
        // The details column gets its tab bar later (with the first artifact): `adopt()` makes
        // the panels it controls tabpanels.
        div role="tablist" aria-label=(label) "x-on:keydown"="move($event)"
            x-init=[(style == TabsStyle::Inline).then_some("adopt()")] class=(list_class(style)) {
            @for item in items {
                @let open = item.id == selected;
                button type="button" role="tab" id={"tab-" (item.id)} data-tab=(item.id) data-nosave[item.no_save]
                    aria-controls=(item.panel_id) aria-selected=(open) tabindex=(if open { "0" } else { "-1" })
                    ":aria-selected"={"tab === '" (item.id) "'"} ":tabindex"={"tab === '" (item.id) "' ? 0 : -1"}
                    "x-on:click"={"tab = '" (item.id) "'"} class=(tab_class(style)) {
                    (marker(style))
                    (item.label)
                    @match item.count {
                        Some(TabCount::Plain(n)) => { " " (count_label(&n.to_string())) }
                        Some(TabCount::Progress { done, total }) => {
                            span class="ml-1.5 inline-flex align-middle" title={(done) " of " (total) " subtasks done"} {
                                (count_pill(&format!("{done}/{total}")))
                            }
                        }
                        None => {}
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEMS: [TabItem<'_>; 2] = [
        TabItem {
            id: "overview",
            panel_id: "panel-overview",
            label: "Overview",
            count: None,
            no_save: false,
        },
        TabItem {
            id: "subtasks",
            panel_id: "panel-subtasks",
            label: "Subtasks",
            count: Some(TabCount::Plain(3)),
            no_save: true,
        },
    ];

    fn row(style: TabsStyle) -> String {
        tabs("Details", style, &ITEMS, "overview").into_string()
    }

    #[test]
    fn a_row_is_a_labelled_tablist_with_arrow_keys() {
        let html = row(TabsStyle::Underline);

        assert!(
            html.starts_with(
                "<div role=\"tablist\" aria-label=\"Details\" x-on:keydown=\"move($event)\""
            ),
            "{html}"
        );
    }

    #[test]
    fn each_tab_names_its_panel_and_only_the_selected_one_is_in_the_tab_order() {
        let html = row(TabsStyle::Underline);

        assert!(
            html.contains("role=\"tab\" id=\"tab-overview\" data-tab=\"overview\" aria-controls=\"panel-overview\" aria-selected=\"true\" tabindex=\"0\""),
            "{html}"
        );
        assert!(
            html.contains("id=\"tab-subtasks\" data-tab=\"subtasks\" data-nosave aria-controls=\"panel-subtasks\" aria-selected=\"false\" tabindex=\"-1\""),
            "{html}"
        );
        assert!(
            html.contains(":aria-selected=\"tab === 'subtasks'\"")
                && html.contains(":tabindex=\"tab === 'subtasks' ? 0 : -1\"")
                && html.contains("x-on:click=\"tab = 'subtasks'\""),
            "{html}"
        );
        assert_eq!(html.matches("data-nosave").count(), 1, "{html}");
    }

    #[test]
    fn a_count_follows_the_label() {
        let html = row(TabsStyle::Inline);

        assert!(
            html.contains(
                "Subtasks <span class=\"ml-1.5 text-meta font-normal text-faint\">3</span>"
            ),
            "{html}"
        );
        assert!(!html.contains(">Overview <span"), "{html}");
    }

    #[test]
    fn the_details_row_adopts_its_panels_and_marks_the_open_tab_with_the_accent_line() {
        let html = row(TabsStyle::Inline);

        assert!(html.contains("x-init=\"adopt()\""), "{html}");
        assert!(
            html.contains("absolute inset-x-2 bottom-0 hidden h-0.5 rounded-full bg-accent-strong group-aria-selected:block"),
            "{html}"
        );
        assert!(!row(TabsStyle::Underline).contains("x-init"));
    }

    #[test]
    fn the_style_picks_the_marker() {
        assert!(
            row(TabsStyle::Side).contains("absolute inset-y-2 left-0 hidden w-[3px]"),
            "a vertical bar"
        );
        assert!(
            row(TabsStyle::Underline).contains("absolute inset-x-2 bottom-0"),
            "a line under the label"
        );
        assert!(
            !row(TabsStyle::Folder).contains("aria-hidden"),
            "joins the panel"
        );
        assert!(tab_class(TabsStyle::Folder).contains("aria-selected:border-b-panel"));
        assert!(tab_class(TabsStyle::Side).contains("aria-selected:bg-sunk"));
    }

    #[test]
    fn the_marker_is_shown_only_for_the_selected_tab_and_hidden_from_screen_readers() {
        for inset in [MarkerInset::None, MarkerInset::Narrow] {
            let html = tab_marker(inset).into_string();

            assert!(html.contains("aria-hidden=\"true\""), "{html}");
            assert!(
                html.contains(" hidden ") && html.contains("group-aria-selected:block"),
                "{html}"
            );
            assert!(
                html.contains("h-0.5") && html.contains("bg-accent-strong"),
                "{html}"
            );
        }
    }

    #[test]
    fn a_tab_is_medium_weight_and_text_colored_only_while_selected() {
        assert!(TAB_CLASS.contains("aria-selected:font-medium"));
        assert!(TAB_CLASS.contains("aria-selected:text-text"));
        assert!(TAB_CLASS.contains("text-muted"));
    }
}
