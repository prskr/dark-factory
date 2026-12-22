//! The composer of the task workspace: the form that creates a task, with the project and
//! persona pickers, the linked issue and the existing branch. Handlers live in the parent
//! module; `scripts/composer.ts` remembers the last choice in the browser.

use maud::{Markup, html};

use crate::components::forms::{SELECT_CLASS, select_chevron};
use crate::components::{
    DialogStyle, FormErrors, ICON_BUTTON_CLASS, Icon, ROUND_ACTION_CLASS, ROUND_TOGGLE_CLASS,
    dialog_close, dialog_with, field_error, form_error, icon, round_toggle_state,
};

const CHIP_SELECT: &str =
    "min-h-11 rounded-control border border-border bg-panel px-3 text-sm text-muted lg:min-h-8";
/// The persona picker of the composer sits in the card without a border of its own.
const PERSONA_SELECT: &str =
    "min-h-11 rounded-full bg-transparent px-3 text-sm text-text lg:min-h-8";

/// Values of the composer form.
#[derive(Debug, Default, Clone, serde::Deserialize)]
#[serde(default)]
pub(crate) struct TaskForm {
    pub description: String,
    pub project: String,
    pub persona: String,
    pub issue_number: String,
    /// An existing branch to work on instead of a new `factory/task/<KEY>` branch.
    pub branch: String,
}

/// Projects and personas to choose from, as `(id, label)`.
pub(crate) struct Choices {
    pub projects: Vec<(String, String)>,
    pub personas: Vec<(String, String)>,
}

/// The composer form. The first project/persona of the lists apply unless the values or the
/// browser's last choice say otherwise (`scripts/composer.ts`).
pub(super) fn composer_form(values: &TaskForm, errors: &FormErrors, choices: &Choices) -> Markup {
    let project = if values.project.is_empty() {
        choices
            .projects
            .first()
            .map_or_default(|(id, _)| id.as_str())
    } else {
        values.project.as_str()
    };
    let persona = if values.persona.is_empty() {
        choices
            .personas
            .first()
            .map_or_default(|(id, _)| id.as_str())
    } else {
        values.persona.as_str()
    };
    html! {
        form id="composer-form" class="space-y-2" hx-post="/tasks" hx-target="this" hx-swap="outerHTML"
            x-data={"composer(" (composer_args(values)) ")"}
            "x-on:submit"="remember()"
            "x-on:keydown.ctrl.enter.prevent"="$el.requestSubmit()" "x-on:keydown.meta.enter.prevent"="$el.requestSubmit()" {
            (form_error(errors))
            div class="flex flex-wrap items-center gap-2 px-1" {
                (choice_select(CHIP_SELECT, "Project", "project", &choices.projects, project, !values.project.is_empty(), errors))
                span x-show="issue" x-cloak class="inline-flex items-center gap-1 rounded-control bg-accent-soft pl-3 text-xs text-accent-strong" {
                    "Issue " span class="font-mono" { "#" span x-text="issue" {} }
                    button type="button" aria-label="Remove linked issue" "x-on:click"="issue = ''" class=(ICON_BUTTON_CLASS) { (icon(Icon::Close)) }
                }
                span x-show="branch" x-cloak class="inline-flex items-center gap-1 rounded-control bg-accent-soft pl-3 text-xs text-accent-strong" {
                    (icon(Icon::Git)) "Branch " span class="font-mono" x-text="branch" {}
                    button type="button" aria-label="Remove existing branch" "x-on:click"="branch = ''" class=(ICON_BUTTON_CLASS) { (icon(Icon::Close)) }
                }
                div class="ml-auto" { (dialog_close()) }
            }
            div class="relative rounded-2xl border border-border bg-panel p-3 shadow-lg focus-within:border-border-strong"
                "x-on:click.outside"="linking = false"
                "x-on:keydown.escape"="if (linking) { $event.preventDefault(); $event.stopPropagation(); linking = false }" {
                label for="description" class="sr-only" { "Description" }
                textarea id="description" name="description" rows="5" placeholder="What should the agent do?"
                    class="w-full resize-none bg-transparent text-base text-text placeholder:text-faint focus-visible:outline-none" autofocus { (values.description) }
                (field_error(errors.get("description")))
                // The branch error stays visible with the popover closed.
                (field_error(errors.get("branch")))
                // The options: a popover below the card (inline on phones, where the sheet
                // leaves no room below it) with the linked issue, then the existing branch. The
                // field names are `issue_number` and `branch`.
                div x-show="linking" x-cloak role="group" aria-label="Linked issue and branch"
                    class="absolute top-[calc(100%-8px)] left-3 z-10 w-[280px] rounded-xl border border-border bg-panel p-3 shadow-lg max-md:static max-md:mt-2 max-md:w-full" {
                    label for="issue_number" class="text-meta font-medium text-muted" { "Linked issue" }
                    div class="mt-1.5 flex min-h-10 items-center overflow-hidden rounded-control border border-border-strong focus-within:ring-1 focus-within:ring-border-strong" {
                        span aria-hidden="true" class="pr-1 pl-3 font-mono text-faint" { "#" }
                        input id="issue_number" name="issue_number" type="text" inputmode="numeric" x-model="issue"
                            class="min-w-0 flex-1 bg-transparent py-2 pr-3 font-mono text-sm text-text focus-visible:outline-none";
                    }
                    p class="mt-1.5 text-xs text-faint" {
                        "An existing issue in "
                        span x-text="($refs.project.options[$refs.project.selectedIndex]?.text ?? '').split(' - ').slice(1).join(' - ')" { (project_name(choices, project)) }
                        "'s tracker that this task works on."
                    }
                    (field_error(errors.get("issue_number")))
                    label for="branch" class="mt-3 block text-meta font-medium text-muted" { "Existing branch" }
                    input id="branch" name="branch" type="text" x-model="branch" spellcheck="false" autocomplete="off"
                        class="mt-1.5 min-h-10 w-full rounded-control border border-border-strong bg-transparent px-3 py-2 font-mono text-sm text-text focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-border-strong";
                    p class="mt-1.5 text-xs text-faint" {
                        "Work on this branch instead of a new factory/task branch. An open pull request from it is attached."
                    }
                }
                div class="mt-2 flex items-center gap-2" {
                    button type="button" "x-on:click"="linking = !linking" ":aria-expanded"="linking"
                        ":class"=(round_toggle_state("linking"))
                        aria-label="Task options" title="Task options"
                        class=(ROUND_TOGGLE_CLASS) { (icon(Icon::Plus)) }
                    div class="ml-auto" { (choice_select(PERSONA_SELECT, "Assignee", "persona", &choices.personas, persona, !values.persona.is_empty(), errors)) }
                    button type="submit" aria-label="Create task" title="Create task"
                        class=(ROUND_ACTION_CLASS) { (icon(Icon::ArrowUp)) }
                }
            }
        }
    }
}

/// The argument of `composer(...)` in `x-data`: the linked issue (digits only) and the existing
/// branch of the form.
fn composer_args(values: &TaskForm) -> String {
    let issue: String = values
        .issue_number
        .trim()
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    serde_json::json!({ "issue": issue, "branch": values.branch.trim() }).to_string()
}

/// The composer as a dialog without frame (bottom sheet on phones), or a hint when nothing can
/// be chosen yet.
pub(super) fn composer_dialog(values: &TaskForm, errors: &FormErrors, choices: &Choices) -> Markup {
    if choices.projects.is_empty() || choices.personas.is_empty() {
        let body = html! {
            div class="rounded-2xl border border-border bg-panel p-4 shadow-lg" {
                div class="flex justify-end" { (dialog_close()) }
                p class="py-2 text-sm text-muted" { "Create a project and a persona first." }
            }
        };
        return dialog_with("composer", "New task", DialogStyle::Bare, body);
    }
    dialog_with(
        "composer",
        "New task",
        DialogStyle::Bare,
        composer_form(values, errors, choices),
    )
}

/// The name of the project with this id, from the `KEY - Name` labels of the choices.
fn project_name<'a>(choices: &'a Choices, id: &str) -> &'a str {
    choices
        .projects
        .iter()
        .find(|(value, _)| value == id)
        .and_then(|(_, label)| label.split_once(" - "))
        .map_or("this project", |(_, name)| name)
}

fn choice_select(
    class: &str,
    label: &str,
    name: &str,
    options: &[(String, String)],
    selected: &str,
    explicit: bool,
    errors: &FormErrors,
) -> Markup {
    html! {
        div {
            label for=(name) class="sr-only" { (label) }
            // An explicit choice (query or submitted form) wins over the browser's last choice.
            div class="relative" {
                select id=(name) name=(name) x-ref=(name) data-explicit=[explicit.then_some("true")] class={(class) " " (SELECT_CLASS)} {
                    @for (value, text) in options { option value=(value) selected[value == selected] { (text) } }
                }
                (select_chevron())
            }
            (field_error(errors.get(name)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composer_remembers_the_issue_and_names_every_control() {
        let choices = Choices {
            projects: vec![("p1".into(), "DF - Dark Factory".into())],
            personas: vec![("u1".into(), "Linus".into())],
        };
        let values = TaskForm {
            issue_number: "7".into(),
            ..TaskForm::default()
        };
        let html = composer_form(&values, &FormErrors::default(), &choices).into_string();
        assert!(html.contains("&quot;issue&quot;:&quot;7&quot;"), "{html}");
        for name in [
            "Project",
            "Description",
            "Assignee",
            "Linked issue",
            "Remove linked issue",
        ] {
            assert!(html.contains(name), "{name}");
        }
        assert!(
            html.contains("x-on:keydown.ctrl.enter.prevent")
                && html.contains("x-on:keydown.meta.enter.prevent")
        );
        assert!(
            html.contains(&format!("class=\"{ROUND_ACTION_CLASS}\"")),
            "{html}"
        );
    }

    #[test]
    fn composer_without_projects_says_what_to_do() {
        let none = Choices {
            projects: vec![],
            personas: vec![],
        };
        let html =
            composer_dialog(&TaskForm::default(), &FormErrors::default(), &none).into_string();
        assert!(html.contains("Create a project and a persona first."));
        assert!(!html.contains("<form id=\"composer-form\""));
    }

    #[test]
    fn composer_keeps_the_branch_as_a_json_string_and_shows_the_error_outside_the_popover() {
        let choices = Choices {
            projects: vec![("p1".into(), "DF - Dark Factory".into())],
            personas: vec![("u1".into(), "Linus".into())],
        };
        let values = TaskForm {
            branch: " renovate/\"x\" ".into(),
            ..TaskForm::default()
        };
        let mut errors = FormErrors::default();
        errors.add("branch", "renovate/x is held by DF-13.");

        let html = composer_form(&values, &errors, &choices).into_string();

        assert!(
            html.contains("&quot;branch&quot;:&quot;renovate/\\&quot;x\\&quot;&quot;"),
            "{html}"
        );
        assert!(
            html.contains("aria-label=\"Remove existing branch\""),
            "{html}"
        );
        let error = html.find("renovate/x is held by DF-13.").unwrap();
        assert!(
            error < html.find("aria-label=\"Linked issue and branch\"").unwrap(),
            "{html}"
        );
    }
}
