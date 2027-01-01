//! `cargo xtask check-class-assertions`: the test code of `crates/df-web` does not assert
//! Tailwind classes.
//!
//! A test that compares markup against a class name breaks when only the styling changes, though
//! the behavior is unchanged. `CODING_STANDARDS.md` ("Tests") allows a class assertion only where
//! the class is the contract. This scan finds words shaped like a Tailwind class in the test code
//! of `crates/df-web`: a variant prefix (`md:w-80`, `hover:underline`, `max-md:hidden`) or a
//! utility with a value (`w-80`, `text-xs`, `overflow-y-auto`, `bg-panel`).
//!
//! A simple text scan, and false alarms are worse than misses. It does not find:
//! - bare one-word utilities (`hidden`, `flex`, `block`, `uppercase`, `truncate`),
//! - classes built at runtime (`format!("w-{n}")`) or split across literals,
//! - class words in block comments (`/* ... */`); lines that start with `//` are skipped,
//! - in a file that mixes production and test code, the region from an inline
//!   `#[cfg(test)] mod ... {` to the end of the file is scanned, including any production code
//!   declared after the test module,
//! - short numeric utilities can match identifiers that are not classes (`p-1`).
//!
//! Files whose subject is the class itself stay allowed by name, with a reason ([`ALLOWED_FILES`],
//! [`ALLOWED_FUNCTIONS`]). Every other file with findings today is on [`BASELINE`] with its
//! current count: a higher count fails, a lower count passes with a hint to lower the listed
//! number, and a file that is not on the list fails.
//!
//! Instead of a class assertion, find the element by what identifies it (id, `data-*` attribute,
//! role with its accessible name) with the parsed-HTML helper of
//! `crates/df-web/src/testkit/html.rs`, or test script behavior in a browser test.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;

use crate::common;

/// Files whose subject is the class itself, with the reason they stay allowed.
const ALLOWED_FILES: &[(&str, &str)] = &[
    (
        "src/components/select_guard.rs",
        "guard whose subject is the shared select chevron classes",
    ),
    (
        "src/testkit/classes.rs",
        "guard whose subject is the class allowlist itself",
    ),
];

/// Test functions whose subject is a design token class, with the reason they stay allowed.
const ALLOWED_FUNCTIONS: &[(&str, &str)] = &[
    (
        "stylesheet_covers_the_classes_the_pages_use",
        "guard whose subject is the classes the pages use",
    ),
    (
        "stylesheet_contains_only_classes_from_the_sources",
        "guard whose subject is the classes of the stylesheet",
    ),
    (
        "stylesheet_defines_the_tokens_for_both_themes",
        "design token test: the token utilities are the contract",
    ),
    (
        "type_and_radius_tokens_keep_the_values_of_the_arbitrary_ones_they_replace",
        "design token test: the token utilities are the contract",
    ),
];

/// Current number of class findings per file. A higher count fails, a lower one prints a hint to
/// lower the listed number, and a file with findings that is not listed fails.
const BASELINE: &[(&str, usize)] = &[
    // Calibrated with `cargo xtask check-class-assertions` on 2026-12-30.
    ("crates/df-web/src/artifacts/tests.rs", 15),
    ("crates/df-web/src/chat_pages/archive.rs", 1),
    ("crates/df-web/src/chat_pages/tests/archive.rs", 24),
    ("crates/df-web/src/chat_pages/tests/details.rs", 3),
    ("crates/df-web/src/chat_pages/tests/head.rs", 3),
    ("crates/df-web/src/chat_pages/tests/list.rs", 2),
    ("crates/df-web/src/chat_pages/tests/phone.rs", 26),
    ("crates/df-web/src/components/actions.rs", 27),
    ("crates/df-web/src/components/badges.rs", 20),
    ("crates/df-web/src/components/detail_head.rs", 1),
    ("crates/df-web/src/components/dialog.rs", 5),
    ("crates/df-web/src/components/forms.rs", 40),
    ("crates/df-web/src/components/host_icon.rs", 4),
    ("crates/df-web/src/components/icons.rs", 2),
    ("crates/df-web/src/components/lists.rs", 15),
    ("crates/df-web/src/components/mod.rs", 2),
    ("crates/df-web/src/components/overlay.rs", 21),
    ("crates/df-web/src/components/persona_avatar.rs", 1),
    ("crates/df-web/src/components/shell.rs", 37),
    ("crates/df-web/src/components/table.rs", 40),
    ("crates/df-web/src/components/tabs.rs", 21),
    ("crates/df-web/src/components/task_row.rs", 22),
    ("crates/df-web/src/components/transcript.rs", 26),
    ("crates/df-web/src/config_pages/mcp_servers/tests.rs", 8),
    ("crates/df-web/src/config_pages/mcp_servers/tests/oauth.rs", 1),
    ("crates/df-web/src/config_pages/memory_tab/tests.rs", 13),
    ("crates/df-web/src/config_pages/providers/tests/lifecycle.rs", 2),
    ("crates/df-web/src/config_pages/providers/tests/models.rs", 7),
    ("crates/df-web/src/config_pages/providers/tests/page.rs", 25),
    ("crates/df-web/src/config_pages/providers/tests/scheme.rs", 1),
    ("crates/df-web/src/config_pages/push_policy/tests.rs", 3),
    ("crates/df-web/src/config_pages/tests/branches.rs", 1),
    ("crates/df-web/src/config_pages/tests/credential_kinds.rs", 2),
    ("crates/df-web/src/config_pages/tests/forms.rs", 3),
    ("crates/df-web/src/config_pages/tests/integrations_tab.rs", 4),
    ("crates/df-web/src/config_pages/tests/lists.rs", 58),
    ("crates/df-web/src/config_pages/tests/oauth_credentials.rs", 5),
    ("crates/df-web/src/config_pages/tests/owned_credentials.rs", 1),
    ("crates/df-web/src/config_pages/tests/persona_page.rs", 2),
    ("crates/df-web/src/config_pages/tests/personas.rs", 12),
    ("crates/df-web/src/config_pages/tests/project_page.rs", 5),
    ("crates/df-web/src/config_pages/tests/projects.rs", 8),
    ("crates/df-web/src/config_pages/tests/routines.rs", 21),
    ("crates/df-web/src/config_pages/tests/signing_key.rs", 5),
    ("crates/df-web/src/config_pages/tests/skills.rs", 6),
    ("crates/df-web/src/config_pages/tests/webhook_wake.rs", 3),
    ("crates/df-web/src/egress/log/allow.rs", 5),
    ("crates/df-web/src/egress/log/filter.rs", 3),
    ("crates/df-web/src/egress/log/graph.rs", 18),
    ("crates/df-web/src/egress/log/page.rs", 24),
    ("crates/df-web/src/egress/log/rows.rs", 6),
    ("crates/df-web/src/egress/tests/deny_rules.rs", 2),
    ("crates/df-web/src/egress/tests/header.rs", 1),
    ("crates/df-web/src/egress/tests/log.rs", 7),
    ("crates/df-web/src/egress/tests/paging.rs", 6),
    ("crates/df-web/src/egress/tests/rules.rs", 4),
    ("crates/df-web/src/image_builds/log.rs", 2),
    ("crates/df-web/src/image_builds/tests.rs", 5),
    ("crates/df-web/src/layout.rs", 20),
    ("crates/df-web/src/minion_pages/tests.rs", 13),
    ("crates/df-web/src/requests/tests.rs", 6),
    ("crates/df-web/src/requests/tests/deny_always.rs", 1),
    ("crates/df-web/src/requests/tests/question.rs", 4),
    ("crates/df-web/src/sse/tests.rs", 1),
    ("crates/df-web/src/task_export/conversation.rs", 1),
    ("crates/df-web/src/task_pages/tests/create.rs", 29),
    ("crates/df-web/src/task_pages/tests/dependencies.rs", 4),
    ("crates/df-web/src/task_pages/tests/detail.rs", 31),
    ("crates/df-web/src/task_pages/tests/existing_branch.rs", 2),
    ("crates/df-web/src/task_pages/tests/layout.rs", 8),
    ("crates/df-web/src/task_pages/tests/list.rs", 26),
    ("crates/df-web/src/task_pages/tests/markers.rs", 3),
    ("crates/df-web/src/task_pages/tests/messages.rs", 9),
    ("crates/df-web/src/task_pages/tests/read_only.rs", 3),
    ("crates/df-web/src/task_pages/tests/reset_workspace.rs", 3),
    ("crates/df-web/src/task_pages/tests/resume.rs", 1),
    ("crates/df-web/src/task_pages/tests/sidecars.rs", 8),
    ("crates/df-web/src/task_pages/tests/stop_cancel.rs", 1),
    ("crates/df-web/src/task_pages/tests/subtasks.rs", 2),
    ("crates/df-web/src/task_pages/tests/tree.rs", 3),
    ("crates/df-web/src/task_pages/view/tests.rs", 28),
    ("crates/df-web/src/testkit.rs", 1),
    ("crates/df-web/src/transcript/tests.rs", 5),
    ("crates/df-web/src/transcript/tests/groups.rs", 2),
    ("crates/df-web/src/transcript/tests/interrupted.rs", 3),
    ("crates/df-web/src/transcript/tests/webhook_rows.rs", 1),
];

/// Variant prefixes before a `:` that mark a Tailwind class (`md:w-80`, `hover:underline`).
const VARIANTS: &[&str] = &[
    "sm",
    "md",
    "lg",
    "xl",
    "2xl",
    "max-sm",
    "max-md",
    "max-lg",
    "max-xl",
    "max-2xl",
    "hover",
    "focus",
    "focus-within",
    "focus-visible",
    "active",
    "visited",
    "target",
    "first",
    "last",
    "only",
    "odd",
    "even",
    "disabled",
    "enabled",
    "checked",
    "required",
    "valid",
    "invalid",
    "dark",
    "open",
    "before",
    "after",
    "marker",
    "selection",
    "file",
    "backdrop",
    "placeholder",
    "motion-safe",
    "motion-reduce",
    "portrait",
    "landscape",
    "print",
    "rtl",
    "ltr",
];

/// Utility prefixes before a `-` that mark a Tailwind class (`w-80`, `overflow-y-auto`).
const UTILITIES: &[&str] = &[
    "w",
    "h",
    "min-w",
    "min-h",
    "max-w",
    "max-h",
    "size",
    "p",
    "px",
    "py",
    "pt",
    "pb",
    "ps",
    "pe",
    "pl",
    "pr",
    "m",
    "mx",
    "my",
    "mt",
    "mb",
    "ms",
    "me",
    "ml",
    "mr",
    "gap",
    "gap-x",
    "gap-y",
    "space-x",
    "space-y",
    "text",
    "bg",
    "border",
    "border-x",
    "border-y",
    "border-t",
    "border-b",
    "border-s",
    "border-e",
    "border-l",
    "border-r",
    "rounded",
    "rounded-t",
    "rounded-b",
    "rounded-l",
    "rounded-r",
    "rounded-s",
    "rounded-e",
    "shadow",
    "opacity",
    "z",
    "font",
    "tracking",
    "leading",
    "items",
    "justify",
    "content",
    "self",
    "place",
    "flex",
    "grid",
    "grid-cols",
    "grid-rows",
    "grid-flow",
    "auto-cols",
    "auto-rows",
    "col",
    "col-span",
    "col-start",
    "col-end",
    "row",
    "row-span",
    "row-start",
    "row-end",
    "order",
    "grow",
    "shrink",
    "basis",
    "overflow",
    "overflow-x",
    "overflow-y",
    "overscroll",
    "overscroll-x",
    "overscroll-y",
    "whitespace",
    "break",
    "divide",
    "divide-x",
    "divide-y",
    "outline",
    "ring",
    "ring-offset",
    "fill",
    "stroke",
    "accent",
    "caret",
    "placeholder",
    "from",
    "via",
    "to",
    "scroll",
    "snap",
    "touch",
    "will-change",
    "contain",
    "isolate",
    "mix-blend",
    "bg-blend",
    "object",
    "aspect",
    "columns",
    "box",
    "float",
    "clear",
    "inset",
    "inset-x",
    "inset-y",
    "top",
    "right",
    "bottom",
    "left",
    "start",
    "end",
    "sr",
    "not-sr",
    "normal",
    "tabular",
    "pointer-events",
    "decoration",
    "list",
    "appearance",
    "cursor",
    "select",
    "resize",
    "transition",
    "duration",
    "ease",
    "delay",
    "animate",
    "blur",
    "brightness",
    "contrast",
    "grayscale",
    "hue-rotate",
    "invert",
    "saturate",
    "sepia",
    "backdrop",
    "backdrop-blur",
    "scale",
    "scale-x",
    "scale-y",
    "rotate",
    "translate",
    "translate-x",
    "translate-y",
    "skew",
    "skew-x",
    "skew-y",
    "origin",
];

/// Words a utility value can be made of (`text-xs`, `bg-panel`, `pointer-events-none`,
/// `text-accent-strong`). Kept tight: a common English word or a CSS property part here
/// (`in`, `wrap`, `color`, `shadow`, `row`, …) would flag prose or stylesheet text.
const VALUE_WORDS: &[&str] = &[
    "auto",
    "full",
    "none",
    "hidden",
    "center",
    "between",
    "around",
    "evenly",
    "stretch",
    "start",
    "end",
    "left",
    "right",
    "top",
    "bottom",
    "both",
    "xs",
    "sm",
    "md",
    "lg",
    "xl",
    "2xl",
    "3xl",
    "4xl",
    "5xl",
    "6xl",
    "7xl",
    "8xl",
    "9xl",
    "wide",
    "tighter",
    "tight",
    "medium",
    "semibold",
    "bold",
    "extrabold",
    "black",
    "thin",
    "extralight",
    "light",
    "normal",
    "panel",
    "faint",
    "muted",
    "border",
    "control",
    "accent",
    "strong",
    "danger",
    "warning",
    "success",
    "info",
    "surface",
    "raised",
    "overlay",
    "app",
    "text",
    "x",
    "y",
    "t",
    "b",
    "l",
    "r",
    "s",
    "e",
    "px",
    "solid",
    "dashed",
    "dotted",
    "double",
    "separate",
    "only",
    "case",
    "nums",
    "reverse",
    "words",
    "cover",
    "contain",
    "video",
    "square",
    "pointer",
    "disc",
    "decimal",
    "underline",
    "overline",
    "through",
    "opacity",
    "spin",
    "pulse",
    "bounce",
    "ping",
    "not",
    "allowed",
];

/// Bare one-word utilities a variant can precede (`md:flex`, `group-open:hidden`). Only read
/// after a known variant, so common English words here do not flag prose on their own.
const BARE_UTILITIES: &[&str] = &[
    "hidden",
    "flex",
    "block",
    "inline",
    "inline-block",
    "inline-flex",
    "grid",
    "contents",
    "table",
    "uppercase",
    "lowercase",
    "capitalize",
    "italic",
    "underline",
    "truncate",
    "visible",
    "invisible",
    "static",
    "fixed",
    "absolute",
    "relative",
    "sticky",
    "isolate",
    "grow",
    "shrink",
    "border",
    "rounded",
    "transform",
    "filter",
];

#[expect(clippy::print_stdout, reason = "CLI output")]
pub(crate) fn run(root: &Path, files: &[String]) -> Result<()> {
    let files = common::files_or_tracked(root, files)?;
    let mut counts: BTreeMap<String, (usize, Vec<String>)> = BTreeMap::new();
    let mut scanned = Vec::new();
    for file in files.iter().filter(|f| {
        f.starts_with("crates/df-web/src/")
            && Path::new(f).extension().is_some_and(|ext| ext == "rs")
    }) {
        if is_allowed_file(file) {
            continue;
        }
        // Unreadable means deleted in the index; nothing to check.
        let Ok(source) = std::fs::read_to_string(root.join(file)) else {
            continue;
        };
        let Some(start) = test_region_start(file, &source) else {
            continue;
        };
        scanned.push(file.clone());
        let mut function = String::new();
        for (index, line) in source.lines().enumerate().skip(start) {
            if let Some(name) = fn_name(line) {
                function = name.to_string();
            }
            if line.trim_start().starts_with("//") {
                continue;
            }
            for token in class_tokens(line) {
                if ALLOWED_FUNCTIONS.iter().any(|(name, _)| *name == function) {
                    continue;
                }
                let entry = counts.entry(file.clone()).or_default();
                entry.0 += 1;
                entry.1.push(format!("{file}:{}: `{token}`", index + 1));
            }
        }
    }

    let (violations, hints) = evaluate(&counts, &scanned);
    for hint in hints {
        println!("check-class-assertions: {hint}");
    }
    if violations.is_empty() {
        return Ok(());
    }
    anyhow::bail!(
        "check-class-assertions found {} violation(s):\n{}\n\
         Assert what identifies an element (id, data-* attribute, role with its accessible name) \
         with the parsed-HTML helper of crates/df-web/src/testkit/html.rs instead of a class; \
         script behavior belongs in a browser test.",
        violations.len(),
        violations.join("\n")
    )
}

/// Compares the scanned `counts` with [`BASELINE`]: a file not on the list or over its count
/// fails, a file under its count (including none left) passes with a hint to lower the number.
/// Returns `(violations, hints)`.
fn evaluate(
    counts: &BTreeMap<String, (usize, Vec<String>)>,
    scanned: &[String],
) -> (Vec<String>, Vec<String>) {
    let mut violations = Vec::new();
    let mut hints = Vec::new();
    for (file, (count, found)) in counts {
        match BASELINE.iter().find(|(path, _)| path == file) {
            None => violations.push(format!(
                "{file}: {count} class assertion(s), file is not on the list\n{}",
                found.join("\n")
            )),
            Some((_, allowed)) if count > allowed => violations.push(format!(
                "{file}: {count} class assertion(s), the list allows {allowed}\n{}",
                found.join("\n")
            )),
            Some((_, allowed)) if count < allowed => hints.push(format!(
                "{file}: {count} class assertion(s), the list allows {allowed}; lower the number"
            )),
            _ => {}
        }
    }
    for (file, allowed) in BASELINE {
        if *allowed > 0 && scanned.iter().any(|f| f == file) && !counts.contains_key(*file) {
            hints.push(format!(
                "{file}: no class assertions left, the list allows {allowed}; remove the entry"
            ));
        }
    }
    (violations, hints)
}

/// Whether `file` is a guard whose subject is the class itself and stays allowed by name.
fn is_allowed_file(file: &str) -> bool {
    ALLOWED_FILES.iter().any(|(path, _)| file.ends_with(path))
}

/// The first line of the test region of `file`, or `None` when the file has no test code.
/// Files that are test code by name (a `tests` or `testkit` directory, `tests.rs`,
/// `testkit.rs`) are scanned whole. Any other file of `crates/df-web/src` is scanned from an
/// inline `#[cfg(test)] mod ... {` to the end of the file; a `#[cfg(test)]` on a helper item or
/// an external `mod tests;` does not start a region (the external file is scanned by name).
/// Production code declared after the test module would be scanned too; none does today.
fn test_region_start(file: &str, source: &str) -> Option<usize> {
    let name = file.rsplit('/').next().unwrap_or(file);
    if file.contains("/tests/")
        || file.contains("/testkit/")
        || name == "tests.rs"
        || name == "testkit.rs"
    {
        return Some(0);
    }
    let lines: Vec<&str> = source.lines().collect();
    lines.iter().enumerate().find_map(|(i, line)| {
        if line.trim() != "#[cfg(test)]" {
            return None;
        }
        let next = lines.get(i + 1..)?.iter().find(|line| {
            let trimmed = line.trim();
            !trimmed.is_empty() && !trimmed.starts_with("//") && !trimmed.starts_with("#[")
        })?;
        is_inline_mod(next).then_some(i)
    })
}

/// Whether a line declares an inline module (`mod tests {`, `pub(crate) mod testing {`), as
/// opposed to an external `mod tests;` or a `#[cfg(test)]` helper item.
fn is_inline_mod(line: &str) -> bool {
    let mut rest = line.trim();
    if !rest.contains('{') {
        return false;
    }
    loop {
        if let Some(after) = rest.strip_prefix("pub(") {
            let Some(end) = after.find(')') else {
                return false;
            };
            rest = after[end + 1..].trim_start();
        } else if let Some(after) = rest.strip_prefix("pub") {
            rest = after.trim_start();
        } else {
            break;
        }
    }
    rest.starts_with("mod ")
}

/// The name of the function a line declares, if any.
fn fn_name(line: &str) -> Option<&str> {
    let rest = line
        .split("fn ")
        .nth(1)
        .filter(|_| !line.trim_start().starts_with("//"))?;
    let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_'))?;
    Some(&rest[..end])
}

/// The class-shaped words of a line. Words are split on every character that cannot appear in a
/// class, so `class="contents md:flex"` yields `contents` and `md:flex`.
fn class_tokens(line: &str) -> Vec<&str> {
    line.split(|c: char| !is_class_char(c))
        .filter(|word| !word.is_empty() && is_class_word(word))
        .collect()
}

fn is_class_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | ':' | '[' | ']' | '/' | '%' | '_')
}

/// Whether `word` is shaped like a Tailwind class: a known variant before a `:`
/// (`md:w-80`, `aria-checked:bg-accent`) or a known utility before a `-` whose value looks like a
/// class value (`w-80`, `text-xs`, `overflow-y-auto`, `bg-red-500/80`).
fn is_class_word(word: &str) -> bool {
    if word.contains(':') {
        let mut segments = word.split(':');
        let Some(last) = segments.next_back() else {
            return false;
        };
        let variants: Vec<&str> = segments.collect();
        if last.is_empty()
            || variants.is_empty()
            || !variants.iter().all(|variant| is_variant(variant))
        {
            return false;
        }
        return is_class_word(last)
            || VALUE_WORDS.contains(&last)
            || BARE_UTILITIES.contains(&last)
            || last.starts_with('[');
    }
    let segments: Vec<&str> = word.split('-').collect();
    if segments.len() < 2 {
        return false;
    }
    (1..segments.len()).any(|i| {
        let (prefix_parts, value_parts) = segments.split_at(i);
        let prefix = prefix_parts.join("-");
        UTILITIES.contains(&prefix.as_str()) && value_like(&value_parts.join("-"))
    })
}

fn is_variant(segment: &str) -> bool {
    VARIANTS.contains(&segment)
        || segment.starts_with("aria-")
        || segment.starts_with("data-")
        || segment.starts_with("group-")
        || segment.starts_with("peer-")
        || segment.starts_with("supports-")
}

/// Whether `value` looks like a class value: numeric (`80`, `1.5`), a known word (`xs`, `panel`),
/// an arbitrary value (`[1px]`), a color shade (`red-500`), a fraction (`1/2`) or a combination
/// of known words (`accent-strong`).
fn value_like(value: &str) -> bool {
    !value.is_empty() && value.split('/').all(part_like)
}

fn part_like(part: &str) -> bool {
    if part.is_empty() {
        return false;
    }
    if part.starts_with('[') {
        return true;
    }
    if part.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return true;
    }
    if VALUE_WORDS.contains(&part) {
        return true;
    }
    if let Some((name, shade)) = part.split_once('-')
        && !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_lowercase())
        && !shade.is_empty()
        && shade.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    part.split('-').all(|segment| {
        VALUE_WORDS.contains(&segment)
            || (!segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(line: &str) -> Vec<String> {
        class_tokens(line).iter().map(ToString::to_string).collect()
    }

    #[test]
    fn variant_classes_are_found() {
        for line in [
            r#"assert!(html.contains("md:w-80"), "{html}");"#,
            r#"assert!(panel.contains("max-md:hidden"));"#,
            r#"assert!(js.contains("group-open:hidden"));"#,
            r#"assert!(tag.contains("hover:underline"));"#,
            "assert!(form.contains(r#\"class=\"contents md:flex\"\"#), \"{form}\");",
        ] {
            assert!(!tokens(line).is_empty(), "{line}");
        }
    }

    #[test]
    fn utility_classes_are_found() {
        for word in [
            "w-80",
            "text-xs",
            "overflow-y-auto",
            "min-h-0",
            "max-w-0",
            "bg-panel",
            "rounded-xl",
            "gap-2",
            "divide-y",
            "border-t",
            "self-stretch",
            "w-full",
            "pointer-events-none",
            "tracking-wide",
            "font-medium",
            "items-center",
            "justify-between",
            "sr-only",
            "normal-case",
            "tabular-nums",
            "text-accent-strong",
            "bg-red-500/80",
            "w-1/2",
            "opacity-50",
        ] {
            assert!(is_class_word(word), "{word}");
        }
    }

    #[test]
    fn prose_and_code_words_are_not_classes() {
        for word in [
            "hidden",
            "flex",
            "block",
            "uppercase",
            "truncate",
            "contents",
            "to-do",
            "top-level",
            "bottom-up",
            "self-contained",
            "read-only",
            "e-mail",
            "state-of-the-art",
            "user-facing",
            "real-time",
            "well-known",
            "open-source",
            "clear-cut",
            "fill-in",
            "ring-fenced",
            "table-driven",
            "block-level",
            "inline-code",
            "fixed-width",
            "object-level",
            "content-aware",
            "order-dependent",
            "place-holder",
            "snap-shot",
            "border-collapse",
            "text-transform",
            "overflow-wrap",
            "box-shadow",
            "grid-row",
            "border-color",
            "break-inside",
            "https",
            "example.com",
            "chat-head",
            "data-focus-after-swap",
            "border-radius",
            "tabs",
            "ts",
            "DF-1",
            "row-DF-1",
            "12",
            "30",
        ] {
            assert!(!is_class_word(word), "{word}");
        }
    }

    #[test]
    fn colons_that_are_not_variants_are_not_classes() {
        for line in [
            r#"assert!(css.contains("--app:#fafaf9"), "light tokens");"#,
            r#"let time = "12:30";"#,
            r#"assert!(map.contains("key:value"));"#,
            "foo::bar()",
        ] {
            assert!(tokens(line).is_empty(), "{line}");
        }
    }

    #[test]
    fn line_comments_are_skipped_by_the_run_scan() {
        // `class_tokens` itself does not skip comments; the run loop does. Documented here so the
        // split of responsibility stays visible.
        assert!(!tokens("let x = 1; // see md:w-80 above").is_empty());
    }

    #[test]
    fn only_df_web_sources_are_candidates() {
        // The run loop filters on the path prefix; test_region_start decides the region.
        let inline = "#[cfg(test)]\nmod tests {}\n";
        assert_eq!(
            test_region_start("crates/df-web/src/chat_pages/tests/a.rs", inline),
            Some(0)
        );
        assert_eq!(
            test_region_start("crates/df-web/src/artifacts/tests.rs", inline),
            Some(0)
        );
        assert_eq!(test_region_start("crates/df-web/src/testkit.rs", inline), Some(0));
        assert_eq!(test_region_start("crates/df-web/src/lib.rs", inline), Some(0));
        assert_eq!(
            test_region_start("crates/df-web/src/lib.rs", "#[cfg(test)]\npub(crate) mod testing {\n}\n"),
            Some(0)
        );
        // A #[cfg(test)] on a helper item or an external module starts no region.
        assert_eq!(
            test_region_start("crates/df-web/src/lib.rs", "#[cfg(test)]\nmod tests;\n"),
            None
        );
        assert_eq!(
            test_region_start(
                "crates/df-web/src/lib.rs",
                "#[cfg(test)]\npub(super) fn of() -> Self {\n}\n"
            ),
            None
        );
        assert_eq!(
            test_region_start("crates/df-web/src/lib.rs", "fn f() {}\n"),
            None
        );
    }

    #[test]
    fn enclosing_function_is_tracked_for_the_allowlist() {
        let source = "#[test]\nfn allowed_fn() {\n    let x = \"md:w-80\";\n}\n";
        let mut function = String::new();
        let mut found = Vec::new();
        for line in source.lines() {
            if let Some(name) = fn_name(line) {
                function = name.to_string();
            }
            for token in class_tokens(line) {
                found.push((function.clone(), token.to_string()));
            }
        }
        assert_eq!(found, [("allowed_fn".to_string(), "md:w-80".to_string())]);
    }

    fn counts(file: &str, count: usize) -> BTreeMap<String, (usize, Vec<String>)> {
        BTreeMap::from([(
            file.to_string(),
            (count, vec![format!("{file}:1: `md:w-80`")]),
        )])
    }

    #[test]
    fn a_listed_file_with_its_count_passes() {
        let file = "crates/df-web/src/sse/tests.rs";
        let (violations, hints) = evaluate(&counts(file, 1), &[file.to_string()]);
        assert!(violations.is_empty(), "{violations:?}");
        assert!(hints.is_empty(), "{hints:?}");
    }

    #[test]
    fn a_higher_count_than_listed_fails() {
        let file = "crates/df-web/src/sse/tests.rs";
        let (violations, _) = evaluate(&counts(file, 2), &[file.to_string()]);
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains("the list allows 1"), "{}", violations[0]);
    }

    #[test]
    fn a_file_not_on_the_list_fails() {
        let file = "crates/df-web/src/chat_pages/tests/new.rs";
        let (violations, _) = evaluate(&counts(file, 1), &[file.to_string()]);
        assert_eq!(violations.len(), 1);
        assert!(
            violations[0].contains("file is not on the list"),
            "{}",
            violations[0]
        );
    }

    #[test]
    fn a_lower_count_passes_with_a_hint() {
        let file = "crates/df-web/src/artifacts/tests.rs";
        let (violations, hints) = evaluate(&counts(file, 14), &[file.to_string()]);
        assert!(violations.is_empty(), "{violations:?}");
        assert_eq!(hints.len(), 1);
        assert!(hints[0].contains("lower the number"), "{}", hints[0]);
    }

    #[test]
    fn a_file_with_no_findings_left_hints_at_removing_the_entry() {
        let file = "crates/df-web/src/artifacts/tests.rs";
        let (violations, hints) = evaluate(&BTreeMap::new(), &[file.to_string()]);
        assert!(violations.is_empty(), "{violations:?}");
        assert_eq!(hints.len(), 1);
        assert!(hints[0].contains("remove the entry"), "{}", hints[0]);
    }

    #[test]
    fn the_class_guards_stay_allowed_by_name_with_a_reason() {
        for (path, reason) in ALLOWED_FILES {
            assert!(
                Path::new(path).extension().is_some_and(|ext| ext == "rs"),
                "{path}"
            );
            assert!(!reason.is_empty(), "{path}");
        }
        assert!(is_allowed_file("crates/df-web/src/components/select_guard.rs"));
        assert!(is_allowed_file("crates/df-web/src/testkit/classes.rs"));
        assert!(!is_allowed_file("crates/df-web/src/components/forms.rs"));
        for (name, reason) in ALLOWED_FUNCTIONS {
            assert!(!reason.is_empty(), "{name}");
        }
    }
}
