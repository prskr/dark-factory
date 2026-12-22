//! Native modal `<dialog>`s that live in the page and are opened from a menu or a button
//! (`$refs.<x_ref>.showModal()`), as opposed to [`super::overlay::dialog`], which htmx inserts and
//! which removes itself on close.

use maud::{Markup, html};

use super::actions::{ButtonKind, action_class};

/// The frame of a modal `<dialog>`, centered from `md` and anchored to the bottom on a phone.
pub const DIALOG_CLASS: &str = "fixed inset-x-0 bottom-0 m-0 mt-auto w-full max-w-none overflow-visible bg-transparent p-3 text-text backdrop:bg-black/50 md:inset-0 md:m-auto md:h-fit md:max-w-md md:p-0";

/// A paragraph of a dialog: 14 px, 15 px on a phone. `font-normal` because a dialog sits inside the
/// menu it is opened from and inherits its weight.
pub const DIALOG_TEXT_CLASS: &str = "mt-3 text-sm font-normal max-md:text-lead";

/// The row of buttons: stacked full width on a phone, the primary one first there (so last in the
/// DOM order of the reversed column), right-aligned from `md`.
pub const BUTTON_ROW_CLASS: &str = "mt-5 flex flex-col-reverse gap-2 md:flex-row md:justify-end";

/// A modal dialog opened by `$refs.<x_ref>.showModal()`: the frame, a card with the title and
/// `body`. A click on the backdrop closes it. `open_on_load` opens it as soon as it is rendered
/// (a dialog that reports a failure after its action reloaded the page).
pub fn ref_dialog(frame: &DialogFrame<'_>, body: Markup) -> Markup {
    html! {
        dialog x-ref=(frame.x_ref) aria-labelledby=(frame.title_id)
            x-init=[frame.open_on_load.then_some("$el.showModal()")]
            "x-on:click"="$event.target === $el && $el.close()" class=(DIALOG_CLASS) {
            div class="rounded-2xl border border-border bg-panel p-5 shadow-lg" {
                h2 id=(frame.title_id) class="text-lg font-semibold" { (frame.title) }
                (body)
            }
        }
    }
}

/// What names and opens a [`ref_dialog`].
pub struct DialogFrame<'a> {
    /// The `x-ref` that opens it: `$refs.<x_ref>.showModal()`.
    pub x_ref: &'a str,
    pub title_id: &'a str,
    pub title: Markup,
    pub open_on_load: bool,
}

/// A confirmation: title, text, a button that keeps things as they are and the confirm button.
pub struct Confirm<'a> {
    pub frame: DialogFrame<'a>,
    /// Paragraphs (with [`DIALOG_TEXT_CLASS`]) and an error line.
    pub body: Markup,
    /// The label of the button that closes the dialog: "Keep task", "Cancel".
    pub keep_label: &'a str,
    /// The danger button with its `hx-*` attributes: they differ per use.
    pub confirm: Markup,
}

/// A confirmation dialog on [`ref_dialog`]. The keep button comes first in the DOM, so it stacks
/// below the confirm button on a phone.
pub fn confirm_dialog(c: &Confirm<'_>) -> Markup {
    let x_ref = c.frame.x_ref;
    ref_dialog(
        &c.frame,
        html! {
            (c.body)
            div class=(BUTTON_ROW_CLASS) {
                button type="button" "x-on:click"={"$refs." (x_ref) ".close()"}
                    class=(action_class(ButtonKind::Secondary)) { (c.keep_label) }
                (c.confirm)
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(open_on_load: bool) -> DialogFrame<'static> {
        DialogFrame {
            x_ref: "d",
            title_id: "d-title",
            title: html! { "Title" },
            open_on_load,
        }
    }

    fn confirm(open_on_load: bool) -> String {
        confirm_dialog(&Confirm {
            frame: DialogFrame {
                x_ref: "cancelDialog",
                title_id: "cancel-title",
                title: html! { "Cancel DF-1?" },
                open_on_load,
            },
            body: html! { p class=(DIALOG_TEXT_CLASS) { "Stops the run." } },
            keep_label: "Keep task",
            confirm: html! { button type="button" class="confirm" { "Cancel task" } },
        })
        .into_string()
    }

    #[test]
    fn the_frame_is_a_labelled_modal_that_a_backdrop_click_closes() {
        let html = ref_dialog(&frame(false), html! { p { "x" } }).into_string();

        assert!(
            html.starts_with("<dialog x-ref=\"d\" aria-labelledby=\"d-title\""),
            "{html}"
        );
        assert!(
            html.contains("x-on:click=\"$event.target === $el &amp;&amp; $el.close()\""),
            "{html}"
        );
        assert!(html.contains(DIALOG_CLASS), "{html}");
        assert!(
            html.contains("<h2 id=\"d-title\" class=\"text-lg font-semibold\">Title</h2><p>x</p>"),
            "{html}"
        );
        assert!(!html.contains("showModal"), "closed on load: {html}");
    }

    #[test]
    fn a_dialog_that_opens_on_load_calls_show_modal() {
        let html = ref_dialog(&frame(true), html! {}).into_string();

        assert!(html.contains("x-init=\"$el.showModal()\""), "{html}");
    }

    #[test]
    fn keep_comes_before_the_confirm_button_and_closes_the_dialog() {
        let html = confirm(false);

        let keep = html.find("Keep task").expect("keep button");
        let confirm = html.find("class=\"confirm\"").expect("confirm button");
        assert!(keep < confirm, "{html}");
        assert!(
            html.contains("x-on:click=\"$refs.cancelDialog.close()\""),
            "{html}"
        );
        assert!(
            html.contains("mt-5 flex flex-col-reverse gap-2 md:flex-row md:justify-end"),
            "{html}"
        );
        assert!(html.contains("Stops the run."), "{html}");
    }

    #[test]
    fn a_confirmation_can_open_on_load() {
        assert!(confirm(true).contains("x-init=\"$el.showModal()\""));
        assert!(!confirm(false).contains("x-init"));
    }
}
