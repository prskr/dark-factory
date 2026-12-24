//! Webhook handling in the host: signature check, event acceptance, no network while parsing.

mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use df_core::webhooks::{CredentialFormat, ParsedEvent, SignatureScheme, WebhookEvent};
use df_core::{AuthorRole, ForgeClient, IntegrationError, ProjectId};
use df_plugins::{Capabilities, PluginEngine, PluginForgeClient, PluginHost, WebhookError};
use secrecy::SecretString;

const SECRET: &str = "test-secret";
const BODY: &[u8] = br#"{"action":"probe"}"#;

/// A client of `component`, with the webhook secret `secret` if there is one.
fn client_of(component: &[u8], secret: Option<&str>) -> anyhow::Result<PluginForgeClient> {
    let client = common::plugin_client(
        &PluginEngine::new()?,
        component,
        common::TOKEN,
        Duration::from_secs(30),
        64 << 20,
    )?;
    Ok(match secret {
        Some(secret) => client.with_webhook_secret(SecretString::from(secret)),
        None => client,
    })
}

fn webhook_client() -> anyhow::Result<PluginForgeClient> {
    client_of(&common::probe(), Some(SECRET))
}

fn signature(secret: &str, body: &[u8]) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
    hex::encode(ring::hmac::sign(&key, body))
}

fn headers(mode: &str, signature: &str) -> Vec<(String, String)> {
    vec![
        ("X-Probe-Mode".to_string(), mode.to_string()),
        ("X-Probe-Signature".to_string(), signature.to_string()),
    ]
}

#[tokio::test]
async fn correctly_signed_delivery_yields_the_parsed_events() -> anyhow::Result<()> {
    let events = webhook_client()?
        .handle_webhook(&headers("verify", &signature(SECRET, BODY)), BODY)
        .await?;

    assert_eq!(
        events,
        vec![ParsedEvent {
            repo_url: "https://forge.test/o/r".to_string(),
            event: WebhookEvent::CiFailed {
                head: "main".to_string(),
                check: "ci".to_string(),
                url: String::new(),
            },
        }]
    );
    Ok(())
}

#[tokio::test]
async fn wrong_or_empty_signature_is_unverified() -> anyhow::Result<()> {
    let client = webhook_client()?;
    for signature in [signature("other-secret", BODY), String::new()] {
        let result = client
            .handle_webhook(&headers("verify", &signature), BODY)
            .await;
        assert!(
            matches!(result, Err(WebhookError::Unverified)),
            "{result:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn signature_over_another_body_is_unverified() -> anyhow::Result<()> {
    let result = webhook_client()?
        .handle_webhook(&headers("verify", &signature(SECRET, b"other")), BODY)
        .await;
    assert!(
        matches!(result, Err(WebhookError::Unverified)),
        "{result:?}"
    );
    Ok(())
}

#[tokio::test]
async fn events_returned_without_verification_are_rejected() -> anyhow::Result<()> {
    let result = webhook_client()?
        .handle_webhook(&headers("skip", ""), BODY)
        .await;
    assert!(
        matches!(result, Err(WebhookError::Unverified)),
        "{result:?}"
    );
    Ok(())
}

#[tokio::test]
async fn http_request_while_parsing_fails_with_a_transport_error() -> anyhow::Result<()> {
    let result = webhook_client()?
        .handle_webhook(&headers("http", &signature(SECRET, BODY)), BODY)
        .await;
    assert!(
        matches!(
            result,
            Err(WebhookError::Failed(IntegrationError::Transport(_)))
        ),
        "{result:?}"
    );
    Ok(())
}

#[tokio::test]
async fn rejected_payload_is_invalid_input() -> anyhow::Result<()> {
    let result = webhook_client()?
        .handle_webhook(&headers("invalid", ""), BODY)
        .await;
    assert!(
        matches!(result, Err(WebhookError::InvalidInput(_))),
        "{result:?}"
    );
    Ok(())
}

#[tokio::test]
async fn plugin_without_webhook_secret_has_no_endpoint() -> anyhow::Result<()> {
    let result = client_of(&common::probe(), None)?
        .handle_webhook(&headers("verify", &signature(SECRET, BODY)), BODY)
        .await;
    assert!(matches!(result, Err(WebhookError::NotFound)), "{result:?}");
    Ok(())
}

#[tokio::test]
async fn router_exposes_a_webhook_secret_only_for_a_loaded_plugin_that_has_one()
-> anyhow::Result<()> {
    let with_secret = common::router(webhook_client()?, "https://forge.test/o/r")?;
    assert!(
        with_secret
            .client("forgejo")
            .is_some_and(|client| client.webhook_secret().is_some())
    );
    assert!(with_secret.client("github").is_none());
    let without_secret =
        common::router(client_of(&common::probe(), None)?, "https://forge.test/o/r")?;
    assert!(
        without_secret
            .client("forgejo")
            .is_some_and(|client| client.webhook_secret().is_none())
    );
    Ok(())
}

#[tokio::test]
async fn router_has_no_endpoint_for_an_unknown_plugin() -> anyhow::Result<()> {
    let router = common::router(webhook_client()?, "https://forge.test/o/r")?;
    let result = router
        .handle_webhook("github", &headers("verify", &signature(SECRET, BODY)), BODY)
        .await;
    assert!(matches!(result, Err(WebhookError::NotFound)), "{result:?}");
    let events = router
        .handle_webhook(
            "forgejo",
            &headers("verify", &signature(SECRET, BODY)),
            BODY,
        )
        .await?;
    assert_eq!(events.len(), 1);
    Ok(())
}

#[tokio::test]
async fn verify_is_false_outside_a_webhook_call() -> anyhow::Result<()> {
    let router = common::router(webhook_client()?, "https://forge.test/o/r")?;
    let issue = router.get_issue(&ProjectId::new(), 8).await?;
    assert_eq!(issue.body, "false");
    Ok(())
}

#[tokio::test]
async fn whoami_and_author_role_run_on_the_project_instance() -> anyhow::Result<()> {
    let router = common::router(client_of(&common::probe(), None)?, "https://forge.test/o/r")?;
    let project = ProjectId::new();
    assert_eq!(router.whoami(&project).await?, "probe-bot");
    assert_eq!(
        router.author_role(&project, "alice").await?,
        AuthorRole::Member
    );
    assert_eq!(
        router.author_role(&project, "mallory").await?,
        AuthorRole::Outside
    );
    Ok(())
}

/// A merged pull request recorded from Forgejo 15, signed with [`SECRET`].
const FORGEJO_HEADERS: &str =
    include_str!("../../../plugins/forgejo/tests/fixtures/webhooks/pull_request_merged.headers");
const FORGEJO_BODY: &[u8] =
    include_bytes!("../../../plugins/forgejo/tests/fixtures/webhooks/pull_request_merged.json");

fn recorded_headers() -> Vec<(String, String)> {
    FORGEJO_HEADERS
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.to_string(), value.trim().to_string()))
        .collect()
}

#[tokio::test]
async fn forgejo_component_verifies_and_parses_a_recorded_delivery() -> anyhow::Result<()> {
    let events = client_of(&common::forgejo(), Some(SECRET))?
        .handle_webhook(&recorded_headers(), FORGEJO_BODY)
        .await?;
    assert_eq!(
        events,
        vec![ParsedEvent {
            repo_url: "http://localhost:13000/peter/demo".to_string(),
            event: WebhookEvent::PullRequestClosed {
                number: 1,
                head: "factory/task/DF-1".to_string(),
                actor: "peter".to_string(),
                merged: true,
            },
        }]
    );
    Ok(())
}

#[tokio::test]
async fn forgejo_component_rejects_a_missing_or_altered_signature() -> anyhow::Result<()> {
    let client = client_of(&common::forgejo(), Some(SECRET))?;
    let without: Vec<_> = recorded_headers()
        .into_iter()
        .filter(|(key, _)| key != "X-Forgejo-Signature")
        .collect();
    let result = client.handle_webhook(&without, FORGEJO_BODY).await;
    assert!(
        matches!(result, Err(WebhookError::Unverified)),
        "{result:?}"
    );
    let mut altered = FORGEJO_BODY.to_vec();
    altered.push(b' ');
    let result = client.handle_webhook(&recorded_headers(), &altered).await;
    assert!(
        matches!(result, Err(WebhookError::Unverified)),
        "{result:?}"
    );
    Ok(())
}

/// GitHub's example payload of a closed pull request (`octokit/webhooks`).
const GITHUB_CLOSED: &[u8] =
    include_bytes!("../../../plugins/github/tests/fixtures/webhooks/pull_request_closed.json");

fn github_headers(event: &str, signature: &str) -> Vec<(String, String)> {
    vec![
        ("X-GitHub-Event".to_string(), event.to_string()),
        (
            "X-Hub-Signature-256".to_string(),
            format!("sha256={signature}"),
        ),
    ]
}

#[tokio::test]
async fn github_component_accepts_the_documented_test_signature() -> anyhow::Result<()> {
    // Test values from GitHub's "Validating webhook deliveries".
    let client = client_of(&common::github(), Some("It's a Secret to Everybody"))?;
    let headers = github_headers(
        "ping",
        "757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17",
    );
    let events = client.handle_webhook(&headers, b"Hello, World!").await?;
    assert!(events.is_empty(), "{events:?}");
    let result = client.handle_webhook(&headers, b"Hello, World?").await;
    assert!(
        matches!(result, Err(WebhookError::Unverified)),
        "{result:?}"
    );
    Ok(())
}

#[tokio::test]
async fn github_component_verifies_and_parses_a_signed_example_delivery() -> anyhow::Result<()> {
    let client = client_of(&common::github(), Some(SECRET))?;
    let events = client
        .handle_webhook(
            &github_headers("pull_request", &signature(SECRET, GITHUB_CLOSED)),
            GITHUB_CLOSED,
        )
        .await?;
    assert_eq!(
        events,
        vec![ParsedEvent {
            repo_url: "https://github.com/Codertocat/Hello-World".to_string(),
            event: WebhookEvent::PullRequestClosed {
                number: 2,
                head: "changes".to_string(),
                actor: "Codertocat".to_string(),
                merged: false,
            },
        }]
    );
    let legacy_only = vec![
        ("X-GitHub-Event".to_string(), "pull_request".to_string()),
        ("X-Hub-Signature".to_string(), "sha1=00".to_string()),
    ];
    let result = client.handle_webhook(&legacy_only, GITHUB_CLOSED).await;
    assert!(
        matches!(result, Err(WebhookError::Unverified)),
        "{result:?}"
    );
    Ok(())
}

fn hmac_scheme(header: &str, prefix: &str) -> SignatureScheme {
    SignatureScheme::HmacSha256 {
        header: header.to_string(),
        prefix: prefix.to_string(),
    }
}

#[test]
fn the_forge_plugins_declare_their_signature_scheme() -> anyhow::Result<()> {
    let github = client_of(&common::github(), Some(SECRET))?;
    assert_eq!(
        github.signature_scheme(),
        Some(&hmac_scheme("X-Hub-Signature-256", "sha256="))
    );
    let forgejo = client_of(&common::forgejo(), Some(SECRET))?;
    assert_eq!(
        forgejo.signature_scheme(),
        Some(&hmac_scheme("X-Forgejo-Signature", ""))
    );
    Ok(())
}

/// The plugin's `handle-webhook` reads exactly what its scheme declares: a delivery signed that
/// way passes, one with the signature only in `other` does not.
async fn assert_scheme_matches_the_check(
    component: &[u8],
    event: (&str, &str),
    body: &[u8],
    other: &str,
) -> anyhow::Result<()> {
    let client = client_of(component, Some(SECRET))?;
    let Some(SignatureScheme::HmacSha256 { header, prefix }) = client.signature_scheme() else {
        anyhow::bail!("not an HMAC plugin: {:?}", client.signature_scheme());
    };
    let delivery = |name: &str| {
        vec![
            (event.0.to_string(), event.1.to_string()),
            (
                name.to_string(),
                format!(" {prefix}{} ", signature(SECRET, body)),
            ),
        ]
    };
    client
        .handle_webhook(&delivery(&header.to_ascii_lowercase()), body)
        .await?;
    let result = client.handle_webhook(&delivery(other), body).await;
    assert!(
        matches!(result, Err(WebhookError::Unverified)),
        "{result:?}"
    );
    Ok(())
}

#[tokio::test]
async fn github_scheme_matches_the_signature_check_of_the_plugin() -> anyhow::Result<()> {
    assert_scheme_matches_the_check(
        &common::github(),
        ("X-GitHub-Event", "pull_request"),
        GITHUB_CLOSED,
        "X-Hub-Signature",
    )
    .await
}

#[tokio::test]
async fn forgejo_scheme_matches_the_signature_check_of_the_plugin() -> anyhow::Result<()> {
    assert_scheme_matches_the_check(
        &common::forgejo(),
        ("X-Forgejo-Event", "pull_request"),
        FORGEJO_BODY,
        "X-Gitea-Signature",
    )
    .await
}

fn load_error(component: &[u8], scheme: &str) -> String {
    let settings = BTreeMap::from([("probe-signature-scheme".to_string(), scheme.to_string())]);
    let engine = PluginEngine::new().expect("engine");
    PluginHost::from_bytes_with_settings(
        &engine,
        "tracker",
        component,
        Duration::from_secs(30),
        64 << 20,
        &settings,
    )
    .err()
    .expect("the plugin is refused")
    .to_string()
}

#[test]
fn an_empty_signature_header_refuses_the_load_naming_the_plugin() {
    let error = load_error(&common::probe(), "empty-header");
    assert!(
        error.contains("`tracker`") && error.contains("empty header"),
        "{error}"
    );
}

#[test]
fn a_plugin_built_before_the_export_is_refused_naming_plugin_and_export() {
    // What an older component exports: `webhooks` without `signature-scheme`.
    let old = br#"(component
        (instance $empty)
        (export "darkfactory:integrations/pull-requests@0.1.0" (instance $empty))
        (export "darkfactory:integrations/webhooks@0.1.0" (instance $empty)))"#;
    let error = load_error(old, "hmac");
    assert!(
        error.contains("`tracker`") && error.contains("`signature-scheme`"),
        "{error}"
    );
}

fn static_client(scheme: &str, secret: &str) -> anyhow::Result<PluginForgeClient> {
    Ok(common::probe_client(scheme)?.with_webhook_secret(SecretString::from(secret)))
}

fn delivery(mode: &str, header: Option<(&str, &str)>) -> Vec<(String, String)> {
    let mut headers = vec![("x-probe-mode".to_string(), mode.to_string())];
    headers.extend(header.map(|(name, value)| (name.to_string(), value.to_string())));
    headers
}

#[test]
fn the_probe_declares_a_static_credential_scheme() -> anyhow::Result<()> {
    assert_eq!(
        static_client("static-basic", SECRET)?.signature_scheme(),
        Some(&SignatureScheme::StaticCredential {
            header: "Authorization".to_string(),
            format: CredentialFormat::Basic,
        })
    );
    Ok(())
}

#[tokio::test]
async fn a_correct_basic_credential_reaches_the_plugin_without_its_header() -> anyhow::Result<()> {
    let value = format!("basic {}", BASE64.encode("df:pa55"));
    let events = static_client("static-basic", "df:pa55")?
        .handle_webhook(&delivery("headers", Some(("Authorization", &value))), BODY)
        .await?;
    let [event] = events.as_slice() else {
        anyhow::bail!("{events:?}");
    };
    assert!(
        matches!(&event.event, WebhookEvent::CiFailed { check, .. } if check == "x-probe-mode"),
        "{event:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_wrong_or_missing_static_credential_never_reaches_the_plugin() -> anyhow::Result<()> {
    let wrong_password = format!("Basic {}", BASE64.encode("df:pa56"));
    for (scheme, header) in [
        ("static-raw", Some(("X-Probe-Token", "other-token"))),
        ("static-raw", None),
        (
            "static-basic",
            Some(("Authorization", wrong_password.as_str())),
        ),
        ("static-basic", None),
    ] {
        // Mode `invalid` answers `invalid-input`, so a plugin call would show.
        let result = static_client(scheme, "df:pa55")?
            .handle_webhook(&delivery("invalid", header), BODY)
            .await;
        assert!(
            matches!(result, Err(WebhookError::Unverified)),
            "{scheme} {header:?}: {result:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_correct_raw_token_is_accepted_trimmed() -> anyhow::Result<()> {
    let events = static_client("static-raw", "t0ken")?
        .handle_webhook(&delivery("skip", Some(("x-probe-token", " t0ken "))), BODY)
        .await?;
    assert_eq!(events.len(), 1);
    Ok(())
}

#[tokio::test]
async fn a_delivery_the_receiver_checked_reaches_only_a_static_credential_plugin()
-> anyhow::Result<()> {
    // The receiver removed the header; the host must not ask for it.
    let events = static_client("static-raw", "t0ken")?
        .handle_preverified_webhook(&delivery("skip", None), BODY)
        .await?;
    assert_eq!(events.len(), 1);

    let hmac = webhook_client()?
        .handle_preverified_webhook(&delivery("skip", None), BODY)
        .await;
    assert!(matches!(hmac, Err(WebhookError::Unverified)), "{hmac:?}");
    Ok(())
}

#[test]
fn component_importing_the_signature_check_loads_with_webhooks() -> anyhow::Result<()> {
    let host = PluginHost::from_bytes(
        &PluginEngine::new()?,
        "probe",
        &common::probe(),
        Duration::from_secs(30),
        64 << 20,
    )?;
    assert_eq!(
        host.capabilities(),
        Capabilities {
            pull_requests: true,
            issues: true,
            webhooks: true,
            ci: true,
            contents: true,
        }
    );
    Ok(())
}
