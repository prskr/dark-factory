//! Buttons and links that look like buttons. Every target is at least 44 px high on screens
//! below 1024 px (`min-h-11`) and 40 px from there on.

use maud::{Markup, html};

use super::icons::{Icon, icon};

/// Visual weight of an action: one primary action per view, the rest secondary or ghost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// Filled with the accent color; the one thing the view wants done.
    Primary,
    /// Outlined.
    Secondary,
    /// Text only, for toolbars and dismissals.
    Ghost,
    /// Outlined in the danger color; confirms something destructive.
    Danger,
}

/// Classes of an action; use it on elements that need their own attributes (`hx-*`, `x-*`).
pub fn action_class(kind: ButtonKind) -> &'static str {
    match kind {
        ButtonKind::Primary => {
            "inline-flex min-h-11 items-center justify-center gap-2 rounded-control px-4 text-sm font-semibold lg:min-h-10 bg-accent text-on-accent hover:brightness-95"
        }
        ButtonKind::Secondary => {
            "inline-flex min-h-11 items-center justify-center gap-2 rounded-control px-4 text-sm font-medium lg:min-h-10 border border-border bg-panel text-text hover:bg-sunk disabled:cursor-not-allowed disabled:bg-sunk disabled:text-faint"
        }
        ButtonKind::Ghost => {
            "inline-flex min-h-11 items-center justify-center gap-2 rounded-control px-4 text-sm font-medium lg:min-h-10 text-muted hover:bg-sunk hover:text-text"
        }
        ButtonKind::Danger => {
            "inline-flex min-h-11 items-center justify-center gap-2 rounded-control px-4 text-sm font-medium lg:min-h-10 border border-failed/40 bg-panel text-failed hover:bg-danger-soft"
        }
    }
}

/// Classes of a square icon-only control. It needs an `aria-label`.
pub const ICON_BUTTON_CLASS: &str = "inline-flex size-11 shrink-0 items-center justify-center rounded-lg text-muted hover:bg-sunk hover:text-text lg:size-9";

/// Classes of the round accent action of a message box or card (Send, Create task): an icon in a
/// 44 px circle. It needs an `aria-label`.
pub const ROUND_ACTION_CLASS: &str = "inline-flex size-11 shrink-0 items-center justify-center rounded-full bg-accent text-on-accent hover:brightness-95";

/// Classes of the round toggle beside the round action of a card (the "Task options" `+` of the
/// new-task composer): an outlined 44 px circle (36 px from 1024 px). Add [`ROUND_TOGGLE_CLOSED`]
/// or [`ROUND_TOGGLE_OPEN`] by its state, as in [`round_toggle_state`].
pub const ROUND_TOGGLE_CLASS: &str =
    "inline-flex size-11 shrink-0 items-center justify-center rounded-full border lg:size-9";

/// The round toggle while what it opens is closed.
pub const ROUND_TOGGLE_CLOSED: &str = "border-border text-muted hover:bg-sunk";

/// The round toggle while what it opens is open: the accent border and the soft accent fill.
pub const ROUND_TOGGLE_OPEN: &str = "border-accent-strong bg-accent-soft text-accent-strong";

/// The Alpine `:class` expression that picks the state of a [`ROUND_TOGGLE_CLASS`] element from
/// the boolean expression `open`.
pub fn round_toggle_state(open: &str) -> String {
    format!("{open} ? '{ROUND_TOGGLE_OPEN}' : '{ROUND_TOGGLE_CLOSED}'")
}

/// The pill variant of [`ROUND_ACTION_CLASS`] for an action with a word (Save).
pub const ROUND_PILL_CLASS: &str = "inline-flex min-h-11 shrink-0 items-center justify-center gap-2 rounded-full bg-accent px-5 text-sm font-semibold text-on-accent hover:brightness-95";

/// The content of a button with a leading icon: a 14 px icon, 8 px before the label (the `gap-2`
/// of [`action_class`]). Put it into an element that carries [`action_class`], or use
/// [`button_with_icon`].
pub fn icon_label(glyph: Icon, label: &str) -> Markup {
    html! { span class="inline-flex items-center gap-2 [&_svg]:size-3.5" { (icon(glyph)) (label) } }
}

/// A `type=button` button with a leading icon.
pub fn button_with_icon(kind: ButtonKind, glyph: Icon, label: &str) -> Markup {
    html! { button type="button" class=(action_class(kind)) { (icon_label(glyph, label)) } }
}

/// The toggle of a collapsed filter area (the network traffic's "Advanced", the memories'
/// "Filter"): the filter icon, `label` and a pill with the number of active filters. It flips the
/// Alpine variable `open_var`; `controls` is the id of the area it opens, `open` whether the area
/// is open on load. With `live_count` (an Alpine variable) the pill follows that variable;
/// otherwise it shows `count` and only when it is above 0.
pub fn filter_toggle(
    label: &str,
    controls: &str,
    open: bool,
    open_var: &str,
    count: usize,
    live_count: Option<&str>,
) -> Markup {
    const PILL: &str = "rounded-full bg-ink px-1.5 text-xs text-panel";
    html! {
        button type="button" "x-on:click"={(open_var) " = !" (open_var)} aria-controls=(controls)
            aria-expanded=(if open { "true" } else { "false" }) ":aria-expanded"=(open_var)
            class={(action_class(ButtonKind::Secondary)) " whitespace-nowrap"} {
            (icon(Icon::Filter))
            (label)
            @if let Some(live) = live_count {
                span class=(PILL) "x-show"={(live) " > 0"} "x-text"=(live) x-cloak[count == 0] { (count) }
            } @else if count > 0 {
                span class=(PILL) { (count) }
            }
        }
    }
}

/// A `type=button` button.
pub fn button(kind: ButtonKind, label: &str) -> Markup {
    html! { button type="button" class=(action_class(kind)) { (label) } }
}

/// A form's submit button.
pub fn submit_button(kind: ButtonKind, label: &str) -> Markup {
    html! { button type="submit" class=(action_class(kind)) { (label) } }
}

/// A link styled as a button.
pub fn link_button(kind: ButtonKind, href: &str, label: &str) -> Markup {
    html! { a href=(href) class=(action_class(kind)) { (label) } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_round_toggle_is_an_outline_that_turns_accent_when_open() {
        assert!(
            ROUND_TOGGLE_CLASS.contains("size-11") && ROUND_TOGGLE_CLASS.contains("rounded-full")
        );
        assert!(ROUND_TOGGLE_CLASS.contains("border"));
        assert!(
            ROUND_TOGGLE_CLOSED.contains("border-border")
                && ROUND_TOGGLE_CLOSED.contains("text-muted")
        );
        assert!(
            ROUND_TOGGLE_OPEN.contains("border-accent-strong")
                && ROUND_TOGGLE_OPEN.contains("bg-accent-soft")
        );
        assert_eq!(
            round_toggle_state("linking"),
            format!("linking ? '{ROUND_TOGGLE_OPEN}' : '{ROUND_TOGGLE_CLOSED}'")
        );
    }

    #[test]
    fn a_button_with_an_icon_has_a_14_px_icon_before_its_label() {
        let html =
            button_with_icon(ButtonKind::Danger, Icon::Trash, "Delete MCP server").into_string();

        assert!(
            html.contains("type=\"button\"") && html.contains(action_class(ButtonKind::Danger)),
            "{html}"
        );
        let svg = html.find("<svg").expect("the icon");
        let label = html.find("Delete MCP server").expect("the label");
        assert!(svg < label, "{html}");
        assert!(
            html.contains("gap-2 [&amp;_svg]:size-3.5") && html.contains("aria-hidden=\"true\""),
            "{html}"
        );
    }

    #[test]
    fn actions_are_touch_sized_and_named() {
        for kind in [
            ButtonKind::Primary,
            ButtonKind::Secondary,
            ButtonKind::Ghost,
        ] {
            assert!(action_class(kind).contains("min-h-11"), "{kind:?}");
        }
        assert!(ICON_BUTTON_CLASS.contains("size-11"));
        let html = submit_button(ButtonKind::Primary, "Send").into_string();
        assert!(
            html.contains("type=\"submit\"") && html.contains(">Send<"),
            "{html}"
        );
        let html = link_button(ButtonKind::Secondary, "/x", "Open").into_string();
        assert!(html.contains("href=\"/x\"") && html.contains(">Open<"));
        assert!(
            button(ButtonKind::Ghost, "Cancel")
                .into_string()
                .contains("type=\"button\"")
        );
    }

    #[test]
    fn actions_are_40_px_rounded_and_weighted_by_kind() {
        for kind in [
            ButtonKind::Primary,
            ButtonKind::Secondary,
            ButtonKind::Ghost,
        ] {
            let class = action_class(kind);
            assert!(
                class.contains("min-h-11")
                    && class.contains("lg:min-h-10")
                    && class.contains("rounded-control"),
                "{kind:?}"
            );
        }
        let secondary = action_class(ButtonKind::Secondary);
        assert!(
            secondary.contains("border-border ") && !secondary.contains("border-border-strong")
        );
        assert!(action_class(ButtonKind::Primary).contains("font-semibold"));
        assert!(action_class(ButtonKind::Secondary).contains("font-medium"));
    }

    #[test]
    fn icon_buttons_are_36_px_rounded_ghosts() {
        for part in [
            "size-11",
            "lg:size-9",
            "rounded-lg",
            "text-muted",
            "hover:bg-sunk",
        ] {
            assert!(ICON_BUTTON_CLASS.contains(part), "{part}");
        }
    }

    #[test]
    fn round_actions_are_touch_sized_accent_fills() {
        assert!(
            ROUND_ACTION_CLASS.contains("size-11") && ROUND_ACTION_CLASS.contains("rounded-full")
        );
        assert!(ROUND_PILL_CLASS.contains("min-h-11") && ROUND_PILL_CLASS.contains("rounded-full"));
        for class in [ROUND_ACTION_CLASS, ROUND_PILL_CLASS] {
            assert!(
                class.contains("bg-accent") && class.contains("text-on-accent"),
                "{class}"
            );
        }
    }

    #[test]
    fn primary_is_the_only_accent_fill() {
        assert!(action_class(ButtonKind::Primary).contains("bg-accent"));
        assert!(!action_class(ButtonKind::Secondary).contains("bg-accent"));
        assert!(!action_class(ButtonKind::Ghost).contains("bg-accent"));
    }
}
