//! Agent memory (`specs/agent-memory/spec.md`, ADR-0040): what a memory is, the rules every write
//! follows (characters, sizes, secret scan), its id, scope and author line. The memory block a
//! run gets at its start is in [`block`].

use std::fmt;
use std::str::FromStr;

use thiserror::Error;
use unicode_general_category::{GeneralCategory, get_general_category};

use crate::ParseEnumError;
use crate::secrets::builtin_rules;

pub mod block;

/// Most characters of a summary.
pub const SUMMARY_MAX_CHARS: usize = 200;
/// Most bytes of a content.
pub const CONTENT_MAX_BYTES: usize = 4096;
/// Most characters of the reason of a delete.
pub const REASON_MAX_CHARS: usize = 500;
/// Most memories of the project scope of a project.
pub const PROJECT_SCOPE_LIMIT: i64 = 500;
/// Most memories of the persona scope of a persona within a project.
pub const PERSONA_SCOPE_LIMIT: i64 = 200;
/// Most successful memory writes (creates, replaces and deletes) of one run.
pub const RUN_WRITE_LIMIT: i64 = 20;

/// The id of a memory, written `m<number>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MemoryId(i64);

impl MemoryId {
    pub const fn new(number: i64) -> Self {
        Self(number)
    }

    pub const fn get(self) -> i64 {
        self.0
    }
}

impl fmt::Display for MemoryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "m{}", self.0)
    }
}

impl FromStr for MemoryId {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || ParseEnumError {
            kind: "MemoryId",
            value: s.to_owned(),
        };
        let digits = s.strip_prefix('m').ok_or_else(invalid)?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        match digits.parse::<i64>() {
            Ok(number) if number > 0 => Ok(Self(number)),
            _ => Err(invalid()),
        }
    }
}

/// Who sees a memory: every persona of the project, or one persona within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryScope {
    Project,
    Persona,
}

impl MemoryScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Persona => "persona",
        }
    }
}

impl fmt::Display for MemoryScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MemoryScope {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "project" => Ok(Self::Project),
            "persona" => Ok(Self::Persona),
            _ => Err(ParseEnumError {
                kind: "MemoryScope",
                value: s.to_owned(),
            }),
        }
    }
}

/// The text field a [`MemoryError`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Summary,
    Content,
    Reason,
}

impl Field {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Summary => "summary",
            Self::Content => "content",
            Self::Reason => "reason",
        }
    }
}

impl fmt::Display for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A text a memory write refuses; nothing is stored then.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MemoryError {
    #[error("the {field} must not be empty")]
    Empty { field: Field },
    #[error("the {field} must be at most {limit} {unit}")]
    TooLong {
        field: Field,
        limit: usize,
        unit: &'static str,
    },
    #[error("{}", characters_message(*.field))]
    Characters { field: Field },
    /// The text holds a secret (the rules of the push checks); `masked` is the masked match.
    #[error("Secret found by rule {rule}: {masked}. Remove it; nothing was saved.")]
    Secret {
        field: Field,
        rule: String,
        masked: String,
    },
}

fn characters_message(field: Field) -> String {
    match field {
        Field::Content => {
            "the content must not contain control or format characters other than line breaks and tabs"
                .to_owned()
        }
        other => format!("the {other} must not contain line breaks, control or format characters"),
    }
}

impl MemoryError {
    /// The field the error is about.
    pub const fn field(&self) -> Option<Field> {
        match self {
            Self::Empty { field }
            | Self::TooLong { field, .. }
            | Self::Characters { field }
            | Self::Secret { field, .. } => Some(*field),
        }
    }
}

/// The summary and content of a memory that passed every rule of a write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryText {
    summary: String,
    content: String,
}

impl MemoryText {
    /// Checks size, characters and secrets of `summary` and `content`.
    pub fn parse(summary: &str, content: &str) -> Result<Self, MemoryError> {
        check_line(Field::Summary, summary, SUMMARY_MAX_CHARS)?;
        check_content(content)?;
        scan_secrets(Field::Summary, summary)?;
        scan_secrets(Field::Content, content)?;
        Ok(Self {
            summary: summary.to_owned(),
            content: content.to_owned(),
        })
    }

    pub fn summary(&self) -> &str {
        &self.summary
    }

    pub fn content(&self) -> &str {
        &self.content
    }
}

/// The reason of an agent's delete: 1 to 500 characters, the rules of a summary, no secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryReason(String);

impl MemoryReason {
    pub fn parse(reason: &str) -> Result<Self, MemoryError> {
        check_line(Field::Reason, reason, REASON_MAX_CHARS)?;
        scan_secrets(Field::Reason, reason)?;
        Ok(Self(reason.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn is_control_or_format(c: char) -> bool {
    matches!(
        get_general_category(c),
        GeneralCategory::Control | GeneralCategory::Format
    )
}

/// A character that could end a line or hide what is shown: line terminators (the `Cc`
/// characters among them, plus U+2028 and U+2029) and every control or format character.
fn breaks_a_line(c: char) -> bool {
    matches!(c, '\u{2028}' | '\u{2029}') || is_control_or_format(c)
}

fn check_line(field: Field, text: &str, max_chars: usize) -> Result<(), MemoryError> {
    if text.is_empty() {
        return Err(MemoryError::Empty { field });
    }
    if text.chars().count() > max_chars {
        return Err(MemoryError::TooLong {
            field,
            limit: max_chars,
            unit: "characters",
        });
    }
    if text.chars().any(breaks_a_line) {
        return Err(MemoryError::Characters { field });
    }
    Ok(())
}

fn check_content(content: &str) -> Result<(), MemoryError> {
    let field = Field::Content;
    if content.is_empty() {
        return Err(MemoryError::Empty { field });
    }
    if content.len() > CONTENT_MAX_BYTES {
        return Err(MemoryError::TooLong {
            field,
            limit: CONTENT_MAX_BYTES,
            unit: "bytes",
        });
    }
    if content
        .chars()
        .any(|c| c != '\n' && c != '\t' && is_control_or_format(c))
    {
        return Err(MemoryError::Characters { field });
    }
    Ok(())
}

/// Rejects `text` if a secret rule of the push checks matches it.
fn scan_secrets(field: Field, text: &str) -> Result<(), MemoryError> {
    match builtin_rules().scan(text.as_bytes()).into_iter().next() {
        Some(found) => Err(MemoryError::Secret {
            field,
            rule: found.rule,
            masked: found.masked,
        }),
        None => Ok(()),
    }
}

/// `name` without line breaks, control and format characters, for the author line.
pub fn clean_display_name(name: &str) -> String {
    name.chars().filter(|c| !breaks_a_line(*c)).collect()
}

/// Who created or changed a memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Author {
    /// An agent of a run; a part is `None` when its row was deleted since.
    Agent {
        persona: Option<String>,
        task: Option<String>,
        run: Option<i64>,
    },
    /// A board member.
    Human { name: Option<String> },
}

impl fmt::Display for Author {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Agent { persona, task, run } => {
                match persona {
                    Some(name) => write!(f, "agent {}", clean_display_name(name))?,
                    None => f.write_str("agent (persona deleted)")?,
                }
                match (task, run) {
                    (Some(task), Some(run)) => {
                        write!(f, " ({} run {run})", clean_display_name(task))
                    }
                    (Some(task), None) => write!(f, " ({})", clean_display_name(task)),
                    _ => Ok(()),
                }
            }
            Self::Human { name: Some(name) } => f.write_str(&clean_display_name(name)),
            Self::Human { name: None } => f.write_str("unknown user"),
        }
    }
}

/// The author line of a memory: the last changer, and the creator when someone else created it.
#[derive(Debug, Clone, Copy)]
pub struct AuthorLine<'a> {
    last: &'a Author,
    creator: &'a Author,
}

impl<'a> AuthorLine<'a> {
    pub const fn new(last: &'a Author, creator: &'a Author) -> Self {
        Self { last, creator }
    }
}

impl fmt::Display for AuthorLine<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.last)?;
        if self.last != self.creator {
            write!(f, ", created by {}", self.creator)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
