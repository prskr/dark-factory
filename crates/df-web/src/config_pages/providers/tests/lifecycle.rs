//! Tests of creating, validating and deleting model providers.

use axum::http::StatusCode;

use super::{credential, provider_form, stored};
use crate::testkit::{TestApp, header_str, seed, seed_provider, text};

#[tokio::test]
async fn creating_a_provider_sends_the_browser_to_its_page_and_personas_can_select_it() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let credential = credential(&app, "anthropic-key").await;

    let response = app
        .post(
            "/model-providers",
            &provider_form(&credential, &[]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let id = stored(&app, "Anthropic work").await;
    assert_eq!(
        header_str(&response, "hx-location"),
        format!("/model-providers/{id}")
    );
    assert_eq!(header_str(&response, "hx-trigger"), "");
    let html = text(app.get("/model-providers", &cookie).await).await;
    assert!(html.contains("Anthropic work") && html.contains("Anthropic Messages"));
    let apis: Vec<(String, String)> =
        sqlx::query_as("SELECT wire_api, upstream_url FROM model_provider_apis")
            .fetch_all(&app.pool)
            .await
            .unwrap();
    assert_eq!(
        apis,
        [(
            "anthropic-messages".to_string(),
            "https://api.anthropic.com".to_string()
        )]
    );
    let persona_form = text(app.get_htmx("/personas/new", &cookie).await).await;
    assert!(persona_form.contains("Anthropic work"), "{persona_form}");
    let audit: Vec<serde_json::Value> =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'model_provider.create'")
            .fetch_all(&app.pool)
            .await
            .unwrap();
    assert_eq!(audit[0]["after"]["scheme"], "x-api-key");
}

#[tokio::test]
async fn a_provider_created_without_a_kind_is_stored_as_generic() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let credential = credential(&app, "k").await;

    let response = app
        .post(
            "/model-providers",
            &provider_form(&credential, &[]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let kind: String =
        sqlx::query_scalar("SELECT kind FROM model_providers WHERE name = 'Anthropic work'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(kind, "generic");
}

#[tokio::test]
async fn a_mistral_provider_with_another_wire_api_is_rejected_below_the_api_rows() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let credential = credential(&app, "k").await;
    let body = provider_form(
        &credential,
        &[
            ("kind", "mistral"),
            ("api_anthropic_messages", ""),
            ("api_openai_chat", "on"),
            ("url_openai_chat", "https://api.mistral.ai"),
            ("api_openai_responses", "on"),
            ("url_openai_responses", "https://api.mistral.ai"),
        ],
    );

    let response = app.post("/model-providers", &body, &cookie).await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    let message = "A Mistral provider offers only OpenAI Chat Completions. Uncheck OpenAI \
         Responses or choose kind Generic.";
    let error_at = html
        .find(message)
        .unwrap_or_else(|| panic!("no kind error: {html}"));
    // The error sits below the three wire API rows and above their hint (design-boards.md).
    let responses_at = html.find("url_openai_responses").unwrap();
    let hint_at = html
        .find("Dark Factory passes each API through unchanged")
        .unwrap();
    assert!(responses_at < error_at && error_at < hint_at, "{html}");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM model_providers")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn plain_http_upstream_is_rejected_by_the_form() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let credential = credential(&app, "k").await;
    let body = provider_form(
        &credential,
        &[("url_anthropic_messages", "http://llm.internal")],
    );

    let response = app.post("/model-providers", &body, &cookie).await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(text(response).await.contains("must be an HTTPS URL"));
}

#[tokio::test]
async fn claude_subscription_cannot_offer_another_api() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let credential = credential(&app, "k").await;
    let body = provider_form(
        &credential,
        &[
            ("scheme", "claude-subscription"),
            ("api_openai_chat", "on"),
            ("url_openai_chat", "https://api.openai.com"),
        ],
    );

    let response = app.post("/model-providers", &body, &cookie).await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("only be used with Anthropic Messages")
    );
}

#[tokio::test]
async fn header_rules_are_enforced_with_field_errors() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let credential = credential(&app, "k").await;
    let cases = [
        (
            &[("scheme", "header"), ("credential_header", "Host")][..],
            "set by the gateway",
        ),
        (&[("headers", "x-session: {{ task_id | md5 }}")][..], "md5"),
        (&[("headers", "X-Api-Key: x")][..], "set by the gateway"),
        (&[("headers", "no colon here")][..], "must look like"),
    ];
    for (extra, expected) in cases {
        let response = app
            .post(
                "/model-providers",
                &provider_form(&credential, extra),
                &cookie,
            )
            .await;
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{extra:?}"
        );
        let html = text(response).await;
        assert!(html.contains(expected), "{extra:?}: {html}");
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM model_providers")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn the_opencode_go_preset_prefills_apis_scheme_and_session_header() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(
        app.get(
            "/model-providers/preset?preset=opencode-go&name=Go",
            &cookie,
        )
        .await,
    )
    .await;

    assert!(html.contains("value=\"Go\""), "the typed name stays");
    assert!(html.contains("https://opencode.ai/inference/go/anthropic"));
    assert_eq!(
        html.matches("https://opencode.ai/inference/go/openai")
            .count(),
        2
    );
    assert!(
        html.contains("x-opencode-session: {{ task_id | sha256 }}"),
        "{html}"
    );
    assert!(
        html.contains("<option value=\"bearer\" selected>"),
        "scheme bearer: {html}"
    );
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM model_providers")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0, "presets are not stored");
}

#[tokio::test]
async fn the_mistral_preset_prefills_chat_completions_bearer_and_its_models() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(
        app.get("/model-providers/preset?preset=mistral&name=M", &cookie)
            .await,
    )
    .await;

    assert!(html.contains("value=\"M\""), "the typed name stays");
    assert_eq!(
        html.matches("https://api.mistral.ai").count(),
        1,
        "only Chat Completions: {html}"
    );
    assert!(
        html.contains("<option value=\"bearer\" selected>"),
        "scheme bearer: {html}"
    );
    for (id, context, output) in [
        ("mistral-5-flash", "1048576", "262144"),
        ("mistral-5-nano", "1048576", "262144"),
        ("mistral-large-4", "1048576", "262144"),
        ("zai-glm-5", "1048576", "131072"),
        ("zai-glm-5-3-flash", "1048576", "131072"),
        ("zai-glm-5-3", "1048576", "131072"),
        ("deepseek-v4-1-flash-1017", "1048576", "1048576"),
    ] {
        let n = html
            .find(&format!("value=\"{id}\""))
            .unwrap_or_else(|| panic!("{id}: {html}"));
        let row = &html[n..n + html[n..].find("aria-label=\"Remove model").unwrap()];
        assert!(
            row.contains("<option value=\"openai-chat\" selected>"),
            "{id}: {row}"
        );
        // Each limit on its own input, matched by the input's name: a row-wide contains cannot
        // catch swapped context/output values, and equal values would let one input satisfy both.
        for (name, value) in [("model_context", context), ("model_output", output)] {
            let at = row
                .find(&format!("name=\"{name}_"))
                .unwrap_or_else(|| panic!("{id}: no {name} input: {row}"));
            let input = &row[at..=(at + row[at..].find('>').unwrap())];
            assert!(
                input.contains(&format!("value=\"{value}\"")),
                "{id}: the {name} input does not hold {value}: {input}"
            );
        }
    }
    assert_eq!(html.matches("name=\"model_id_").count(), 7);
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM model_providers")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0, "presets are not stored");
}

#[tokio::test]
async fn the_kind_select_offers_generic_then_mistral_with_its_hint() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(app.get_htmx("/model-providers/new", &cookie).await).await;

    let select_at = html
        .find("name=\"kind\"")
        .unwrap_or_else(|| panic!("no kind select: {html}"));
    let options = &html[select_at..];
    let generic_at = options.find(">Generic<").unwrap();
    let mistral_at = options.find(">Mistral<").unwrap();
    assert!(generic_at < mistral_at, "{html}");
    assert!(
        html.contains(
            "The API dialect clients speak to this provider. Mistral offers only OpenAI Chat \
             Completions."
        ),
        "{html}"
    );
    // The modal layout of design-boards.md: Name full width, then Preset (left) and Kind
    // (right), then the wire API rows.
    let name_at = html.find("name=\"name\"").unwrap();
    let preset_at = html.find("name=\"preset\"").unwrap();
    let apis_at = html.find("api_anthropic_messages").unwrap();
    assert!(
        name_at < preset_at && preset_at < select_at && select_at < apis_at,
        "{html}"
    );
    assert!(
        html[..name_at].contains("md:col-span-2"),
        "Name is not full width: {html}"
    );
}

#[tokio::test]
async fn picking_a_preset_sets_the_kind() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let mistral = text(
        app.get("/model-providers/preset?preset=mistral&name=M", &cookie)
            .await,
    )
    .await;
    let kind_at = mistral.find("name=\"kind\"").unwrap();
    assert!(
        mistral[kind_at..].contains("<option value=\"mistral\" selected>"),
        "{mistral}"
    );

    let go = text(
        app.get("/model-providers/preset?preset=opencode-go&name=G", &cookie)
            .await,
    )
    .await;
    let kind_at = go.find("name=\"kind\"").unwrap();
    assert!(
        go[kind_at..].contains("<option value=\"generic\" selected>"),
        "{go}"
    );
}

#[tokio::test]
async fn the_settings_page_selects_the_stored_kind() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let credential = credential(&app, "k").await;
    let body = provider_form(
        &credential,
        &[
            ("kind", "mistral"),
            ("api_anthropic_messages", ""),
            ("api_openai_chat", "on"),
            ("url_openai_chat", "https://api.mistral.ai"),
        ],
    );
    app.post("/model-providers", &body, &cookie).await;
    let id = stored(&app, "Anthropic work").await;

    let html = text(app.get(&format!("/model-providers/{id}"), &cookie).await).await;

    let kind_at = html
        .find("name=\"kind\"")
        .unwrap_or_else(|| panic!("no kind select: {html}"));
    assert!(
        html[kind_at..].contains("<option value=\"mistral\" selected>"),
        "{html}"
    );
    // The settings page layout of design-boards.md: Name (left) and Kind (right) in the first
    // row, then the wire API rows; Name is not full width there.
    let name_at = html.find("name=\"name\"").unwrap();
    let apis_at = html.find("api_anthropic_messages").unwrap();
    assert!(name_at < kind_at && kind_at < apis_at, "{html}");
    assert!(
        !html[..name_at].contains("md:col-span-2"),
        "Name is full width on the settings page: {html}"
    );
}

#[tokio::test]
async fn changing_the_kind_of_an_existing_provider_is_stored() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let credential = credential(&app, "k").await;
    app.post(
        "/model-providers",
        &provider_form(&credential, &[]),
        &cookie,
    )
    .await;
    let id = stored(&app, "Anthropic work").await;

    let body = provider_form(
        &credential,
        &[
            ("kind", "mistral"),
            ("api_anthropic_messages", ""),
            ("api_openai_chat", "on"),
            ("url_openai_chat", "https://api.mistral.ai"),
        ],
    );
    let response = app
        .post(&format!("/model-providers/{id}"), &body, &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let kind: String = sqlx::query_scalar("SELECT kind FROM model_providers WHERE id = $1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(kind, "mistral");
}

#[tokio::test]
async fn the_preset_list_offers_every_preset_with_mistral_last() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(app.get_htmx("/model-providers/new", &cookie).await).await;

    let mut previous = 0;
    for label in [
        "Anthropic",
        "Claude subscription",
        "OpenAI",
        "OpenCode Go",
        "Mistral",
    ] {
        let at = html
            .find(&format!(">{label}<"))
            .unwrap_or_else(|| panic!("{label}: {html}"));
        assert!(at > previous, "{label} is out of order: {html}");
        previous = at;
    }
    assert!(!html.contains("GitHub Models"), "{html}");
}

#[tokio::test]
async fn the_provider_page_shows_the_credential_reference_but_no_value() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let credential = credential(&app, "anthropic-key").await;
    app.post(
        "/model-providers",
        &provider_form(&credential, &[]),
        &cookie,
    )
    .await;
    let id = stored(&app, "Anthropic work").await;

    let list = text(app.get("/model-providers", &cookie).await).await;
    let edit = text(app.get(&format!("/model-providers/{id}"), &cookie).await).await;

    for html in [&list, &edit] {
        assert!(html.contains("anthropic-key"), "{html}");
        assert!(html.contains("k8s://llm-secret/api-key"), "{html}");
    }
    assert!(list.contains("Model providers"));
    // df-web cannot read Secret values, so the most it can guard is that no field takes one.
    for html in [&list, &edit] {
        assert!(!html.contains("type=\"password\""), "{html}");
    }
}

#[tokio::test]
async fn a_provider_in_use_is_not_deleted_and_the_message_names_the_persona() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;

    let response = app
        .delete(&format!("/model-providers/{}", seed.provider), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(
        html.contains("Linus") && html.contains("is used by"),
        "{html}"
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM model_providers")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn an_unused_provider_is_deleted_and_audited() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let provider = seed_provider(&app.pool).await;

    let response = app
        .delete(&format!("/model-providers/{provider}"), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(text(response).await.contains("No model providers yet"));
    let audit: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'model_provider.delete'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(audit, 1);
}
