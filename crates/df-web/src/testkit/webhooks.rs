//! Fakes of the webhook endpoints and of a configured webhook receiver.

use std::collections::BTreeMap;

use df_core::webhooks::{CredentialFormat, SignatureScheme};
use secrecy::SecretString;

use crate::webhook_receiver::ReceiverSettings;
use crate::webhooks::{Origin, Outcome, WebhookIngest, WebhookSetup};

/// The webhook endpoints of the plugins by name: how far each is set up and its secret.
#[derive(Debug, Clone, Default)]
pub(crate) struct FakeWebhooks(BTreeMap<String, (WebhookSetup, Option<String>)>);

impl FakeWebhooks {
    /// `plugin` accepts deliveries signed with `secret`.
    pub(crate) fn ready(plugin: &str, secret: &str) -> Self {
        Self::with(plugin, WebhookSetup::Ready, Some(secret))
    }

    pub(crate) fn with(plugin: &str, setup: WebhookSetup, secret: Option<&str>) -> Self {
        Self(BTreeMap::from([(
            plugin.to_string(),
            (setup, secret.map(str::to_string)),
        )]))
    }
}

#[async_trait::async_trait]
impl WebhookIngest for FakeWebhooks {
    fn is_loaded(&self, plugin: &str) -> bool {
        self.0.contains_key(plugin)
    }

    fn setup(&self, plugin: &str) -> WebhookSetup {
        self.0
            .get(plugin)
            .map_or(WebhookSetup::NotLoaded, |(setup, _)| *setup)
    }

    fn secret(&self, plugin: &str) -> Option<SecretString> {
        self.0
            .get(plugin)
            .and_then(|(_, secret)| secret.clone())
            .map(SecretString::from)
    }

    /// A secret with a colon is a `basic` credential.
    fn signature_scheme(&self, plugin: &str) -> Option<SignatureScheme> {
        let basic = self.0.get(plugin)?.1.as_ref()?.contains(':');
        basic.then(|| SignatureScheme::StaticCredential {
            header: "Authorization".into(),
            format: CredentialFormat::Basic,
        })
    }

    async fn ingest(
        &self,
        _plugin: &str,
        _headers: &[(String, String)],
        _body: &[u8],
        _origin: &Origin,
    ) -> Outcome {
        Outcome::Applied
    }
}

/// A configured webhook receiver that routes `github`.
pub(crate) fn receiver_settings() -> ReceiverSettings {
    ReceiverSettings {
        id: "df-edge-1".into(),
        address: url::Url::parse("https://hooks.internal:8443").unwrap(),
        public_url: Some(url::Url::parse("https://hooks.example.org").unwrap()),
        retention: jiff::SignedDuration::from_hours(168),
        public_key: "-----BEGIN PUBLIC KEY-----\nMHY=\n-----END PUBLIC KEY-----\n".into(),
        routes: BTreeMap::from([(
            "github".into(),
            SignatureScheme::HmacSha256 {
                header: "X-Hub-Signature-256".into(),
                prefix: "sha256=".into(),
            },
        )]),
    }
}
