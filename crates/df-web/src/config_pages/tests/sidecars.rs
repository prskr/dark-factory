//! The "Sidecars" tab of the project settings page and the sidecar page
//! (`configuration-management`, `sidecar-services`).

use axum::http::StatusCode;
use df_core::sidecar::{SidecarMcpEndpoint, SidecarSpec};
use df_db::catalog::Actor;
use df_db::projects::sidecars;

use super::audit;
use crate::testkit::{Seed, TestApp, actor, form, header_str, seed, tag_around, text};

const DIGEST: &str = "mcr.microsoft.com/playwright/mcp@sha256:abc";

fn playwright() -> SidecarSpec {
    let mut spec = SidecarSpec::new("playwright", DIGEST);
    spec.ports = vec![8931];
    spec.mcp = Some(SidecarMcpEndpoint {
        port: 8931,
        path: "/mcp".into(),
    });
    for (resources, cpu, memory) in [
        (&mut spec.resources.requests, "500m", "1Gi"),
        (&mut spec.resources.limits, "2", "2Gi"),
    ] {
        resources.insert("cpu".into(), cpu.into());
        resources.insert("memory".into(), memory.into());
    }
    spec.shared_dir = true;
    spec
}

fn postgres() -> SidecarSpec {
    let mut spec = SidecarSpec::new("postgres", "postgres@sha256:def");
    spec.ports = vec![5432];
    spec
}

async fn store(app: &TestApp, seeded: &Seed, spec: &SidecarSpec) {
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let project = df_core::ProjectId::from_uuid(seeded.project);
    sidecars::insert(&app.pool, actor, project, spec)
        .await
        .unwrap();
}

async fn stored(app: &TestApp, seeded: &Seed) -> Vec<SidecarSpec> {
    let project = df_core::ProjectId::from_uuid(seeded.project);
    sidecars::list(&app.pool, project).await.unwrap()
}

async fn list(app: &TestApp) -> String {
    let cookie = app.login_admin().await;
    text(app.get_htmx("/projects/DF/sidecars", &cookie).await).await
}

#[tokio::test]
async fn the_sidecars_tab_opens_from_its_url_between_egress_and_integrations() {
    let app = TestApp::new().await;
    seed(&app.pool).await;

    let html = text(
        app.get("/projects/DF?tab=sidecars", &app.login_admin().await)
            .await,
    )
    .await;

    let tab = tag_around(&html, "data-tab=\"sidecars\"");
    assert!(tab.contains("aria-selected=\"true\""), "{tab}");
    assert!(tab.contains("data-nosave"), "no Save project: {tab}");
    let order = [">Egress<", ">Sidecars<", ">Integrations<"].map(|label| html.find(label));
    assert!(order.is_sorted() && order[0].is_some(), "{order:?}");
    assert!(html.contains("hx-get=\"/projects/DF/sidecars\""), "{html}");
}

#[tokio::test]
async fn a_board_member_gets_general_and_no_sidecars_tab() {
    let app = TestApp::new().await;
    seed(&app.pool).await;

    let html = text(
        app.get("/projects/DF?tab=sidecars", &app.login().await)
            .await,
    )
    .await;

    assert!(!html.contains(">Sidecars<"), "{html}");
    let general = tag_around(&html, "data-tab=\"general\"");
    assert!(general.contains("aria-selected=\"true\""), "{general}");
}

#[tokio::test]
async fn every_sidecar_route_refuses_a_board_member() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    store(&app, &seeded, &postgres()).await;
    let cookie = app.login().await;
    let new = form(&[("name", "x"), ("image", "x:1")]);

    let responses = [
        app.get_htmx("/projects/DF/sidecars", &cookie).await,
        app.get("/projects/DF/sidecars/new", &cookie).await,
        app.get("/projects/DF/sidecars/postgres", &cookie).await,
        app.post("/projects/DF/sidecars", &new, &cookie).await,
        app.post("/projects/DF/sidecars/postgres", &new, &cookie)
            .await,
        app.post("/projects/DF/sidecars/postgres/move?dir=up", "", &cookie)
            .await,
        app.delete("/projects/DF/sidecars/postgres", &cookie).await,
    ];

    for response in responses {
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    assert_eq!(stored(&app, &seeded).await, [postgres()]);
}

#[tokio::test]
async fn the_list_shows_two_sidecars_with_effective_resources_and_totals() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    store(&app, &seeded, &playwright()).await;
    store(&app, &seeded, &postgres()).await;

    let html = list(&app).await;

    for part in [
        DIGEST,
        "postgres@sha256:def",
        "8931",
        "5432",
        ">MCP<",
        "500m CPU · 1Gi",
        "2 CPU · 2Gi",
        "100m CPU · 128Mi",
        "1 CPU · 1Gi",
        "instance defaults",
        "Total for 2 sidecars",
        "Requests 600m CPU · 1152Mi",
        "Limits 3 CPU · 3Gi",
        "Added to the agent's resources in every task run's pod.",
        "Add sidecar",
        "href=\"/projects/DF/sidecars/playwright\"",
        "Delete sidecar playwright?",
        "Task runs created from now on start without it. Runs that are already active keep it until they end.",
        "Keep sidecar",
    ] {
        assert!(
            html.contains(part) || html.contains(&part.replace('\'', "&#39;")),
            "{part}: {html}"
        );
    }
    assert!(!html.contains("Save project"), "{html}");
    let up = tag_around(&html, "aria-label=\"Move up playwright\"");
    assert!(up.contains(" disabled"), "{up}");
    let down = tag_around(&html, "aria-label=\"Move down postgres\"");
    assert!(down.contains(" disabled"), "{down}");
}

#[tokio::test]
async fn a_project_without_sidecars_shows_the_empty_state() {
    let app = TestApp::new().await;
    seed(&app.pool).await;

    let html = list(&app).await;

    assert!(html.contains("No sidecars yet"), "{html}");
    assert!(
        html.contains("Sidecars are containers next to the agent"),
        "{html}"
    );
    assert!(html.contains("Add sidecar"), "{html}");
}

#[tokio::test]
async fn move_up_stores_the_new_start_order() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    store(&app, &seeded, &playwright()).await;
    store(&app, &seeded, &postgres()).await;

    let response = app
        .post(
            "/projects/DF/sidecars/postgres/move?dir=up",
            "",
            &app.login_admin().await,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let names: Vec<_> = stored(&app, &seeded)
        .await
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["postgres", "playwright"]);
}

#[tokio::test]
async fn delete_removes_the_sidecar_from_the_list() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    store(&app, &seeded, &playwright()).await;

    let response = app
        .delete("/projects/DF/sidecars/playwright", &app.login_admin().await)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(text(response).await.contains("No sidecars yet"));
    assert!(stored(&app, &seeded).await.is_empty());
}

#[tokio::test]
async fn an_added_playwright_sidecar_is_stored_and_audited() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    let body = form(&[
        ("name", "playwright"),
        ("image", DIGEST),
        ("ports", "8931"),
        ("mcp", "on"),
        ("mcp_port", "8931"),
        ("mcp_path", "/mcp"),
        ("request_cpu", "500m"),
        ("request_memory", "1Gi"),
        ("limit_cpu", "2"),
        ("limit_memory", "2Gi"),
        ("start_probe", "tcp"),
        ("start_timeout", "120"),
        ("shared_dir", "on"),
    ]);

    let response = app
        .post("/projects/DF/sidecars", &body, &app.login_admin().await)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        header_str(&response, "hx-redirect"),
        "/projects/DF/sidecars/playwright"
    );
    assert_eq!(stored(&app, &seeded).await, [playwright()]);
    assert_eq!(audit(&app, "sidecar.create").await.len(), 1);
}

#[tokio::test]
async fn every_field_of_the_form_is_stored_and_shown_again() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    let cookie = app.login_admin().await;
    let body = form(&[
        ("name", "dex"),
        ("image", "dex@sha256:1"),
        ("command", "dex\nserve"),
        ("args", "--config\r\n/etc/dex/config.yaml\r\n"),
        ("env_name", "LOG_LEVEL"),
        ("env_value", "debug"),
        ("env_name", ""),
        ("env_value", ""),
        ("ports", " 5556, 5557 "),
        ("request_ephemeral", "1Gi"),
        ("start_probe", "http"),
        ("probe_port", "5557"),
        ("probe_path", "/healthz"),
        ("start_timeout", "30"),
        ("scratch_path", "/data"),
        ("purpose", "OIDC provider"),
        ("file_path", "dev/dex.yaml"),
        ("file_mount", "/etc/dex/config.yaml"),
        ("file_path", "dev/init"),
        ("file_mount", "/init"),
        ("file_executable", "on"),
    ]);

    let response = app.post("/projects/DF/sidecars", &body, &cookie).await;

    assert_eq!(response.status(), StatusCode::OK);
    let spec = stored(&app, &seeded).await.remove(0);
    assert_eq!(spec.command, ["dex", "serve"]);
    assert_eq!(spec.args, ["--config", "/etc/dex/config.yaml"]);
    assert_eq!(spec.env.len(), 1);
    assert_eq!(spec.ports, [5556, 5557]);
    assert_eq!(spec.resources.requests["ephemeral-storage"], "1Gi");
    assert_eq!(
        spec.start_probe,
        Some(df_core::sidecar::StartProbe::Http {
            port: 5557,
            path: "/healthz".into()
        })
    );
    assert_eq!(spec.scratch_path.as_deref(), Some("/data"));
    assert_eq!(
        spec.files
            .iter()
            .map(|f| (f.path.as_str(), f.executable))
            .collect::<Vec<_>>(),
        [("dev/dex.yaml", false), ("dev/init", true)]
    );
    // Saving the page as shown changes nothing: the page carries every stored value.
    let page = text(app.get("/projects/DF/sidecars/dex", &cookie).await).await;
    for part in [
        "value=\"dex@sha256:1\"",
        "dex\nserve",
        "--config\n/etc/dex/config.yaml",
        "value=\"LOG_LEVEL\"",
        "value=\"debug\"",
        "value=\"5556, 5557\"",
        "value=\"/healthz\"",
        "value=\"/data\"",
        "OIDC provider",
        "value=\"dev/init\"",
        ">Sidecars<",
        "href=\"/projects/DF?tab=sidecars\"",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
}

#[tokio::test]
async fn the_new_page_shows_the_instance_defaults_as_placeholders_and_the_notes() {
    let app = TestApp::new().await;
    seed(&app.pool).await;

    let page = text(
        app.get("/projects/DF/sidecars/new", &app.login_admin().await)
            .await,
    )
    .await;

    for part in [
        "New sidecar",
        "Create sidecar",
        "placeholder=\"100m\"",
        "placeholder=\"128Mi\"",
        "placeholder=\"1Gi\"",
        "placeholder=\"Not set\"",
        "Values are stored and shown as plain text. Use development values only, never secrets.",
        "Files from the repository, read from the base branch when a run starts and mounted read-only.",
        "No variables. The proxy variables are set by Dark Factory.",
        "No files.",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
}

#[tokio::test]
async fn an_image_without_digest_is_saved_with_a_hint() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    let cookie = app.login_admin().await;
    let body = form(&[("name", "db"), ("image", "postgres:17")]);

    let response = app.post("/projects/DF/sidecars", &body, &cookie).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(stored(&app, &seeded).await.len(), 1);
    let page = text(app.get("/projects/DF/sidecars/db", &cookie).await).await;
    assert!(
        page.contains("Pin a digest (postgres:17@sha256:…) so every run uses the same image."),
        "{page}"
    );
}

#[tokio::test]
async fn a_file_entry_on_a_hidden_path_is_saved_with_a_warning() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    sqlx::query(
        "INSERT INTO project_push_policies (project_id, protected_globs, protected_mode,
             hidden_globs, secret_mode, size_mode, max_blob_bytes, linear_history)
         VALUES ($1, '{}', 'approval', '{secrets/**}', 'approval', 'approval', 1, false)",
    )
    .bind(seeded.project)
    .execute(&app.pool)
    .await
    .unwrap();
    let cookie = app.login_admin().await;
    let body = form(&[
        ("name", "postgres"),
        ("image", "postgres@sha256:def"),
        ("file_path", "secrets/seed.sql"),
        ("file_mount", "/seed.sql"),
    ]);

    let response = app.post("/projects/DF/sidecars", &body, &cookie).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(stored(&app, &seeded).await.len(), 1);
    let page = text(app.get("/projects/DF/sidecars/postgres", &cookie).await).await;
    assert!(
        page.contains("secrets/seed.sql matches the hidden path secrets/** of this project. Runs with this sidecar fail until one of them changes."),
        "{page}"
    );
}

#[tokio::test]
async fn a_rejected_sidecar_shows_every_error_at_its_field_and_stores_nothing() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    store(&app, &seeded, &postgres()).await;
    let body = form(&[
        ("name", "agent"),
        ("image", "postgres:17"),
        ("ports", "5432"),
        ("env_name", "HTTPS_PROXY"),
        ("env_value", "x"),
        ("request_memory", "4Gi"),
        ("limit_memory", "2Gi"),
        ("start_timeout", "400"),
        ("shared_dir", "on"),
        ("scratch_path", "/var/factory/shared"),
        ("mcp", "on"),
        ("mcp_port", "9000"),
        ("file_path", "../secrets.env"),
        ("file_mount", "/var/factory/shared/a.yml"),
    ]);

    let response = app
        .post("/projects/DF/sidecars", &body, &app.login_admin().await)
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    for message in [
        "agent is reserved. Choose another name; agent, factory and ext name parts of every run.",
        "Port 5432 is used by sidecar postgres.",
        "HTTPS_PROXY is set by Dark Factory: every sidecar gets the agent&#39;s proxy settings.",
        "The request is above the limit of 2Gi.",
        "Use 10 to 300 seconds.",
        "The shared directory is mounted there. Choose another path.",
        "Use one of the sidecar&#39;s ports: 5432.",
        "Use a path inside the repository, without ., .. or empty parts.",
        "The shared directory is mounted at /var/factory/shared. Choose a mount path outside it.",
    ] {
        let escaped = message.replace("&#39;", "'");
        assert!(
            html.contains(message) || html.contains(&escaped),
            "{message}: {html}"
        );
    }
    let name = tag_around(&html, "id=\"name\"");
    assert!(name.contains("aria-invalid=\"true\""), "{name}");
    assert_eq!(stored(&app, &seeded).await, [postgres()]);
}

#[tokio::test]
async fn a_sixth_sidecar_shows_an_error_in_the_banner() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    for n in 0..5 {
        store(&app, &seeded, &SidecarSpec::new(format!("s{n}"), "i:1")).await;
    }

    let response = app
        .post(
            "/projects/DF/sidecars",
            &form(&[("name", "s5"), ("image", "i:1")]),
            &app.login_admin().await,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(
        html.contains("A project can have at most 5 sidecars."),
        "{html}"
    );
    assert_eq!(stored(&app, &seeded).await.len(), 5);
}

#[tokio::test]
async fn saving_an_edited_sidecar_keeps_its_place_and_follows_a_rename() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    store(&app, &seeded, &playwright()).await;
    store(&app, &seeded, &postgres()).await;

    let response = app
        .post(
            "/projects/DF/sidecars/playwright",
            &form(&[("name", "browser"), ("image", DIGEST)]),
            &app.login_admin().await,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        header_str(&response, "hx-replace-url"),
        "/projects/DF/sidecars/browser"
    );
    assert!(text(response).await.contains("Sidecar saved"));
    let names: Vec<_> = stored(&app, &seeded)
        .await
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["browser", "postgres"]);
    assert_eq!(audit(&app, "sidecar.update").await.len(), 1);
}

#[tokio::test]
async fn the_name_new_is_refused_at_the_name_field_and_stores_nothing() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;

    let response = app
        .post(
            "/projects/DF/sidecars",
            &form(&[("name", "new"), ("image", "i:1")]),
            &app.login_admin().await,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    let name = tag_around(&html, "id=\"name\"");
    assert!(name.contains("aria-invalid=\"true\""), "{name}");
    assert!(name.contains("name-error"), "{name}");
    assert!(
        html.contains("new is the address of the page for a new sidecar. Choose another name."),
        "{html}"
    );
    assert!(stored(&app, &seeded).await.is_empty());
}

#[tokio::test]
async fn a_scratch_directory_with_a_size_limit_is_stored_and_shown_again() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    let cookie = app.login_admin().await;
    let body = form(&[
        ("name", "postgres"),
        ("image", "postgres@sha256:def"),
        ("scratch_path", "/var/lib/scratch"),
        ("scratch_size_limit", "2Gi"),
    ]);

    let response = app.post("/projects/DF/sidecars", &body, &cookie).await;

    assert_eq!(response.status(), StatusCode::OK);
    let spec = stored(&app, &seeded).await.remove(0);
    assert_eq!(spec.scratch_path.as_deref(), Some("/var/lib/scratch"));
    assert_eq!(spec.scratch_size_limit.as_deref(), Some("2Gi"));
    // The edit page carries the stored limit again.
    let page = text(app.get("/projects/DF/sidecars/postgres", &cookie).await).await;
    let limit = tag_around(&page, "id=\"scratch_size_limit\"");
    assert!(limit.contains("value=\"2Gi\""), "{limit}");
}

#[tokio::test]
async fn an_empty_scratch_size_limit_is_stored_as_no_limit() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    let body = form(&[
        ("name", "postgres"),
        ("image", "postgres@sha256:def"),
        ("scratch_path", "/var/lib/scratch"),
        ("scratch_size_limit", ""),
    ]);

    let response = app
        .post("/projects/DF/sidecars", &body, &app.login_admin().await)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let spec = stored(&app, &seeded).await.remove(0);
    assert_eq!(spec.scratch_path.as_deref(), Some("/var/lib/scratch"));
    assert_eq!(spec.scratch_size_limit, None);
}

#[tokio::test]
async fn a_size_limit_without_a_scratch_path_is_refused_at_its_field() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    let body = form(&[
        ("name", "postgres"),
        ("image", "postgres@sha256:def"),
        ("scratch_size_limit", "2Gi"),
    ]);

    let response = app
        .post("/projects/DF/sidecars", &body, &app.login_admin().await)
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(
        html.contains("Set a scratch path, or leave this empty."),
        "{html}"
    );
    let limit = tag_around(&html, "id=\"scratch_size_limit\"");
    assert!(limit.contains("aria-invalid=\"true\""), "{limit}");
    // The error shows at the size limit, not at the scratch path.
    let path = tag_around(&html, "id=\"scratch_path\"");
    assert!(!path.contains("aria-invalid=\"true\""), "{path}");
    assert!(stored(&app, &seeded).await.is_empty());
}

#[tokio::test]
async fn an_invalid_scratch_size_limit_is_refused_at_its_field() {
    for typed in ["0", "lots"] {
        let app = TestApp::new().await;
        let seeded = seed(&app.pool).await;
        let body = form(&[
            ("name", "postgres"),
            ("image", "postgres@sha256:def"),
            ("scratch_path", "/var/lib/scratch"),
            ("scratch_size_limit", typed),
        ]);

        let response = app
            .post("/projects/DF/sidecars", &body, &app.login_admin().await)
            .await;

        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let html = text(response).await;
        assert!(
            html.contains("Use a Kubernetes quantity above zero such as 1Gi."),
            "{typed}: {html}"
        );
        let limit = tag_around(&html, "id=\"scratch_size_limit\"");
        assert!(limit.contains("aria-invalid=\"true\""), "{typed}: {limit}");
        assert!(stored(&app, &seeded).await.is_empty(), "{typed}");
    }
}

#[tokio::test]
async fn the_form_offers_an_ephemeral_storage_request_but_no_limit() {
    let app = TestApp::new().await;
    seed(&app.pool).await;

    let page = text(
        app.get("/projects/DF/sidecars/new", &app.login_admin().await)
            .await,
    )
    .await;

    assert!(page.contains("Ephemeral storage request"), "{page}");
    assert!(page.contains("name=\"request_ephemeral\""), "{page}");
    assert!(!page.contains("Ephemeral storage limit"), "{page}");
    assert!(!page.contains("name=\"limit_ephemeral\""), "{page}");
    // The scratch size limit sits next to the scratch path.
    assert!(page.contains("Scratch size limit"), "{page}");
    assert!(page.contains("name=\"scratch_size_limit\""), "{page}");
}
