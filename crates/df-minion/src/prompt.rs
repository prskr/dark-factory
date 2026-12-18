//! Prompt framing (factory-minion design D4): the untrusted input goes into the user message
//! only, between delimiters with a random nonce, and the system prompt says it is data.

use crate::jobs::JobKind;

/// The system prompt and the user message of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Framed {
    pub(crate) instructions: String,
    pub(crate) input: String,
}

/// Frames `input` for `kind` with the job's `instructions`: the input is cut to the cap of the
/// kind and wrapped in `<data-NONCE>` tags, with a nonce that does not occur in it. `nonce` makes
/// one candidate per call.
pub(crate) fn frame(
    kind: JobKind,
    instructions: &str,
    input: &str,
    mut nonce: impl FnMut() -> String,
) -> Framed {
    let input = cut(input, kind.input_cap());
    let nonce = loop {
        let candidate = nonce();
        if !input.contains(&candidate) {
            break candidate;
        }
    };
    let framing = include_str!("../prompts/data-framing.md")
        .trim_end()
        .replace("{nonce}", &nonce);
    let instructions = format!("{instructions}\n\n{framing}");
    Framed {
        instructions,
        input: format!("<data-{nonce}>\n{input}\n</data-{nonce}>"),
    }
}

/// The user message of the retry: the first one, the previous answer and its exact length, and the
/// length to shorten it to. The shorter target leaves a margin below `limit`.
pub(crate) fn shorten_input(
    framed_input: &str,
    previous: &str,
    chars: usize,
    limit: usize,
) -> String {
    let target = limit / 10 * 9;
    format!(
        "{framed_input}\n\nYour previous answer:\n{previous}\n\nYour previous answer has {chars} \
         characters. Shorten it to at most {target} characters, without losing the main points. \
         Answer with the shortened text only."
    )
}

/// A random nonce of 16 hexadecimal characters.
pub(crate) fn random_nonce() -> String {
    let mut bytes = [0_u8; 8];
    // The system's random source does not fail in practice; a fixed nonce would only weaken the
    // framing (the input is still checked not to contain it), so the call goes on without.
    if getrandom::fill(&mut bytes).is_err() {
        bytes = uuid::Uuid::now_v7().as_bytes()[8..]
            .try_into()
            .unwrap_or_default();
    }
    format!("{:016x}", u64::from_be_bytes(bytes))
}

/// `text` cut to at most `max_bytes`, on a character boundary.
pub(crate) fn cut(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default()
}

#[cfg(test)]
mod tests;
