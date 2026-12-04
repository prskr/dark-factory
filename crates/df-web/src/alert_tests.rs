//! The board alert on every full page (`specs/oauth-connect`, "Board alert for credentials that
//! need authorization"; `specs/web-ui-shell`, "Board alerts on every page").

use crate::testkit::{TestApp, forgejo_oauth_credential, mark_needs_authorization, text};

const GIT: &str = "https://git.example.org";

#[tokio::test]
async fn one_credential_that_needs_authorization_is_named_with_a_link_to_connect_again() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    mark_needs_authorization(&app.pool, id).await;

    let html = text(app.get("/tasks", &cookie).await).await;

    assert!(
        html.contains(
            "Credential <span class=\"font-mono\">forgejo-app</span> needs authorization."
        ),
        "{html}"
    );
    assert!(
        html.contains(&format!("href=\"/credentials/{id}\"")),
        "{html}"
    );
    assert!(html.contains(">Connect again</a>"), "{html}");
}

#[tokio::test]
async fn several_credentials_that_need_authorization_give_one_board_alert_linking_to_the_list() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    for name in ["a", "b", "c"] {
        let id = forgejo_oauth_credential(&app.pool, name, GIT).await;
        mark_needs_authorization(&app.pool, id).await;
    }

    let html = text(app.get("/tasks", &cookie).await).await;

    assert!(html.contains("3 credentials need authorization."), "{html}");
    assert!(
        html.contains("href=\"/credentials\"") && html.contains(">Review</a>"),
        "{html}"
    );
    assert_eq!(
        html.matches("role=\"alert\"").count(),
        1,
        "one board alert: {html}"
    );
}

#[tokio::test]
async fn the_board_alert_is_announced_as_an_alert_and_has_no_dismiss_button() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    mark_needs_authorization(&app.pool, id).await;

    let html = text(app.get("/tasks", &cookie).await).await;

    let alert = &html[html.find("role=\"alert\"").expect("board alert")..];
    let alert = &alert[..alert.find("</div>").unwrap()];
    assert!(alert.contains("needs authorization"), "{alert}");
    assert!(
        !alert.contains("Dismiss") && !alert.contains("<button"),
        "{alert}"
    );
}

#[tokio::test]
async fn without_an_open_alert_the_page_has_no_board_alert() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;

    let html = text(app.get("/tasks", &cookie).await).await;

    assert!(!html.contains("role=\"alert\""), "{html}");
    assert!(!html.contains("needs authorization"), "{html}");
}

#[tokio::test]
async fn the_alert_is_gone_after_the_credential_is_connected_again() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    mark_needs_authorization(&app.pool, id).await;
    let mut conn = app.pool.acquire().await.unwrap();
    df_db::catalog::clear_authorization_needed(&mut conn, id)
        .await
        .unwrap();
    drop(conn);

    let html = text(app.get("/tasks", &cookie).await).await;

    assert!(!html.contains("role=\"alert\""), "{html}");
}
