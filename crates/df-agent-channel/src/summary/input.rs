//! The short form of a tool call's input in a tool line of the continuation summary (design D1).

use df_db::transcript::RawInput;
use df_proto::transcript::v1::ToolKind;
use df_sandbox_contract::paths::SANDBOX_REPO_DIR;
use std::collections::BTreeMap;

use serde_json::Value;

/// Longest input in a tool line, in bytes.
pub(super) const INPUT_MAX_BYTES: usize = 160;

/// The input of a tool call as it appears in its line, before the cut ([`cut`]): taken by `kind`
/// (design D1), paths below the workspace relative to it, line breaks as spaces. `None` when
/// the kind has no input to show or nothing is stored.
pub(super) fn tool_input(
    kind: Option<ToolKind>,
    locations: &[String],
    input: Option<&RawInput>,
) -> Option<String> {
    let text = match kind {
        Some(ToolKind::Think) => return None,
        Some(ToolKind::Execute) => field(input, &["command"]),
        Some(ToolKind::Read | ToolKind::Edit | ToolKind::Delete | ToolKind::Move) => {
            paths(locations, input)
        }
        Some(ToolKind::Search) => search(input),
        Some(ToolKind::Fetch) => field(input, &["url"]),
        _ => None,
    };
    text.or_else(|| generic(input))
        .map(|text| one_line(&text))
        .filter(|text| !text.is_empty())
}

/// `text` cut to [`INPUT_MAX_BYTES`] on a character boundary, with `…` when it was longer.
pub(super) fn cut(text: &str) -> String {
    if text.len() <= INPUT_MAX_BYTES {
        return text.to_owned();
    }
    let mut end = INPUT_MAX_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", text.get(..end).unwrap_or_default())
}

fn one_line(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| if matches!(c, '\n' | '\r') { ' ' } else { c })
        .collect();
    flat.trim().to_owned()
}

pub(super) fn relative(path: &str) -> &str {
    path.strip_prefix(SANDBOX_REPO_DIR)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(path)
}

/// The first of `keys` that is set in the known fields of the raw input.
fn field(input: Option<&RawInput>, keys: &[&str]) -> Option<String> {
    let Some(RawInput::Fields(fields)) = input else {
        return None;
    };
    keys.iter()
        .find_map(|key| fields.get(*key).and_then(Value::as_str))
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn paths(locations: &[String], input: Option<&RawInput>) -> Option<String> {
    if locations.is_empty() {
        return field(input, &["file_path", "filePath", "path"]).map(|p| relative(&p).to_owned());
    }
    Some(
        locations
            .iter()
            .map(|path| relative(path))
            .collect::<Vec<_>>()
            .join(", "),
    )
}

fn search(input: Option<&RawInput>) -> Option<String> {
    let pattern = field(input, &["pattern", "query"])?;
    Some(match field(input, &["path"]) {
        Some(path) => format!("{pattern} in {}", relative(&path)),
        None => pattern,
    })
}

/// The known fields as compact JSON, or the start of the raw input as it is.
fn generic(input: Option<&RawInput>) -> Option<String> {
    match input? {
        // Sorted by key: the map keeps insertion order or sorts, depending on the features of the
        // build, and the line must not.
        RawInput::Fields(fields) => {
            serde_json::to_string(&fields.iter().collect::<BTreeMap<_, _>>()).ok()
        }
        RawInput::Text(text) => Some(text.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(json: &str) -> RawInput {
        match serde_json::from_str(json) {
            Ok(Value::Object(map)) => RawInput::Fields(map),
            other => panic!("not an object: {other:?}"),
        }
    }

    fn of(
        kind: ToolKind,
        locations: &[&str],
        input: impl Into<Option<RawInput>>,
    ) -> Option<String> {
        let locations: Vec<String> = locations.iter().map(|l| (*l).to_owned()).collect();
        tool_input(Some(kind), &locations, input.into().as_ref())
    }

    #[test]
    fn an_execute_call_shows_its_command() {
        let input = fields(r#"{"command":"cargo test -p df-db"}"#);

        assert_eq!(
            of(ToolKind::Execute, &[], input).as_deref(),
            Some("cargo test -p df-db")
        );
    }

    #[test]
    fn a_read_call_shows_its_locations_relative_to_the_workspace() {
        let locations = ["/data/repo/src/a.rs", "/etc/hosts"];

        assert_eq!(
            of(ToolKind::Read, &locations, None).as_deref(),
            Some("src/a.rs, /etc/hosts")
        );
    }

    #[test]
    fn an_edit_call_without_locations_shows_the_file_path_of_its_raw_input() {
        for key in ["file_path", "filePath", "path"] {
            let input = fields(&format!(r#"{{"{key}":"/data/repo/src/b.rs"}}"#));

            assert_eq!(
                of(ToolKind::Edit, &[], input).as_deref(),
                Some("src/b.rs"),
                "{key}"
            );
        }
    }

    #[test]
    fn a_search_call_shows_pattern_or_query_and_the_path() {
        let with_path = fields(r#"{"pattern":"TODO","path":"/data/repo/src"}"#);
        let query = fields(r#"{"query":"fn main"}"#);

        assert_eq!(
            of(ToolKind::Search, &[], with_path).as_deref(),
            Some("TODO in src")
        );
        assert_eq!(of(ToolKind::Search, &[], query).as_deref(), Some("fn main"));
    }

    #[test]
    fn a_fetch_call_shows_its_url() {
        let input = fields(r#"{"url":"https://example.org/x"}"#);

        assert_eq!(
            of(ToolKind::Fetch, &[], input).as_deref(),
            Some("https://example.org/x")
        );
    }

    #[test]
    fn a_think_call_shows_no_input() {
        let input = fields(r#"{"command":"x"}"#);

        assert_eq!(of(ToolKind::Think, &[], input), None);
    }

    #[test]
    fn other_kinds_show_the_known_fields_as_compact_json() {
        let input = fields(r#"{"url":"https://a","query":"q"}"#);

        assert_eq!(
            of(ToolKind::Other, &[], input).as_deref(),
            Some(r#"{"query":"q","url":"https://a"}"#)
        );
        assert_eq!(
            tool_input(None, &[], Some(&fields(r#"{"path":"p"}"#))).as_deref(),
            Some(r#"{"path":"p"}"#)
        );
    }

    #[test]
    fn a_raw_input_that_is_not_json_is_shown_as_text_for_every_kind() {
        let text = Some(RawInput::Text(r#"{"command":"cargo te"#.into()));

        assert_eq!(
            of(ToolKind::Execute, &[], text.clone()).as_deref(),
            Some(r#"{"command":"cargo te"#)
        );
        assert_eq!(
            of(ToolKind::Read, &[], text).as_deref(),
            Some(r#"{"command":"cargo te"#)
        );
    }

    #[test]
    fn an_input_is_cut_to_160_bytes_on_a_character_boundary_and_has_no_line_breaks() {
        let input = fields(&format!(r#"{{"command":"a\n{}"}}"#, "ä".repeat(200)));

        let shown = of(ToolKind::Execute, &[], input).unwrap();

        assert!(shown.starts_with("a ää"), "{shown}");
        assert!(!shown.contains('\n'));
        assert!(cut(&shown).ends_with('…'));
        assert!(cut(&shown).trim_end_matches('…').len() <= INPUT_MAX_BYTES);
    }

    #[test]
    fn a_call_without_input_has_none() {
        assert_eq!(of(ToolKind::Execute, &[], None), None);
    }
}
