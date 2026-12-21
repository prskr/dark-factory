use serde_json::json;

use super::*;

fn request(effort: Option<&str>) -> Request<'_> {
    Request {
        model: "m-1",
        instructions: "Write a title.",
        input: "the data",
        max_output_tokens: 2048,
        reasoning_effort: effort,
    }
}

#[test]
fn anthropic_messages_get_system_one_user_message_and_max_tokens() {
    let body = body(WireApi::AnthropicMessages, &request(None));

    assert_eq!(
        body,
        json!({
            "model": "m-1",
            "system": "Write a title.",
            "messages": [{"role": "user", "content": "the data"}],
            "max_tokens": 2048,
        })
    );
}

#[test]
fn chat_completions_get_a_system_and_a_user_message_and_max_completion_tokens() {
    let body = body(WireApi::OpenAiChat, &request(None));

    assert_eq!(
        body,
        json!({
            "model": "m-1",
            "messages": [
                {"role": "system", "content": "Write a title."},
                {"role": "user", "content": "the data"},
            ],
            "max_completion_tokens": 2048,
        })
    );
}

#[test]
fn responses_are_not_stored_and_have_instructions_and_input() {
    let body = body(WireApi::OpenAiResponses, &request(None));

    assert_eq!(
        body,
        json!({
            "model": "m-1",
            "instructions": "Write a title.",
            "input": "the data",
            "max_output_tokens": 2048,
            "store": false,
        })
    );
}

#[test]
fn no_wire_api_gets_tools_streaming_or_thinking() {
    for api in [
        WireApi::AnthropicMessages,
        WireApi::OpenAiChat,
        WireApi::OpenAiResponses,
    ] {
        let body = body(api, &request(Some("low")));
        for field in ["tools", "stream", "thinking"] {
            assert!(body.get(field).is_none(), "{api}: {field}");
        }
    }
}

#[test]
fn the_reasoning_effort_is_sent_unchanged_in_the_field_of_the_wire_api() {
    let anthropic = body(WireApi::AnthropicMessages, &request(Some("low")));
    let chat = body(WireApi::OpenAiChat, &request(Some("low")));
    let responses = body(WireApi::OpenAiResponses, &request(Some("minimal")));

    assert_eq!(anthropic["output_config"], json!({"effort": "low"}));
    assert_eq!(chat["reasoning_effort"], "low");
    assert_eq!(responses["reasoning"], json!({"effort": "minimal"}));
}

#[test]
fn without_an_effort_no_reasoning_field_is_sent() {
    for api in [
        WireApi::AnthropicMessages,
        WireApi::OpenAiChat,
        WireApi::OpenAiResponses,
    ] {
        let body = body(api, &request(None));
        for field in ["reasoning", "reasoning_effort", "output_config"] {
            assert!(body.get(field).is_none(), "{api}: {field}");
        }
    }
}

fn read_json(api: WireApi, value: &Value) -> Result<Output, Unreadable> {
    read(api, value.to_string().as_bytes())
}

#[test]
fn text_blocks_of_an_anthropic_answer_are_joined_and_thinking_is_ignored() {
    let answer = json!({
        "content": [
            {"type": "thinking", "thinking": "hmm", "signature": "x"},
            {"type": "text", "text": "Fix "},
            {"type": "text", "text": "login"},
        ],
        "stop_reason": "end_turn",
    });

    let output = read_json(WireApi::AnthropicMessages, &answer).unwrap();

    assert_eq!(
        output,
        Output {
            text: "Fix login".into(),
            truncated: false
        }
    );
}

#[test]
fn an_anthropic_answer_after_max_tokens_is_truncated() {
    let answer = json!({"content": [], "stop_reason": "max_tokens"});

    let output = read_json(WireApi::AnthropicMessages, &answer).unwrap();

    assert!(output.truncated);
    assert_eq!(output.text, "");
}

#[test]
fn the_message_of_the_first_chat_choice_is_the_text_and_length_means_truncated() {
    let answer =
        json!({"choices": [{"message": {"content": "Fix login"}, "finish_reason": "stop"}]});
    let cut = json!({"choices": [{"message": {"content": "Fix"}, "finish_reason": "length"}]});

    assert_eq!(
        read_json(WireApi::OpenAiChat, &answer).unwrap().text,
        "Fix login"
    );
    assert!(read_json(WireApi::OpenAiChat, &cut).unwrap().truncated);
}

#[test]
fn a_chat_answer_after_reasoning_output_is_read_from_the_content() {
    let answer = json!({"choices": [{
        "message": {"role": "assistant", "content": "Fix login", "reasoning_content": "thinking..."},
        "finish_reason": "stop"
    }]});

    assert_eq!(
        read_json(WireApi::OpenAiChat, &answer).unwrap().text,
        "Fix login"
    );
}

#[test]
fn a_chat_answer_with_no_content_has_no_text() {
    let answer = json!({"choices": [{"message": {"content": null}, "finish_reason": "length"}]});

    let output = read_json(WireApi::OpenAiChat, &answer).unwrap();

    assert_eq!(
        output,
        Output {
            text: String::new(),
            truncated: true
        }
    );
}

#[test]
fn a_mistral_answer_with_thinking_chunks_yields_only_the_text() {
    // The shape api.mistral.ai answers with (design D10): `content` is a list of chunks, the
    // reasoning in a `thinking` chunk.
    let answer = json!({"choices": [{
        "message": {
            "role": "assistant",
            "content": [
                {"type": "thinking", "thinking": [{"type": "text", "text": "hmm"}]},
                {"type": "text", "text": "Fix login"},
            ],
        },
        "finish_reason": "stop",
    }]});

    let output = read_json(WireApi::OpenAiChat, &answer).unwrap();

    assert_eq!(
        output,
        Output {
            text: "Fix login".into(),
            truncated: false
        }
    );
}

#[test]
fn a_thinking_only_mistral_answer_at_the_limit_is_truncated_with_empty_text() {
    let answer = json!({"choices": [{
        "message": {
            "role": "assistant",
            "content": [{"type": "thinking", "thinking": [{"type": "text", "text": "hmm"}]}],
        },
        "finish_reason": "length",
    }]});

    let output = read_json(WireApi::OpenAiChat, &answer).unwrap();

    assert_eq!(
        output,
        Output {
            text: String::new(),
            truncated: true
        }
    );
}

#[test]
fn output_text_items_of_a_responses_answer_are_joined_and_reasoning_items_are_ignored() {
    let answer = json!({
        "status": "completed",
        "output": [
            {"type": "reasoning", "summary": []},
            {"type": "message", "content": [{"type": "output_text", "text": "Fix login"}]},
        ],
    });

    let output = read_json(WireApi::OpenAiResponses, &answer).unwrap();

    assert_eq!(
        output,
        Output {
            text: "Fix login".into(),
            truncated: false
        }
    );
}

#[test]
fn an_incomplete_responses_answer_is_truncated_only_for_max_output_tokens() {
    let at_limit = json!({
        "status": "incomplete",
        "incomplete_details": {"reason": "max_output_tokens"},
        "output": [],
    });
    let filtered = json!({
        "status": "incomplete",
        "incomplete_details": {"reason": "content_filter"},
        "output": [],
    });

    assert!(
        read_json(WireApi::OpenAiResponses, &at_limit)
            .unwrap()
            .truncated
    );
    assert!(
        !read_json(WireApi::OpenAiResponses, &filtered)
            .unwrap()
            .truncated
    );
}

#[test]
fn a_body_that_is_not_the_shape_of_its_wire_api_is_unreadable() {
    assert_eq!(
        read(WireApi::AnthropicMessages, b"not json"),
        Err(Unreadable)
    );
    assert_eq!(
        read_json(WireApi::AnthropicMessages, &json!({"id": "x"})),
        Err(Unreadable)
    );
    assert_eq!(
        read_json(WireApi::OpenAiChat, &json!({"choices": []})),
        Err(Unreadable)
    );
    assert_eq!(
        read_json(WireApi::OpenAiResponses, &json!({"id": "x"})),
        Err(Unreadable)
    );
}
