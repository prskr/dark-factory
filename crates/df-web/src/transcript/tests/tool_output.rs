//! Input and output of finished tool calls.

use super::*;

/// The content of a finished call, as a changed row and the load endpoint render it (design D3).
fn finished_tool(input: &str, output: &str, status: &str) -> String {
    let call = stored(
        1,
        "t1",
        json!({"toolCall": {"toolCallId": "c1", "title": "Run", "kind": "TOOL_KIND_EXECUTE",
            "status": status, "rawInputJson": input,
            "content": [{"content": {"text": {"text": output}}}]}}),
    );
    render_changed(&fold(&[call]))
}

#[test]
fn a_page_render_shows_the_row_without_its_content() {
    let call = stored(
        1,
        "t1",
        json!({"toolCall": {"toolCallId": "c1", "title": "Run tests", "kind": "TOOL_KIND_EXECUTE",
            "status": COMPLETED, "rawInputJson": "{}",
            "content": [{"content": {"text": {"text": "41 passed"}}}]}}),
    );
    let html = render_all(&fold(&[call]));

    // Title, kind and status stay; the content is nowhere in the page.
    assert!(
        html.contains("Run tests") && html.contains("completed"),
        "{html}"
    );
    assert!(!html.contains("41 passed"), "{html}");
    // The panel holds the button that loads the content of this call (design D2).
    assert!(
        html.contains("hx-get=\"/tasks/DF-1/tool-calls/1\"") && html.contains(">Load content<"),
        "{html}"
    );
    assert!(html.contains("aria-live=\"off\""), "{html}");
}

#[test]
fn console_output_of_a_finished_call_is_a_highlighted_block_without_fences() {
    let html = finished_tool("{}", "```console\n$ cargo test\n```", COMPLETED);

    let output = &html[html
        .find(">Output<")
        .or_else(|| html.find("Output"))
        .expect("output label")..];
    assert!(
        output.contains("hl-code") && output.contains("cargo test"),
        "{output}"
    );
    assert!(!output.contains("```"), "{output}");
}

#[test]
fn output_of_a_running_call_stays_plain_text() {
    let html = finished_tool(
        "{}",
        "```console\n$ cargo test\n```",
        "TOOL_CALL_STATUS_IN_PROGRESS",
    );

    assert!(html.contains("```console"), "{html}");
    assert!(!html.contains("<p>"), "{html}");
}

#[test]
fn script_in_the_output_of_a_finished_call_is_shown_literally() {
    let html = finished_tool("{}", "<script>alert(1)</script>", COMPLETED);

    assert!(!html.contains("<script>"), "{html}");
    assert!(
        html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{html}"
    );
}

#[test]
fn a_command_input_starts_with_a_shell_line_followed_by_indented_json() {
    // "Shell command input": the shell line comes first, and the JSON leaves the command out.
    let html = finished_tool(
        r#"{"command":"cargo test -p df-web","timeout":120000}"#,
        "ok",
        COMPLETED,
    );

    let input = &html[html.find("Input").unwrap()..html.find("Output").unwrap()];
    // Two blocks: the shell line and the JSON each have their own `pre`, the shell line first.
    let mut blocks = input.split("<pre class=\"hl-code\">").skip(1);
    let shell = blocks.next().expect("shell block");
    let json = blocks.next().expect("json block");
    assert!(blocks.next().is_none(), "{input}");
    assert!(shell.contains("cargo"), "{shell}");
    // The JSON leaves the command out: the shell line shows it already.
    assert!(!json.contains("command"), "{json}");
    assert!(
        json.contains(r#"<span class="hl-string">&quot;timeout&quot;</span>"#),
        "{json}"
    );
    assert!(json.contains("120000"), "{json}");
    // Pretty-printed: each key on its own line.
    assert!(json.contains("\n  <span"), "{json}");
}

#[test]
fn a_command_without_other_fields_shows_the_shell_line_and_no_json_block() {
    // "Command only": the shell line shows the command, and no JSON block follows it.
    let html = finished_tool(r#"{"command":"sleep 1"}"#, "ok", COMPLETED);

    let input = &html[html.find("Input").unwrap()..html.find("Output").unwrap()];
    let mut blocks = input.split("<pre class=\"hl-code\">").skip(1);
    let shell = blocks.next().expect("shell block");
    assert!(shell.contains("sleep"), "{shell}");
    assert!(blocks.next().is_none(), "no JSON block: {input}");
}

#[test]
fn an_input_without_a_command_is_one_json_block() {
    let html = finished_tool(r#"{"path":"a.rs"}"#, "ok", COMPLETED);

    let input = &html[html.find("Input").unwrap()..html.find("Output").unwrap()];
    assert_eq!(
        input.matches("<pre class=\"hl-code\">").count(),
        1,
        "{input}"
    );
    // The one block is the JSON, its keys highlighted as strings.
    assert!(
        input.contains(r#"<span class="hl-string">&quot;path&quot;</span>"#),
        "{input}"
    );
}

#[test]
fn an_input_that_is_not_json_is_plain_escaped_text() {
    let html = finished_tool("not <json>", "ok", COMPLETED);

    assert!(html.contains("not &lt;json&gt;"), "{html}");
    let input = &html[html.find("Input").unwrap()..html.find("Output").unwrap()];
    assert!(!input.contains("<span class=\"hl-"), "{input}");
}

#[test]
fn a_call_with_a_diff_shows_its_diffs_and_output_but_no_input_or_result() {
    // Call c1 has input, text output, a diff and a raw result.
    let folder = fold(&every_kind()[..7]);
    let html = render_changed(&folder);

    let diff = &html[html.find("a.rs").unwrap()..];
    assert!(
        diff.contains("diff-del") && diff.contains("diff-add"),
        "{diff}"
    );
    assert!(diff.contains("\u{2212}2") && diff.contains("+1"), "{diff}");
    assert!(html.contains(">Output<"), "{html}");
    assert!(!html.contains(">Input<"), "{html}");
    assert!(!html.contains(">Result<"), "{html}");
}

#[test]
fn the_raw_result_of_a_call_without_a_diff_is_pretty_json() {
    let call = stored(
        1,
        "t1",
        json!({"toolCall": {"toolCallId": "c1", "title": "Run", "kind": "TOOL_KIND_EXECUTE",
            "status": COMPLETED, "rawInputJson": "{}", "rawOutputJson": "{\"exit\":0}"}}),
    );
    let html = render_changed(&fold(&[call]));

    assert!(html.contains(">Input<"), "{html}");
    let result = &html[html.find(">Result<").unwrap()..];
    assert!(
        result.contains(r#"<span class="hl-string">&quot;exit&quot;</span>"#),
        "{result}"
    );
}
