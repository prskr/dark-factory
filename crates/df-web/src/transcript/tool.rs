//! The details of an opened tool call (design D5): typed blocks instead of raw text.

use maud::Markup;
use serde_json::Value;

use super::{ToolContent, ToolItem, diff};
use crate::components::transcript::ToolBlock;
use crate::markdown;

/// The blocks of `tool` in reading order: input, then output and diffs, then the raw result.
/// A call with a diff leaves out input and raw result: the diff shows the change better.
pub(super) fn blocks(tool: &ToolItem) -> Vec<ToolBlock> {
    let has_diff = tool
        .content
        .iter()
        .any(|item| matches!(item, ToolContent::Diff { .. }));
    let mut blocks = Vec::new();
    if !has_diff && !tool.raw_input.is_empty() {
        blocks.push(ToolBlock::Text {
            label: "Input",
            parts: json_parts(&tool.raw_input, true),
        });
    }
    // The output of a running call is still growing: Markdown only once it is final.
    let finished = tool.status.is_finished();
    let mut content = tool.content.iter().peekable();
    while let Some(item) = content.next() {
        blocks.push(match item {
            ToolContent::Text(text) => ToolBlock::Text {
                label: "Output",
                parts: vec![if finished {
                    markdown::render(text)
                } else {
                    markdown::plain_code(text)
                }],
            },
            ToolContent::Diff {
                path,
                old,
                new,
                truncated,
            } => {
                // Consecutive diffs of one path share a block.
                let mut parts = vec![diff_part(path, old.as_deref(), new, *truncated)];
                while let Some(ToolContent::Diff {
                    path,
                    old,
                    new,
                    truncated,
                }) = content
                    .next_if(|next| matches!(next, ToolContent::Diff { path: p, .. } if p == path))
                {
                    parts.push(diff_part(path, old.as_deref(), new, *truncated));
                }
                ToolBlock::Diff(diff::diff_block(&parts))
            }
        });
    }
    if !has_diff && !tool.raw_output.is_empty() {
        blocks.push(ToolBlock::Text {
            label: "Result",
            parts: json_parts(&tool.raw_output, false),
        });
    }
    blocks
}

fn diff_part<'a>(
    path: &'a str,
    old: Option<&'a str>,
    new: &'a str,
    truncated: bool,
) -> diff::Part<'a> {
    diff::Part {
        path,
        old,
        new,
        truncated,
    }
}

/// Pretty-printed, highlighted JSON; with `with_command` a top-level `command` string comes
/// first as a shell line. Text that is not JSON stays plain.
fn json_parts(raw: &str, with_command: bool) -> Vec<Markup> {
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return vec![markdown::plain_code(raw)];
    };
    let mut parts = Vec::new();
    if with_command && let Some(command) = value.get("command").and_then(Value::as_str) {
        parts.push(markdown::highlight_by_extension("sh", command));
    }
    let pretty = serde_json::to_string_pretty(&value).unwrap_or_else(|_| raw.to_owned());
    parts.push(markdown::highlight_by_extension("json", &pretty));
    parts
}
