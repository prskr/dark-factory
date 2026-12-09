//! The request body and the output-text reader of a `Complete` call, one pair per wire API
//! (factory-minion design D2): non-streaming, no tools, and only the output text is read.

use df_core::model_provider::WireApi;
use serde_json::{Value, json};

/// What the caller of `Complete` asked for, with the route's model and reasoning effort.
pub(super) struct Request<'a> {
    pub model: &'a str,
    pub instructions: &'a str,
    pub input: &'a str,
    /// The ceiling after it was lowered to the model's own limit.
    pub max_output_tokens: u32,
    pub reasoning_effort: Option<&'a str>,
}

/// The output text of a response.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Output {
    pub text: String,
    /// The model stopped at the output limit.
    pub truncated: bool,
}

/// The response is not JSON of the shape of its wire API.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Unreadable;

/// The path the request goes to, below the upstream base URL.
pub(super) const fn path(api: WireApi) -> &'static str {
    match api {
        WireApi::AnthropicMessages => "/v1/messages",
        WireApi::OpenAiChat => "/v1/chat/completions",
        WireApi::OpenAiResponses => "/v1/responses",
    }
}

/// The JSON body. The reasoning effort is sent as given; a `thinking` parameter never.
pub(super) fn body(api: WireApi, request: &Request<'_>) -> Value {
    let mut body = match api {
        WireApi::AnthropicMessages => json!({
            "model": request.model,
            "system": request.instructions,
            "messages": [{"role": "user", "content": request.input}],
            "max_tokens": request.max_output_tokens,
        }),
        WireApi::OpenAiChat => json!({
            "model": request.model,
            "messages": [
                {"role": "system", "content": request.instructions},
                {"role": "user", "content": request.input},
            ],
            "max_completion_tokens": request.max_output_tokens,
        }),
        WireApi::OpenAiResponses => json!({
            "model": request.model,
            "instructions": request.instructions,
            "input": request.input,
            "max_output_tokens": request.max_output_tokens,
            "store": false,
        }),
    };
    if let (Some(effort), Some(fields)) = (request.reasoning_effort, body.as_object_mut()) {
        let (name, value) = match api {
            WireApi::AnthropicMessages => ("output_config", json!({ "effort": effort })),
            WireApi::OpenAiChat => ("reasoning_effort", json!(effort)),
            WireApi::OpenAiResponses => ("reasoning", json!({ "effort": effort })),
        };
        fields.insert(name.into(), value);
    }
    body
}

/// The output text of `response` and whether the model stopped at the limit. Thinking and
/// reasoning blocks are left out.
pub(super) fn read(api: WireApi, response: &[u8]) -> Result<Output, Unreadable> {
    let json: Value = serde_json::from_slice(response).map_err(|_invalid| Unreadable)?;
    match api {
        WireApi::AnthropicMessages => anthropic(&json),
        WireApi::OpenAiChat => chat(&json),
        WireApi::OpenAiResponses => responses(&json),
    }
}

fn anthropic(json: &Value) -> Result<Output, Unreadable> {
    let content = json
        .get("content")
        .and_then(Value::as_array)
        .ok_or(Unreadable)?;
    Ok(Output {
        text: text_of(content, "text"),
        truncated: json.get("stop_reason").and_then(Value::as_str) == Some("max_tokens"),
    })
}

fn chat(json: &Value) -> Result<Output, Unreadable> {
    let choice = json
        .get("choices")
        .and_then(|choices| choices.get(0))
        .ok_or(Unreadable)?;
    let text = match choice.pointer("/message/content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => text_of(parts, "text"),
        Some(Value::Null) | None => String::new(),
        Some(_) => return Err(Unreadable),
    };
    Ok(Output {
        text,
        truncated: choice.get("finish_reason").and_then(Value::as_str) == Some("length"),
    })
}

fn responses(json: &Value) -> Result<Output, Unreadable> {
    let output = json
        .get("output")
        .and_then(Value::as_array)
        .ok_or(Unreadable)?;
    let text = output
        .iter()
        .filter_map(|item| item.get("content").and_then(Value::as_array))
        .map(|content| text_of(content, "output_text"))
        .collect();
    let incomplete = json.get("status").and_then(Value::as_str) == Some("incomplete")
        && json
            .pointer("/incomplete_details/reason")
            .and_then(Value::as_str)
            == Some("max_output_tokens");
    Ok(Output {
        text,
        truncated: incomplete,
    })
}

/// The `text` of the blocks of `kind`, concatenated.
fn text_of(blocks: &[Value], kind: &str) -> String {
    blocks
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some(kind))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect()
}

#[cfg(test)]
mod tests;
