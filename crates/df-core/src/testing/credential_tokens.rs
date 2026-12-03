//! In-memory fake of [`CredentialTokens`].

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use secrecy::{ExposeSecret, SecretString};

use crate::ids::CredentialRefId;
use crate::seams::{CredentialRef, CredentialToken, CredentialTokenError, CredentialTokens};

/// A call recorded by [`FakeCredentialTokens`]. Never holds a token's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenCall {
    Token(CredentialRefId),
    /// `was_current`: the rejected value is the one the fake handed out last for the credential.
    Reject {
        credential: CredentialRefId,
        was_current: bool,
    },
}

#[derive(Default)]
struct State {
    answers: HashMap<CredentialRefId, VecDeque<Result<CredentialToken, CredentialTokenError>>>,
    last_handed_out: HashMap<CredentialRefId, String>,
    calls: Vec<TokenCall>,
}

/// Answers [`CredentialTokens::token`] per credential id from a queue: each call takes the next
/// answer, the last one repeats. A credential without an answer fails as invalid.
#[derive(Clone, Default)]
pub struct FakeCredentialTokens {
    state: Arc<Mutex<State>>,
}

impl FakeCredentialTokens {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends an answer for `credential`.
    pub fn push(
        &self,
        credential: CredentialRefId,
        answer: Result<CredentialToken, CredentialTokenError>,
    ) {
        self.state
            .lock()
            .expect("lock poisoned")
            .answers
            .entry(credential)
            .or_default()
            .push_back(answer);
    }

    /// Appends a fixed token (no expiry, no bot login) for `credential`.
    pub fn push_fixed(&self, credential: CredentialRefId, value: &str) {
        self.push(credential, Ok(fixed(value)));
    }

    pub fn calls(&self) -> Vec<TokenCall> {
        self.state.lock().expect("lock poisoned").calls.clone()
    }

    /// How many times `token` was called for `credential`.
    pub fn token_calls(&self, credential: CredentialRefId) -> usize {
        self.calls()
            .iter()
            .filter(|call| **call == TokenCall::Token(credential))
            .count()
    }

    /// How many times `reject` was called for `credential`.
    pub fn reject_calls(&self, credential: CredentialRefId) -> usize {
        self.calls()
            .iter()
            .filter(
                |call| matches!(call, TokenCall::Reject { credential: c, .. } if *c == credential),
            )
            .count()
    }
}

/// A fixed token with the given value.
pub fn fixed(value: &str) -> CredentialToken {
    CredentialToken {
        value: SecretString::from(value),
        expires_at: None,
        git_username: None,
        bot_login: None,
    }
}

#[async_trait]
impl CredentialTokens for FakeCredentialTokens {
    async fn token(
        &self,
        credential: &CredentialRef,
    ) -> Result<CredentialToken, CredentialTokenError> {
        let mut state = self.state.lock().expect("lock poisoned");
        state.calls.push(TokenCall::Token(credential.id));
        let answer = match state.answers.get_mut(&credential.id) {
            Some(queue) if queue.len() > 1 => queue.pop_front(),
            Some(queue) => queue.front().cloned(),
            None => None,
        }
        .unwrap_or_else(|| {
            Err(CredentialTokenError::Invalid {
                credential: credential.name.clone(),
                reason: "no answer set in the fake".into(),
            })
        });
        if let Ok(token) = &answer {
            state
                .last_handed_out
                .insert(credential.id, token.value.expose_secret().to_owned());
        }
        answer
    }

    async fn reject(&self, credential: &CredentialRef, rejected: &SecretString) {
        let mut state = self.state.lock().expect("lock poisoned");
        let was_current = state
            .last_handed_out
            .get(&credential.id)
            .is_some_and(|last| last == rejected.expose_secret());
        state.calls.push(TokenCall::Reject {
            credential: credential.id,
            was_current,
        });
    }
}
