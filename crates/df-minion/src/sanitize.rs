//! Sanitizing of the output per job kind (factory-minion design D6): plain text only, bounded
//! length, nothing that is run or parsed. `None` means the output is unusable.

use df_core::{TITLE_MAX_CHARS, sanitize_single_line, sanitize_single_line_at_boundary};

use crate::jobs::REQUIRED_SUMMARY_HEADINGS;
use crate::prompt::cut;

/// Longest persona description (`configuration-management`).
pub const DESCRIPTION_MAX_CHARS: usize = df_core::PERSONA_DESCRIPTION_MAX_CHARS;
/// Longest skill description (`skills`).
pub const SKILL_DESCRIPTION_MAX_CHARS: usize = df_core::skill::DESCRIPTION_MAX_CHARS;
/// Longest summary in bytes.
pub const SUMMARY_MAX_BYTES: usize = 64 * 1024;

/// A task title: surrounding quotes and a leading `Title:` are removed, then the title rules of
/// `df-core` apply.
pub fn title(text: &str) -> Option<String> {
    sanitize_single_line(&unwrapped(text), TITLE_MAX_CHARS)
}

/// A persona description: one line, cut at a sentence or word boundary to
/// [`DESCRIPTION_MAX_CHARS`].
pub fn description(text: &str) -> Option<String> {
    sanitize_single_line_at_boundary(&unwrapped(text), DESCRIPTION_MAX_CHARS)
}

/// A skill description: one line, cut at a sentence or word boundary to
/// [`SKILL_DESCRIPTION_MAX_CHARS`].
pub fn skill_description(text: &str) -> Option<String> {
    sanitize_single_line_at_boundary(&unwrapped(text), SKILL_DESCRIPTION_MAX_CHARS)
}

/// The length in characters of `text` as the sanitizer of the job sees it: unwrapped and on one
/// line. `None` when nothing is left.
pub fn flat_chars(text: &str) -> Option<usize> {
    sanitize_single_line(&unwrapped(text), usize::MAX).map(|flat| flat.chars().count())
}

/// A summary: control characters except line breaks and tabs are removed, line endings are
/// normalized, the text is cut to [`SUMMARY_MAX_BYTES`], and Markdown is kept. Without the
/// required headings it is rejected.
pub fn summary(text: &str) -> Option<String> {
    let normalized: String = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let cut = cut(normalized.trim(), SUMMARY_MAX_BYTES);
    let complete = REQUIRED_SUMMARY_HEADINGS
        .iter()
        .all(|heading| cut.lines().any(|line| line.trim_end() == *heading));
    (!cut.is_empty() && complete).then(|| cut.to_owned())
}

/// `text` without a leading `Title:` and without quotes around it.
fn unwrapped(text: &str) -> String {
    let text = text.trim();
    let text = match text.get(..6) {
        Some(prefix) if prefix.eq_ignore_ascii_case("title:") => text.get(6..).unwrap_or_default(),
        _ => text,
    };
    let text = text.trim();
    for (open, close) in [('"', '"'), ('\'', '\''), ('`', '`'), ('“', '”'), ('„', '“')] {
        if let Some(inner) = text
            .strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
        {
            return inner.trim().to_owned();
        }
    }
    text.to_owned()
}

#[cfg(test)]
mod tests;
