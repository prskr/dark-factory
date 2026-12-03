//! In-memory fake of [`TokenEndpoint`] for tests of the code that refreshes grants.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use df_core::testing::Gate;
use secrecy::{ExposeSecret, SecretString};

use super::{ClientAuth, RefreshRequest, TokenEndpoint, TokenEndpointError, TokenResponse};

/// A request the fake received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub endpoint: String,
    pub client_id: String,
    /// `none`, `basic:<secret>` or `post:<secret>`.
    pub auth: String,
    pub refresh_token: String,
    pub resource: Option<String>,
}

#[derive(Default)]
struct State {
    answers: VecDeque<Result<TokenResponse, TokenEndpointError>>,
    calls: Vec<Call>,
    gate: Option<Gate>,
}

/// Answers each refresh from a queue, after it passed an optional gate, and records it.
#[derive(Clone, Default)]
pub struct FakeTokenEndpoint {
    state: Arc<Mutex<State>>,
}

impl FakeTokenEndpoint {
    pub fn new() -> Self {
        Self::default()
    }

    /// The next answer.
    pub fn push(&self, answer: Result<TokenResponse, TokenEndpointError>) {
        self.state.lock().expect("lock").answers.push_back(answer);
    }

    /// The next answer is a token response with `expires_in` seconds.
    pub fn push_token(&self, access: &str, refresh: Option<&str>, expires_in: Option<u64>) {
        self.push(Ok(TokenResponse {
            access_token: SecretString::from(access),
            refresh_token: refresh.map(SecretString::from),
            expires_in,
            scopes: None,
        }));
    }

    /// The next answer is an HTTP error.
    pub fn push_status(&self, status: u16, error: Option<&str>) {
        self.push(Err(TokenEndpointError::Status {
            status,
            error: error.map(str::to_owned),
        }));
    }

    /// Every later request waits at the returned gate until the test releases it.
    pub fn hold(&self) -> Gate {
        let gate = Gate::default();
        self.state.lock().expect("lock").gate = Some(gate.clone());
        gate
    }

    pub fn calls(&self) -> Vec<Call> {
        self.state.lock().expect("lock").calls.clone()
    }
}

#[async_trait]
impl TokenEndpoint for FakeTokenEndpoint {
    async fn refresh(
        &self,
        request: &RefreshRequest<'_>,
    ) -> Result<TokenResponse, TokenEndpointError> {
        let gate = {
            let mut state = self.state.lock().expect("lock");
            state.calls.push(Call {
                endpoint: request.endpoint.to_owned(),
                client_id: request.client_id.to_owned(),
                auth: match &request.auth {
                    ClientAuth::None => "none".to_owned(),
                    ClientAuth::Basic(secret) => format!("basic:{}", secret.expose_secret()),
                    ClientAuth::Post(secret) => format!("post:{}", secret.expose_secret()),
                },
                refresh_token: request.refresh_token.expose_secret().to_owned(),
                resource: request.resource.map(str::to_owned),
            });
            state.gate.clone()
        };
        if let Some(gate) = gate {
            gate.hold().await;
        }
        self.state
            .lock()
            .expect("lock")
            .answers
            .pop_front()
            .unwrap_or(Err(TokenEndpointError::Status {
                status: 500,
                error: None,
            }))
    }
}
