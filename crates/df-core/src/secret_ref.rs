//! Secret references: where a secret value lives, independent of the secret store.
//!
//! A secret reference is one string, `<scheme>://<path>[#<field>]`. The scheme selects the secret
//! store; the rest means something only to that store. The grammar is strict and shared by all
//! stores, see ADR-0065.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Longest secret reference in bytes.
pub const MAX_SECRET_REF_BYTES: usize = 1024;
const MAX_SCHEME_CHARS: usize = 32;

/// A reference to one secret value in a secret store: `<scheme>://<path>[#<field>]`.
///
/// Stored and compared as written, without normalization. A reference is not secret.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SecretRef(String);

/// A string broke the secret reference grammar. The messages name the rule and never contain the
/// input: it can hold anything a form sent, and the messages reach logs and HTML. Segment numbers
/// count from 1.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SecretRefError {
    #[error("Must be at most {MAX_SECRET_REF_BYTES} bytes.")]
    TooLong,
    #[error("Must have the form <scheme>://<path>.")]
    MissingScheme,
    #[error(
        "Scheme must be 1 to {MAX_SCHEME_CHARS} characters of a-z, 0-9 and -, starting with a letter."
    )]
    InvalidScheme,
    #[error("Must contain at most one #.")]
    MultipleFields,
    #[error("Path segment {0} must not be empty.")]
    EmptySegment(usize),
    #[error("Path segment {0} must not be \".\" or \"..\".")]
    DotSegment(usize),
    #[error("Path segment {0} may only contain letters, digits, -, . and _.")]
    InvalidSegment(usize),
    #[error("Field must not be empty.")]
    EmptyField,
    #[error("Field may only contain letters, digits, -, . and _.")]
    InvalidField,
}

impl SecretRef {
    /// Checks `s` against the grammar.
    pub fn parse(s: &str) -> Result<Self, SecretRefError> {
        if s.len() > MAX_SECRET_REF_BYTES {
            return Err(SecretRefError::TooLong);
        }
        let (scheme, rest) = s.split_once("://").ok_or(SecretRefError::MissingScheme)?;
        let mut scheme_chars = scheme.chars();
        let valid_scheme = scheme_chars.next().is_some_and(|c| c.is_ascii_lowercase())
            && scheme.len() <= MAX_SCHEME_CHARS
            && scheme_chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !valid_scheme {
            return Err(SecretRefError::InvalidScheme);
        }
        let (path, field) = match rest.split_once('#') {
            Some((_path, field)) if field.contains('#') => {
                return Err(SecretRefError::MultipleFields);
            }
            Some((path, field)) => (path, Some(field)),
            None => (rest, None),
        };
        for (index, segment) in path.split('/').enumerate() {
            let number = index + 1;
            if segment.is_empty() {
                return Err(SecretRefError::EmptySegment(number));
            }
            if segment == "." || segment == ".." {
                return Err(SecretRefError::DotSegment(number));
            }
            if !segment.chars().all(is_segment_char) {
                return Err(SecretRefError::InvalidSegment(number));
            }
        }
        if let Some(field) = field {
            if field.is_empty() {
                return Err(SecretRefError::EmptyField);
            }
            if !field.chars().all(is_segment_char) {
                return Err(SecretRefError::InvalidField);
            }
        }
        Ok(Self(s.to_owned()))
    }

    /// The reference as written.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The part before `://`, for example `k8s`.
    pub fn scheme(&self) -> &str {
        self.split_scheme().0
    }

    /// The part after `://` without the field, for example `claude/token`.
    pub fn path(&self) -> &str {
        let rest = self.split_scheme().1;
        rest.split_once('#').map_or(rest, |(path, _field)| path)
    }

    /// The path segments, for example `["claude", "token"]`.
    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.path().split('/')
    }

    /// The part after `#`, if any.
    pub fn field(&self) -> Option<&str> {
        self.split_scheme().1.split_once('#').map(|(_path, f)| f)
    }

    /// The scheme and everything after `://`.
    fn split_scheme(&self) -> (&str, &str) {
        // `parse` guarantees the separator.
        self.0.split_once("://").unwrap_or((&self.0, ""))
    }
}

impl FromStr for SecretRef {
    type Err = SecretRefError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl TryFrom<String> for SecretRef {
    type Error = SecretRefError;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        Self::parse(&s)
    }
}

impl From<SecretRef> for String {
    fn from(r: SecretRef) -> Self {
        r.0
    }
}

impl fmt::Display for SecretRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn is_segment_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_references_keep_their_scheme() {
        let k8s = SecretRef::parse("k8s://claude/token").unwrap();
        assert_eq!(k8s.scheme(), "k8s");
        assert_eq!(k8s.path(), "claude/token");
        assert_eq!(k8s.segments().collect::<Vec<_>>(), ["claude", "token"]);
        assert_eq!(k8s.field(), None);
        let bao = SecretRef::parse("bao://kv/forge/github#token").unwrap();
        assert_eq!(bao.scheme(), "bao");
        assert_eq!(bao.path(), "kv/forge/github");
        assert_eq!(bao.field(), Some("token"));
        assert_eq!(bao.to_string(), "bao://kv/forge/github#token");
    }

    #[test]
    fn traversal_segment_is_rejected() {
        assert_eq!(
            SecretRef::parse("k8s://../token"),
            Err(SecretRefError::DotSegment(1))
        );
        assert_eq!(
            SecretRef::parse("k8s://claude/../token")
                .unwrap_err()
                .to_string(),
            "Path segment 2 must not be \".\" or \"..\"."
        );
    }

    #[test]
    fn encoded_spaced_and_empty_segments_are_rejected() {
        for bad in [
            "k8s://claude/to%6Ben",
            "k8s://claude/ token",
            "k8s://claude//token",
            "k8s://claude/token/",
            "k8s:///token",
            "k8s://a/b#c#d",
            "k8s://a/b#",
            "k8s://a/b#x y",
            "k8s://",
            "claude/token",
        ] {
            assert!(SecretRef::parse(bad).is_err(), "{bad} must be rejected");
        }
    }

    #[test]
    fn upper_case_scheme_is_rejected_not_lowered() {
        assert_eq!(
            SecretRef::parse("K8S://claude/token"),
            Err(SecretRefError::InvalidScheme)
        );
    }

    #[test]
    fn length_limit_is_1024_bytes() {
        let prefix = "k8s://";
        let at_limit = format!(
            "{prefix}{}",
            "a".repeat(MAX_SECRET_REF_BYTES - prefix.len())
        );
        assert!(SecretRef::parse(&at_limit).is_ok());
        assert_eq!(
            SecretRef::parse(&format!("{at_limit}a")),
            Err(SecretRefError::TooLong)
        );
    }

    #[test]
    fn rejections_never_echo_the_input() {
        let err = SecretRef::parse("k8s://claude/to\nken<script>")
            .unwrap_err()
            .to_string();
        assert!(!err.contains('\n'), "{err}");
        assert!(!err.contains("<script>"), "{err}");
    }

    #[test]
    fn serde_is_a_plain_string() {
        let r: SecretRef = serde_json::from_str("\"k8s://claude/token\"").unwrap();
        assert_eq!(serde_json::to_string(&r).unwrap(), "\"k8s://claude/token\"");
        assert!(serde_json::from_str::<SecretRef>("\"k8s://../x\"").is_err());
    }

    #[test]
    fn a_scheme_is_1_to_32_characters_and_starts_with_a_letter() {
        let longest = format!("{}://a/b", "a".repeat(32));
        assert!(SecretRef::parse(&longest).is_ok());
        for bad in [
            format!("{}://a/b", "a".repeat(33)),
            "1k8s://a/b".to_string(),
            "-k8s://a/b".to_string(),
            "://a/b".to_string(),
        ] {
            assert_eq!(
                SecretRef::parse(&bad),
                Err(SecretRefError::InvalidScheme),
                "{bad}"
            );
        }
    }
}
