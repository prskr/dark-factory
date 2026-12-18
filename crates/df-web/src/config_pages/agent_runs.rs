//! The group "Agent runs" of the project's General tab: the strategy of the continuation summary
//! (`configuration-management`, "Continuation summary strategy of a project"; design D5).

use df_core::ContinuationSummary;
use maud::{Markup, html};

use crate::components::FormErrors;
use crate::components::forms::{
    INPUT_CLASS, SELECT_CLASS, described_by, field_label, invalid, select_chevron,
};

const HINT: &str = "Used when a new run cannot resume the agent's session. Mechanical: built from the transcript, no model call. Minion: the factory minion rewrites it after each run and receives the transcript.";
const NEEDS_MODEL: &str = "Minion needs a factory minion model under Model providers.";
const NEEDS_MODEL_OPTION: &str = "Minion — needs a factory minion model";
const OFF_TITLE: &str = "Minion off";
const OFF_BODY: &str =
    "The mechanical summary is used until a factory minion model is set under Model providers.";

/// The select with its hint. Without a minion model the option `minion` is disabled, except for
/// a project that stores it: that one keeps the enabled option (a disabled selected option is
/// not submitted, so a save would reset the value) and gets a notice instead.
pub(super) fn field(chosen: &str, minion_on: bool, errors: &FormErrors) -> Markup {
    let name = "continuation_summary";
    let minion_stored = chosen == ContinuationSummary::Minion.as_str();
    let needs_model = !minion_on && !minion_stored;
    let hint = if needs_model {
        format!("{HINT} {NEEDS_MODEL}")
    } else {
        HINT.to_owned()
    };
    html! {
        div class="space-y-1" {
            (field_label(name, "Continuation summary"))
            div class="relative" {
                select id=(name) name=(name) class={(INPUT_CLASS) " " (SELECT_CLASS)}
                    aria-invalid=[invalid(name, errors)] aria-describedby=[described_by(name, true, errors)] {
                    @for value in ContinuationSummary::ALL {
                        @let disabled = needs_model && *value == ContinuationSummary::Minion;
                        option value=(value.as_str()) selected[value.as_str() == chosen] disabled[disabled] {
                            (option_label(*value, disabled))
                        }
                    }
                }
                (select_chevron())
            }
            p id={(name) "-hint"} class="text-xs text-faint" { (hint) }
            @if !minion_on && minion_stored {
                div class="rounded-lg bg-status-limited-bg px-4 py-3 text-sm text-status-limited-fg" {
                    p class="font-semibold" { (OFF_TITLE) }
                    p class="mt-1" { (OFF_BODY) }
                }
            }
            @if let Some(error) = errors.get(name).filter(|error| !error.is_empty()) {
                p id={(name) "-error"} class="text-sm text-failed" role="alert" { (error) }
            }
        }
    }
}

fn option_label(value: ContinuationSummary, disabled: bool) -> &'static str {
    match (value, disabled) {
        (ContinuationSummary::Mechanical, _) => "Mechanical (default)",
        (ContinuationSummary::Minion, true) => NEEDS_MODEL_OPTION,
        (ContinuationSummary::Minion, false) => "Minion",
    }
}

/// The strategy of the form; an empty value (a form without the field) is the default. The
/// server accepts `minion` without a minion model: the effective strategy then falls back to
/// `mechanical`.
pub(super) fn parse(errors: &mut FormErrors, value: &str) -> ContinuationSummary {
    if value.is_empty() {
        return ContinuationSummary::default();
    }
    value.parse().unwrap_or_else(|_unknown| {
        errors.add(
            "continuation_summary",
            "Choose how the continuation summary is built.",
        );
        ContinuationSummary::default()
    })
}
