//! The "New routine" / "Edit routine" form and the live preview of the next firing.

use axum::extract::{RawQuery, State};
use axum::response::{IntoResponse, Response};
use df_core::schedule::{Schedule, timezone_names};
use df_db::routines::Routine;
use jiff::Timestamp;
use maud::{Markup, html};

use super::{Choices, RoutineForm, now};
use crate::WebState;
use crate::components::forms::{INPUT_CLASS, described_by, field, invalid};
use crate::components::{FormErrors, form_error, readonly_field, select_field, text_field};
use crate::config_pages::{form_footer, form_grid, full_row};
use crate::htmx::Region;

const SCHEDULE_PLACEHOLDER: &str = "0 2 * * *";
/// One request queue for the previews of both inputs, so the latest values win. It is the
/// schedule input, not the form: the form's own queue would drop or abort its submission.
const PREVIEW_SYNC: &str = "#schedule:replace";

/// The form of a new routine (`routine` is `None`) or of `routine`. On an edit the project is
/// shown and cannot change.
pub(super) fn form(
    routine: Option<&Routine>,
    values: &RoutineForm,
    errors: &FormErrors,
    choices: &Choices,
    now: Timestamp,
) -> Markup {
    let action = routine.map_or_else(|| "/routines".to_owned(), |r| format!("/routines/{}", r.id));
    let projects: Vec<(String, String)> = choices
        .projects
        .iter()
        .map(|p| (p.id.to_string(), format!("{} · {}", p.key, p.name)))
        .collect();
    let personas: Vec<(String, String)> = choices
        .personas
        .iter()
        .map(|p| (p.id.to_string(), p.display_name.clone()))
        .collect();
    html! {
        form id=(Region::Form.id()) class="space-y-4" hx-post=(action) hx-target=(Region::Form.selector()) hx-swap="outerHTML" {
            input type="hidden" name="filter" value=(values.filter);
            (form_error(errors))
            (form_grid(html! {
                @if let Some(routine) = routine {
                    (readonly_field("Project", "project", routine.project_key.as_ref(), errors, None))
                } @else {
                    (select_field("Project", "project_id", &projects, &values.project_id, Some("Choose…"), errors))
                }
                (select_field("Persona", "persona_id", &personas, &values.persona_id, Some("Choose…"), errors))
                (full_row(text_field("Name", "name", &values.name, errors, None)))
                (full_row(prompt_field(&values.prompt, errors)))
                (schedule_field(&values.schedule, errors))
                (timezone_field(&values.timezone, errors))
                (full_row(next_firing(&values.schedule, &values.timezone, now)))
                (full_row(enabled_field(values.enabled())))
            }))
            (form_footer(if routine.is_some() { "Save" } else { "Create routine" }))
        }
    }
}

fn prompt_field(value: &str, errors: &FormErrors) -> Markup {
    field(
        "Prompt",
        "prompt",
        errors,
        Some("The description of every task this routine creates."),
        html! {
            textarea id="prompt" name="prompt" rows="5" class=(INPUT_CLASS)
                aria-invalid=[invalid("prompt", errors)] aria-describedby=[described_by("prompt", true, errors)] { (value) }
        },
    )
}

fn schedule_field(value: &str, errors: &FormErrors) -> Markup {
    field(
        "Schedule",
        "schedule",
        errors,
        Some("Five fields: minute, hour, day of month, month, day of week."),
        html! {
            input id="schedule" name="schedule" type="text" value=(value) placeholder=(SCHEDULE_PLACEHOLDER)
                class={(INPUT_CLASS) " font-mono"} autocomplete="off" autocapitalize="none" spellcheck="false"
                hx-get="/routines/preview" hx-trigger="keyup changed delay:300ms, input changed delay:300ms, change"
                hx-include="[name=schedule],[name=timezone]" hx-target="#next-firing" hx-swap="outerHTML" hx-sync=(PREVIEW_SYNC)
                aria-invalid=[invalid("schedule", errors)] aria-describedby=[described_by("schedule", true, errors)];
        },
    )
}

fn timezone_field(value: &str, errors: &FormErrors) -> Markup {
    field(
        "Timezone",
        "timezone",
        errors,
        Some("IANA time zone, for example UTC or America/New_York."),
        html! {
            input id="timezone" name="timezone" type="text" value=(value) list="timezones" class=(INPUT_CLASS)
                autocomplete="off" autocapitalize="none" spellcheck="false"
                hx-get="/routines/preview" hx-trigger="keyup changed delay:300ms, input changed delay:300ms, change"
                hx-include="[name=schedule],[name=timezone]" hx-target="#next-firing" hx-swap="outerHTML" hx-sync=(PREVIEW_SYNC)
                aria-invalid=[invalid("timezone", errors)] aria-describedby=[described_by("timezone", true, errors)];
            datalist id="timezones" {
                @for name in timezone_names() { option value=(name) {} }
            }
        },
    )
}

fn enabled_field(on: bool) -> Markup {
    html! {
        label class="inline-flex min-h-11 cursor-pointer items-center gap-2 text-sm font-medium" for="enabled" {
            input id="enabled" name="enabled" type="checkbox" value="on" checked[on]
                aria-describedby="enabled-hint" class="size-4 accent-accent-strong";
            "Enabled"
        }
        p id="enabled-hint" class="text-xs text-faint" { "A disabled routine doesn't fire on its schedule. Run now still works." }
    }
}

/// The next time `schedule` fires after `now`, like "Wed, Nov 4, 2026, 02:00 (Europe/Berlin)".
fn next_firing_text(schedule: &str, timezone: &str, now: Timestamp) -> Result<String, String> {
    let parsed = Schedule::parse(schedule.trim(), timezone.trim()).map_err(|e| e.to_string())?;
    let next = parsed
        .next_after(now)
        .ok_or_else(|| "This schedule never fires.".to_owned())?;
    Ok(format!(
        "{} ({})",
        parsed.in_zone(next).strftime("%a, %b %-d, %Y, %H:%M"),
        timezone.trim()
    ))
}

/// The read-only "Next firing" box: the time while the schedule and timezone are valid, "—" and
/// the reason otherwise. `#next-firing` is what the schedule and timezone inputs swap.
pub(super) fn next_firing(schedule: &str, timezone: &str, now: Timestamp) -> Markup {
    // An empty schedule is not an error yet: the form was just opened.
    let outcome = if schedule.trim().is_empty() {
        Err(String::new())
    } else {
        next_firing_text(schedule, timezone, now)
    };
    let (value, problem) = match &outcome {
        Ok(text) => (text.as_str(), ""),
        Err(problem) => ("—", problem.as_str()),
    };
    html! {
        div id="next-firing" class="space-y-1" aria-live="polite" {
            (readonly_field("Next firing", "next_firing", value, &FormErrors::default(), None))
            @if !problem.is_empty() { p class="text-sm text-failed" { (problem) } }
        }
    }
}

/// `GET /routines/preview?schedule=..&timezone=..`: the "Next firing" box for what is typed. The
/// query is read leniently because htmx sends the field it fires from twice.
pub(super) async fn preview_fragment(
    State(state): State<WebState>,
    RawQuery(query): RawQuery,
) -> Response {
    let value = |name: &str| {
        url::form_urlencoded::parse(query.as_deref().unwrap_or_default().as_bytes())
            .find(|(key, _)| key == name)
            .map_or_default(|(_, v)| v.into_owned())
    };
    next_firing(&value("schedule"), &value("timezone"), now(&state)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_firing_is_the_full_date_and_time_in_the_timezone_of_the_routine() {
        let now: Timestamp = "2026-11-03T10:00:00Z".parse().unwrap();

        let html = next_firing("0 2 * * *", "Europe/Berlin", now).into_string();

        assert!(
            html.contains("value=\"Wed, Nov 4, 2026, 02:00 (Europe/Berlin)\""),
            "{html}"
        );
    }
}
