//! The secret scan (push checks, memory writes, history hits): Kingfisher's rules, vendored in
//! `rules/secrets.yml` (attribution in `rules/NOTICE`), compiled once into a [`RegexSet`] that
//! selects the rules matching a text, plus one [`Regex`] per rule to locate and mask the matches.

use std::fmt::Write as _;
use std::ops::Range;
use std::sync::LazyLock;

use regex::bytes::{Regex, RegexBuilder, RegexSet, RegexSetBuilder};
use serde::Deserialize;

const BUILTIN: &str = include_str!("../rules/secrets.yml");
/// Lazy DFA cache of the rule set; halves the scan time compared to the default 2 MiB.
const SET_DFA_SIZE_LIMIT: usize = 8 << 20;
/// Characters of a match shown unmasked.
const MASK_KEEP: usize = 4;
/// Most characters of a masked match.
const MASK_WIDTH: usize = 12;

static BUILTIN_RULES: LazyLock<SecretRules> =
    LazyLock::new(|| SecretRules::builtin().expect("the vendored secret rules compile (tested)"));

/// The vendored rules, compiled once per process.
pub fn builtin_rules() -> &'static SecretRules {
    &BUILTIN_RULES
}

/// A secret in a text, as the scan reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretMatch {
    /// Id of the rule that matched.
    pub rule: String,
    /// 1-based line of the match.
    pub line: u32,
    /// The match with all but its first characters masked.
    pub masked: String,
}

/// A compiled set of secret rules.
pub struct SecretRules {
    set: RegexSet,
    rules: Vec<SecretRule>,
}

/// One compiled secret rule.
pub struct SecretRule {
    id: String,
    regex: Regex,
}

/// The rules could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum SecretRulesError {
    #[error("the secret rules are not valid YAML: {0}")]
    Parse(String),
    #[error("secret rule {id} does not compile: {source}")]
    Rule { id: String, source: regex::Error },
    #[error("the secret rule set does not compile: {0}")]
    Set(regex::Error),
}

impl SecretRules {
    /// The vendored rules.
    pub fn builtin() -> Result<Self, SecretRulesError> {
        Self::from_yaml(BUILTIN)
    }

    /// Rules in the format of `rules/secrets.yml`. Patterns are compiled without Unicode: `\w`,
    /// `\s` and `\b` are ASCII, and a match may sit between bytes that are not UTF-8.
    pub fn from_yaml(yaml: &str) -> Result<Self, SecretRulesError> {
        let file: RuleFile =
            serde_saphyr::from_str(yaml).map_err(|e| SecretRulesError::Parse(e.to_string()))?;
        let rules = file
            .rules
            .into_iter()
            .map(|entry| {
                let regex = RegexBuilder::new(&entry.pattern)
                    .unicode(false)
                    .build()
                    .map_err(|source| SecretRulesError::Rule {
                        id: entry.id.clone(),
                        source,
                    })?;
                Ok(SecretRule {
                    id: entry.id,
                    regex,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let set = RegexSetBuilder::new(rules.iter().map(|rule| rule.regex.as_str()))
            .unicode(false)
            .dfa_size_limit(SET_DFA_SIZE_LIMIT)
            .build()
            .map_err(SecretRulesError::Set)?;
        Ok(Self { set, rules })
    }

    /// Rules with at least one match in `blob`, in file order.
    pub fn matching<'a>(&'a self, blob: &[u8]) -> impl Iterator<Item = &'a SecretRule> {
        self.set
            .matches(blob)
            .into_iter()
            .filter_map(|index| self.rules.get(index))
    }

    /// The secrets in `content`, at most one per rule and line. The line is counted over `\n`
    /// bytes; the match itself only appears masked.
    #[expect(
        clippy::naive_bytecount,
        reason = "the gap between two matches is counted once; no byte-counting dependency for it"
    )]
    pub fn scan(&self, content: &[u8]) -> Vec<SecretMatch> {
        let mut found = Vec::new();
        for rule in self.matching(content) {
            let mut line: u32 = 1;
            let mut counted = 0;
            let mut last_line = None;
            for matched in rule.regex.find_iter(content) {
                let newlines = content
                    .get(counted..matched.start())
                    .unwrap_or_default()
                    .iter()
                    .filter(|&&byte| byte == b'\n')
                    .count();
                line = line.saturating_add(u32::try_from(newlines).unwrap_or(u32::MAX));
                counted = matched.start();
                if last_line.replace(line) == Some(line) {
                    continue;
                }
                found.push(SecretMatch {
                    rule: rule.id.clone(),
                    line,
                    masked: mask(matched.as_bytes()),
                });
            }
        }
        found
    }

    /// `text` with every secret masked like [`mask`] does, the rest unchanged. Overlapping
    /// matches of several rules are masked as one.
    pub fn mask_text(&self, text: &str) -> String {
        let bytes = text.as_bytes();
        let mut ranges: Vec<Range<usize>> = self
            .matching(bytes)
            .flat_map(|rule| rule.regex.find_iter(bytes).map(|m| m.range()))
            .collect();
        ranges.sort_by_key(|range| range.start);
        let mut out = String::with_capacity(text.len());
        let mut copied = 0;
        let mut index = 0;
        while let Some(first) = ranges.get(index) {
            let (start, mut end) = (first.start, first.end);
            index += 1;
            while let Some(next) = ranges.get(index).filter(|next| next.start < end) {
                end = end.max(next.end);
                index += 1;
            }
            let (Some(before), Some(matched)) = (bytes.get(copied..start), bytes.get(start..end))
            else {
                break;
            };
            out.push_str(&String::from_utf8_lossy(before));
            out.push_str(&mask(matched));
            copied = end;
        }
        out.push_str(&String::from_utf8_lossy(
            bytes.get(copied..).unwrap_or_default(),
        ));
        out
    }
}

impl SecretRule {
    pub fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Deserialize)]
struct RuleFile {
    rules: Vec<RuleEntry>,
}

#[derive(Deserialize)]
struct RuleEntry {
    id: String,
    pattern: String,
}

/// `matched` escaped like a path (bytes that are not UTF-8 and control characters as `\xNN`),
/// with all but its first [`MASK_KEEP`] characters as `*` and at most [`MASK_WIDTH`] long.
pub fn mask(matched: &[u8]) -> String {
    let text = escape(matched);
    let width = text.chars().count().min(MASK_WIDTH);
    text.chars()
        .take(MASK_KEEP)
        .chain(std::iter::repeat('*'))
        .take(width)
        .collect()
}

/// `bytes` as text that maps distinct byte strings to distinct strings: `\` as `\\`, control
/// characters and bytes that are not UTF-8 as `\xNN`.
pub fn escape(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c == '\\' {
                out.push_str("\\\\");
            } else if c.is_control() {
                let mut utf8 = [0; 4];
                c.encode_utf8(&mut utf8)
                    .bytes()
                    .for_each(|b| push_hex(&mut out, b));
            } else {
                out.push(c);
            }
        }
        chunk.invalid().iter().for_each(|&b| push_hex(&mut out, b));
    }
    out
}

fn push_hex(out: &mut String, byte: u8) {
    // Writing to a `String` cannot fail.
    write!(out, "\\x{byte:02x}").ok();
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn matching_ids(rules: &SecretRules, blob: &[u8]) -> Vec<String> {
        rules.matching(blob).map(|r| r.id().to_owned()).collect()
    }

    /// A PEM private key; assembled at runtime so this file holds no complete key.
    fn private_key() -> String {
        let label = ["PRIVATE", "KEY"].join(" ");
        format!(
            "-----BEGIN {label}-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7\n-----END {label}-----\n"
        )
    }

    fn github_token() -> String {
        ["ghp_", &"A1b2".repeat(9)].concat()
    }

    #[test]
    fn builtin_rules_compile_with_unique_ids() {
        let rules = SecretRules::builtin().unwrap();

        let ids: HashSet<_> = rules.rules.iter().map(SecretRule::id).collect();
        assert_eq!(rules.rules.len(), 56);
        assert_eq!(ids.len(), rules.rules.len());
        assert_eq!(rules.set.len(), rules.rules.len());
    }

    #[test]
    fn github_token_in_source_matches_the_github_rule() {
        let rules = SecretRules::builtin().unwrap();
        let blob = format!("import os\n\nGITHUB_TOKEN = \"{}\"\n", github_token());

        assert_eq!(
            matching_ids(&rules, blob.as_bytes()),
            ["betterleaks.github-pat"]
        );
    }

    #[test]
    fn private_key_after_nul_and_non_utf8_bytes_matches_the_private_key_rule() {
        let rules = SecretRules::builtin().unwrap();
        let mut blob = vec![0_u8; 32];
        blob.extend_from_slice(&[0xff, 0xfe, 0x80]);
        blob.extend_from_slice(private_key().as_bytes());
        blob.extend_from_slice(&[0xc3, 0x28, 0]);

        assert_eq!(matching_ids(&rules, &blob), ["betterleaks.private-key"]);
    }

    #[test]
    fn ordinary_source_matches_no_rule() {
        let rules = SecretRules::builtin().unwrap();
        let blob = b"fn main() {\n    let commit = \"9fceb02d0ae598e95dc970b74767f19372d61af8\";\n    let id = \"0190f6a5-8c3e-7b1d-9f2a-4c6e8d0b2a1f\";\n    println!(\"{commit} {id}\");\n}\n";

        assert!(matching_ids(&rules, blob).is_empty());
    }

    #[test]
    fn a_broken_pattern_names_its_rule() {
        let yaml = "rules:\n  - id: broken\n    pattern: 'ghp_('\n";

        let error = SecretRules::from_yaml(yaml).err().unwrap();

        assert!(matches!(error, SecretRulesError::Rule { ref id, .. } if id == "broken"));
    }

    #[test]
    fn scan_reports_rule_line_and_a_masked_preview_of_a_github_token() {
        let rules = SecretRules::builtin().unwrap();
        let blob = format!("import os\n\nGITHUB_TOKEN = \"{}\"\n", github_token());

        let found = rules.scan(blob.as_bytes());

        assert_eq!(
            found,
            [SecretMatch {
                rule: "betterleaks.github-pat".to_owned(),
                line: 3,
                masked: "ghp_********".to_owned(),
            }]
        );
    }

    #[test]
    fn scan_finds_a_private_key_after_nul_bytes_in_a_binary_blob() {
        let rules = SecretRules::builtin().unwrap();
        let mut blob = vec![0_u8; 64];
        blob.extend_from_slice(b"\x01\n\xff\xfe\n");
        blob.extend_from_slice(private_key().as_bytes());
        blob.extend_from_slice(&[0, 0, 0x80]);

        let found = rules.scan(&blob);

        assert_eq!(
            found,
            [SecretMatch {
                rule: "betterleaks.private-key".to_owned(),
                line: 3,
                masked: "----********".to_owned(),
            }]
        );
    }

    #[test]
    fn scan_reports_one_match_per_rule_and_line() {
        let rules = SecretRules::builtin().unwrap();
        let token = github_token();
        let blob = format!("a = \"{token}\" b = \"{token}\"\n\nc = \"{token}\"\n");

        let lines: Vec<u32> = rules.scan(blob.as_bytes()).iter().map(|m| m.line).collect();

        assert_eq!(lines, [1, 3]);
    }

    #[test]
    fn scan_of_ordinary_source_reports_nothing() {
        let rules = SecretRules::builtin().unwrap();

        assert!(rules.scan(b"fn main() {}\n").is_empty());
    }

    #[test]
    fn mask_shows_bytes_that_are_not_utf8_as_escapes() {
        let rules =
            SecretRules::from_yaml("rules:\n  - id: raw\n    pattern: '\\xff\\xfeKEY[0-9]{8}'\n")
                .unwrap();

        let found = rules.scan(b"head \xff\xfeKEY12345678 tail");

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].masked, "\\xff********");
    }

    #[test]
    fn mask_keeps_four_characters_and_masks_the_rest_of_a_short_match() {
        let rules =
            SecretRules::from_yaml("rules:\n  - id: short\n    pattern: 'key[0-9]{3}'\n").unwrap();

        let found = rules.scan(b"key123");

        assert_eq!(found[0].masked, "key1**");
    }

    #[test]
    fn mask_escapes_control_characters_of_a_match() {
        let rules =
            SecretRules::from_yaml("rules:\n  - id: multi\n    pattern: '\\nk\\tey[0-9]{9}'\n")
                .unwrap();

        let found = rules.scan(b"x\nk\tey123456789");

        assert_eq!(found[0].masked, "\\x0a********");
        assert_eq!(found[0].line, 1);
    }

    #[test]
    fn mask_text_masks_a_github_token_in_a_sentence_and_keeps_the_rest() {
        let rules = SecretRules::builtin().unwrap();
        let text = format!(
            "Use {} for the deploy, then rest. Ünïcode stays.",
            github_token()
        );

        assert_eq!(
            rules.mask_text(&text),
            "Use ghp_******** for the deploy, then rest. Ünïcode stays."
        );
    }

    #[test]
    fn mask_text_leaves_text_without_secrets_unchanged() {
        let rules = SecretRules::builtin().unwrap();

        assert_eq!(rules.mask_text("nothing to see"), "nothing to see");
    }

    #[test]
    fn builtin_rules_are_compiled_once() {
        assert!(std::ptr::eq(builtin_rules(), builtin_rules()));
        assert_eq!(builtin_rules().rules.len(), 56);
    }
}
