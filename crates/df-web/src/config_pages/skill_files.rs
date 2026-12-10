//! The "Files" tab of the skill page (`skills`, "Files tab" and "Supporting file editor"): the
//! supporting files as a list and the editor of the selected one. Every file has its own form
//! fields `file_path_<n>`, `file_content_<n>` and `file_executable_<n>`; the Alpine component
//! `skillFiles` (`scripts/skillFiles.ts`) selects, adds and removes rows without the server and
//! switches a row between the Markdown field and the code field when its path changes.
//!
//! The file extensions that decide the editor and the checkbox are listed here once and passed to
//! the component.

use std::collections::HashMap;

use df_core::skill::SkillFile;
use maud::{Markup, html};

use crate::components::forms::INPUT_CLASS;
use crate::components::{
    ButtonKind, FormErrors, Icon, MarkdownField, Preview, action_class, icon, markdown_field,
};

/// The languages the code editor highlights, by file extension.
const LANGUAGES: [(&str, &str); 14] = [
    ("sh", "Shell"),
    ("bash", "Shell"),
    ("js", "JavaScript"),
    ("mjs", "JavaScript"),
    ("cjs", "JavaScript"),
    ("ts", "TypeScript"),
    ("py", "Python"),
    ("json", "JSON"),
    ("yaml", "YAML"),
    ("yml", "YAML"),
    ("toml", "TOML"),
    ("sql", "SQL"),
    ("rs", "Rust"),
    ("md", "Markdown"),
];

/// Files with these extensions are edited in the Markdown field.
const MARKDOWN: [&str; 2] = ["md", "markdown"];

/// Text formats, not scripts: they have no "Executable" checkbox.
const NOT_EXECUTABLE: [&str; 8] = [
    "md", "markdown", "txt", "json", "yaml", "yml", "toml", "csv",
];

/// The name of the form field that holds the path of file `index`; the key of its error.
pub(super) fn path_field(index: usize) -> String {
    format!("file_path_{index}")
}

/// `12.4 KiB`, or bytes below 1 KiB.
pub(super) fn size_label(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        let tenths = bytes * 10 / 1024;
        format!("{}.{} KiB", tenths / 10, tenths % 10)
    }
}

/// The files of a posted form, in the order of their numbers; line endings are `\n`.
pub(super) fn parse_files(raw: &HashMap<String, String>) -> Vec<SkillFile> {
    let mut numbers: Vec<usize> = raw
        .keys()
        .filter_map(|key| key.strip_prefix("file_path_")?.parse().ok())
        .collect();
    numbers.sort_unstable();
    numbers
        .into_iter()
        .map(|n| SkillFile {
            path: raw
                .get(&format!("file_path_{n}"))
                .map_or_default(|path| path.trim().to_string()),
            content: raw
                .get(&format!("file_content_{n}"))
                .map_or_default(|content| content.replace("\r\n", "\n")),
            executable: raw.contains_key(&format!("file_executable_{n}")),
        })
        .collect()
}

/// The tab: the list on the left (260 px), the editor of the selected file on the right. On a
/// phone the list stacks above the editor. `selected` is the number of the file shown first.
pub(super) fn files_tab(
    files: &[SkillFile],
    errors: &FormErrors,
    selected: Option<usize>,
    read_only: bool,
) -> Markup {
    // The numbers are strings: the rows of the browser's own `add()` take their number from a
    // template.
    let config = serde_json::json!({
        "selected": selected.map(|i| i.to_string()),
        "next": files.len(),
        "notExecutable": NOT_EXECUTABLE,
        "markdown": MARKDOWN,
        "languages": LANGUAGES.iter().copied().collect::<std::collections::BTreeMap<_, _>>(),
    });
    html! {
        div data-skill-files x-data={"skillFiles(" (config) ")"} "x-on:input"="contentChanged($event)" class="grid gap-4 md:grid-cols-[260px_1fr]" {
            div class="space-y-2" {
                ul data-file-list class="space-y-0.5" {
                    @for (index, file) in files.iter().enumerate() {
                        (list_button(&index.to_string(), file, errors.get(&path_field(index)).is_some()))
                    }
                }
                p data-file-empty class="text-sm text-muted" hidden[!files.is_empty()] { "No supporting files." }
                @if !read_only {
                    button type="button" "x-on:click"="add()" class=(action_class(ButtonKind::Secondary)) {
                        (icon(Icon::Plus)) "Add"
                    }
                }
            }
            div data-file-rows class="min-w-0" {
                @for (index, file) in files.iter().enumerate() {
                    (row(&index.to_string(), file, errors, Some(index) == selected, read_only))
                }
            }
            @if !read_only {
                template data-file-button-template { (list_button("__N__", &SkillFile::default(), false)) }
                template data-file-row-template { (row("__N__", &SkillFile::default(), &FormErrors::default(), false, false)) }
            }
        }
    }
}

/// The lowercase extension of the last component of `path`.
fn extension_of(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or_default();
    name.rsplit_once('.')
        .map_or_default(|(_, extension)| extension.to_lowercase())
}

fn hides_executable(path: &str) -> bool {
    NOT_EXECUTABLE.contains(&extension_of(path).as_str())
}

fn is_markdown(path: &str) -> bool {
    MARKDOWN.contains(&extension_of(path).as_str())
}

/// The line under the editor: the size and what the editor does with the file.
fn hint(file: &SkillFile) -> String {
    let language = LANGUAGES
        .iter()
        .find(|(extension, _)| *extension == extension_of(&file.path))
        .map(|(_, name)| *name);
    let what = if is_markdown(&file.path) {
        "Markdown.".to_string()
    } else {
        language.map_or_else(
            || "Plain text.".to_string(),
            |name| format!("{name}, from the file extension."),
        )
    };
    format!("{} · {what}", size_label(file.content.len()))
}

fn list_button(index: &str, file: &SkillFile, error: bool) -> Markup {
    html! {
        li data-file-button=(index) {
            button type="button" "x-on:click"={"select(" (serde_json::Value::from(index)) ")"}
                ":class"={"selected === " (serde_json::Value::from(index)) " ? 'bg-sunk' : ''"}
                class={"flex min-h-11 w-full items-center gap-2 rounded-lg px-3 text-left font-mono text-sm hover:bg-sunk lg:min-h-9 " @if error { "text-failed" }} {
                span data-path-label class="min-w-0 flex-1 truncate" { (file.path) }
                span data-executable-tag class="text-xs text-faint" hidden[!file.executable] { "executable" }
            }
        }
    }
}

/// The editor of one file. The row holds the Markdown field and the code field of its content and
/// shows the one that fits the path; the component swaps them when the path changes and copies
/// the text of the Markdown field into the code field, which is the one that is submitted
/// (`file_content_<n>`).
fn row(index: &str, file: &SkillFile, errors: &FormErrors, open: bool, read_only: bool) -> Markup {
    let path_name = format!("file_path_{index}");
    let content_name = format!("file_content_{index}");
    let markdown_id = format!("file-markdown-{index}");
    let markdown = is_markdown(&file.path);
    html! {
        div data-file-row=(index) role="group" aria-label="Supporting file" class="space-y-4"
            "x-show"={"selected === " (serde_json::Value::from(index))} x-cloak[!open] {
            div class="space-y-1" {
                label for=(path_name) class="text-sm font-medium" { "Path" }
                input id=(path_name) name=(path_name) type="text" value=(file.path) readonly[read_only]
                    class={(INPUT_CLASS) " font-mono"} autocomplete="off" spellcheck="false"
                    "x-on:input"={"pathChanged(" (serde_json::Value::from(index)) ")"}
                    aria-invalid=[errors.get(&path_name).map(|_| "true")]
                    aria-describedby={(path_name) "-hint " (path_name) "-error"};
                p id={(path_name) "-hint"} class="text-xs text-faint" { "Relative to the skill directory, for example scripts/collect.sh." }
                @if let Some(error) = errors.get(&path_name).filter(|error| !error.is_empty()) {
                    p id={(path_name) "-error"} class="text-sm text-failed" role="alert" { (error) }
                }
            }
            div data-executable-field data-no-executable[hides_executable(&file.path)] hidden[hides_executable(&file.path)] class="space-y-1" {
                label class="inline-flex min-h-11 items-center gap-2 text-sm font-medium lg:min-h-9" {
                    input type="checkbox" name={"file_executable_" (index)} checked[file.executable] disabled[read_only]
                        "x-on:change"={"executableChanged(" (serde_json::Value::from(index)) ")"};
                    "Executable"
                }
                p class="text-xs text-faint" { "The agent can run it, for example a script." }
            }
            div data-markdown-field hidden[!markdown] {
                (markdown_field(
                    &MarkdownField {
                        label: "Content",
                        name: &markdown_id,
                        submit_name: None,
                        value: &file.content,
                        hint: None,
                        rows: 12,
                        preview: Preview::Split,
                        label_hidden: false,
                    },
                    &FormErrors::default(),
                ))
            }
            div data-code-field-box class="space-y-1" hidden[markdown] {
                label for=(content_name) class="text-sm font-medium" { "Content" }
                textarea id=(content_name) name=(content_name) rows="12" readonly[read_only]
                    data-code-field class={(INPUT_CLASS) " font-mono text-sm"}
                    spellcheck="false" { (file.content) }
            }
            p data-file-hint class="text-xs text-faint" { (hint(file)) }
            @if !read_only {
                button type="button" "x-on:click"={"remove(" (serde_json::Value::from(index)) ")"} class=(action_class(ButtonKind::Secondary)) {
                    (icon(Icon::Trash)) "Remove"
                }
            }
        }
    }
}
