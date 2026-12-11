//! Tests of the skills page `/skills` and the skill page `/skills/{name}` (`skills`, "Skills page"
//! and "Skill page"): the list with built-ins, the "New skill" modal, the tabs, saving a new version,
//! field errors, the read-only built-in page and the delete confirmation.

use axum::http::StatusCode;
use df_core::skill::{BASICS_SKILL, DARK_FACTORY_VERSION, MEMORY_SKILL};

use super::audit;
use crate::testkit::{TestApp, form, header_str, open_tab, seed, tab_labels, tag_around, text};

const OFF: &str = "The factory minion is off. Turn it on in Settings → Model providers.";
const NO_CONTENT: &str = "Write the skill content first: the description is made from it.";

async fn create(app: &TestApp, cookie: &str, name: &str, description: &str) -> StatusCode {
    let body = form(&[("name", name), ("description", description)]);
    app.post("/skills", &body, cookie).await.status()
}

/// The body of a save of the skill page: description, body, the open tab and `files` as
/// `(path, content, executable)`.
fn save_body(description: &str, body: &str, tab: &str, files: &[(&str, &str, bool)]) -> String {
    let mut pairs = vec![
        ("description".to_string(), description.to_string()),
        ("body".to_string(), body.to_string()),
        ("tab".to_string(), tab.to_string()),
    ];
    for (index, (path, content, executable)) in files.iter().enumerate() {
        pairs.push((format!("file_path_{index}"), (*path).to_string()));
        pairs.push((format!("file_content_{index}"), (*content).to_string()));
        if *executable {
            pairs.push((format!("file_executable_{index}"), "on".to_string()));
        }
    }
    let pairs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    form(&pairs)
}

async fn page(app: &TestApp, cookie: &str, name: &str, tab: &str) -> String {
    let uri = if tab.is_empty() {
        format!("/skills/{name}")
    } else {
        format!("/skills/{name}?tab={tab}")
    };
    let response = app.get(&uri, cookie).await;
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
    text(response).await
}

async fn versions(app: &TestApp, name: &str) -> Vec<i32> {
    sqlx::query_scalar(
        "SELECT v.version FROM skill_versions v JOIN skills s ON s.id = v.skill_id
         WHERE s.name = $1 ORDER BY v.version",
    )
    .bind(name)
    .fetch_all(&app.pool)
    .await
    .unwrap()
}

async fn minion_on(app: &TestApp) {
    crate::testkit::seed_provider(&app.pool).await;
    sqlx::query("UPDATE minion_settings SET provider_id = (SELECT id FROM model_providers LIMIT 1), model_id = 'claude-sonnet-5-5'")
        .execute(&app.pool)
        .await
        .unwrap();
}

/// The panel of `tab`.
fn panel<'a>(html: &'a str, tab: &str) -> &'a str {
    let start = html
        .find(&format!("id=\"panel-{tab}\""))
        .unwrap_or_else(|| panic!("panel {tab}: {html}"));
    let rest = &html[start..];
    &rest[..rest.find("role=\"tabpanel\"").unwrap_or(rest.len())]
}

#[tokio::test]
async fn the_empty_list_shows_the_built_ins_first_then_the_hint_and_offers_new_skill() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(app.get("/skills", &cookie).await).await;

    assert!(html.contains("New skill"), "{html}");
    let basics = html.find(BASICS_SKILL).expect("the built-in skill");
    let hint = html.find("No skills of your own yet.").expect("empty text");
    assert!(basics < hint, "built-ins come first");
    assert!(html.contains("Built-in"), "{html}");
    assert!(html.contains("Create a skill to give personas and projects their own instructions. Built-in skills reach every run."));
    assert!(html.contains(&format!("href=\"/skills/{BASICS_SKILL}\"")));
}

#[tokio::test]
async fn the_list_has_instance_skills_by_name_after_the_built_ins_with_name_and_description() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "Write release notes.").await;
    create(&app, &cookie, "deploy-checks", "Check a deploy.").await;

    let html = text(app.get("/skills", &cookie).await).await;

    let order: Vec<usize> = [BASICS_SKILL, MEMORY_SKILL, "deploy-checks", "release-notes"]
        .iter()
        .map(|name| html.find(&format!("href=\"/skills/{name}\"")).unwrap())
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    assert!(html.contains("Write release notes."));
    assert!(!html.contains("No skills of your own yet."));
    assert_eq!(
        html.matches(">Built-in<").count(),
        2,
        "only the two built-ins are labeled"
    );
}

#[tokio::test]
async fn the_new_skill_modal_asks_for_a_name_and_a_description() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(app.get_htmx("/skills/new", &cookie).await).await;

    assert!(html.contains("New skill"));
    assert!(html.contains("name=\"name\"") && html.contains("name=\"description\""));
    assert!(html.contains(">Create<"), "{html}");
    let plain = app.get("/skills/new", &cookie).await;
    assert!(
        plain.status().is_redirection(),
        "a plain request goes to the list"
    );
}

#[tokio::test]
async fn creating_a_skill_stores_version_1_audits_it_and_opens_its_page() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let response = app
        .post(
            "/skills",
            &form(&[
                ("name", "release-notes"),
                ("description", "Write release notes."),
            ]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        header_str(&response, "hx-redirect"),
        "/skills/release-notes"
    );
    assert_eq!(versions(&app, "release-notes").await, [1]);
    assert_eq!(audit(&app, "skill.create").await.len(), 1);
}

#[tokio::test]
async fn an_empty_description_is_refused_in_the_modal_and_nothing_is_saved() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let response = app
        .post(
            "/skills",
            &form(&[("name", "release-notes"), ("description", "")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(
        html.contains("Describe what the skill is for and when to load it."),
        "{html}"
    );
    assert!(versions(&app, "release-notes").await.is_empty());
}

#[tokio::test]
async fn invalid_taken_and_reserved_names_are_field_errors() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;

    for (name, expected) in [
        (
            "Release_Notes",
            "Use 1 to 64 lowercase letters, digits or hyphens",
        ),
        (
            "release-notes",
            "A skill named `release-notes` already exists.",
        ),
        ("dark-factory-review", "reserved for built-in skills"),
    ] {
        let response = app
            .post(
                "/skills",
                &form(&[("name", name), ("description", "d")]),
                &cookie,
            )
            .await;
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{name}"
        );
        let html = text(response).await;
        assert!(html.contains(expected), "{name}: {html}");
    }
    assert_eq!(versions(&app, "Release_Notes").await, Vec::<i32>::new());
    assert_eq!(versions(&app, "release-notes").await, [1]);
}

#[tokio::test]
async fn the_page_has_the_back_link_the_heading_the_four_tabs_and_the_version_line() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "Write release notes.").await;

    let html = page(&app, &cookie, "release-notes", "").await;

    assert!(html.contains("<a href=\"/skills\"") && html.contains(">Skills</a>"));
    assert!(html.contains(">release-notes</h1>"), "{html}");
    assert!(html.contains("Version 1 · saved by"), "{html}");
    assert_eq!(
        tab_labels(&html),
        ["General", "Content", "Files", "Versions"]
    );
    assert_eq!(open_tab(&html), "general");
    assert!(html.contains("Save") && html.contains("Delete"));
}

#[tokio::test]
async fn on_a_phone_delete_and_save_end_the_form_side_by_side_at_half_width() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;

    let html = page(&app, &cookie, "release-notes", "").await;

    let footer = &html[html
        .find("grid grid-cols-2 gap-2 pt-2 pb-5 md:hidden")
        .unwrap()..];
    let footer = &footer[..footer.find("</form>").unwrap()];
    assert!(
        footer.contains("Delete") && footer.contains(">Save<"),
        "{footer}"
    );
    assert_eq!(
        footer.matches("w-full").count(),
        2,
        "half width each: {footer}"
    );
    assert!(footer.contains("<svg"), "the Save icon: {footer}");
    assert_eq!(
        html.matches("type=\"submit\"").count(),
        2,
        "the header's and the footer's"
    );
}

#[tokio::test]
async fn the_open_tab_comes_from_the_url_and_an_unknown_one_opens_general() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;

    for (tab, expected) in [
        ("content", "content"),
        ("files", "files"),
        ("versions", "versions"),
        ("nope", "general"),
    ] {
        let html = page(&app, &cookie, "release-notes", tab).await;
        assert_eq!(open_tab(&html), expected, "{tab}");
    }
}

#[tokio::test]
async fn a_page_for_an_unknown_skill_is_not_found() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    assert_eq!(
        app.get("/skills/nope", &cookie).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn the_general_tab_shows_the_name_read_only_with_its_hint_and_the_size() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "Write release notes.").await;

    let html = page(&app, &cookie, "release-notes", "").await;

    let general = panel(&html, "general");
    assert!(
        general.contains("The name cannot change: agents and other skills refer to it."),
        "{general}"
    );
    assert!(general.contains("release-notes"));
    assert!(
        !general.contains("name=\"name\""),
        "the name is not a field: {general}"
    );
    assert!(
        general.contains("of 256 KiB: SKILL.md and 0 supporting files."),
        "{general}"
    );
    assert!(general.contains("/ 1024"), "{general}");
}

#[tokio::test]
async fn saving_creates_version_2_with_the_supporting_file_and_lists_both_versions() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "Write release notes.").await;

    let response = app
        .post(
            "/skills/release-notes",
            &save_body(
                "Write release notes.",
                "Collect the merged pull requests.",
                "files",
                &[("scripts/collect.sh", "echo collect\n", true)],
            ),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(header_str(&response, "hx-trigger"), "");
    let saved = text(response).await;
    assert!(saved.contains("Skill saved"), "{saved}");
    assert_eq!(versions(&app, "release-notes").await, [1, 2]);
    let (body, files): (String, serde_json::Value) =
        sqlx::query_as("SELECT body, files FROM skill_versions WHERE version = 2")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(body, "Collect the merged pull requests.");
    assert_eq!(files[0]["path"], "scripts/collect.sh");
    assert_eq!(files[0]["executable"], true);
    assert_eq!(audit(&app, "skill.update").await.len(), 1);
    let list = text(app.get("/skills", &cookie).await).await;
    assert!(list.contains("release-notes") && list.contains("Write release notes."));
}

#[tokio::test]
async fn a_path_outside_the_skill_opens_the_files_tab_with_the_error_and_saves_nothing() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;

    let response = app
        .post(
            "/skills/release-notes",
            &save_body("d", "body", "content", &[("../x.sh", "echo", false)]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert_eq!(open_tab(&html), "files");
    assert!(
        html.contains(
            "Use a path inside the skill: no empty, &quot;.&quot; or &quot;..&quot; parts."
        ),
        "{html}"
    );
    assert!(html.contains("../x.sh"), "the typed path stays");
    assert!(
        html.contains("&quot;selected&quot;:&quot;0&quot;"),
        "the row of the path is the selected one: {html}"
    );
    assert_eq!(versions(&app, "release-notes").await, [1]);
}

#[tokio::test]
async fn the_row_of_the_wrong_path_is_the_selected_one_among_several_files() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;

    let response = app
        .post(
            "/skills/release-notes",
            &save_body(
                "d",
                "body",
                "content",
                &[("notes.txt", "a", false), ("../x.sh", "echo", false)],
            ),
            &cookie,
        )
        .await;

    let html = text(response).await;
    assert!(
        html.contains("&quot;selected&quot;:&quot;1&quot;"),
        "{html}"
    );
}

#[tokio::test]
async fn a_shell_script_is_edited_as_code_with_the_language_in_the_hint() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;
    app.post(
        "/skills/release-notes",
        &save_body(
            "d",
            "b",
            "files",
            &[("scripts/collect.sh", "echo hi\n", true)],
        ),
        &cookie,
    )
    .await;

    let html = page(&app, &cookie, "release-notes", "files").await;

    let row = &html[html.find("data-file-row=\"0\"").unwrap()..];
    let row = &row[..row.find("data-file-hint").unwrap() + 200];
    assert!(
        row.contains("8 B · Shell, from the file extension."),
        "{row}"
    );
    let checkbox = tag_around(row, "data-executable-field");
    assert!(
        !checkbox.contains(" hidden"),
        "Executable is shown: {checkbox}"
    );
    let markdown = tag_around(row, "data-markdown-field");
    assert!(
        markdown.contains(" hidden"),
        "no Markdown field: {markdown}"
    );
    assert!(!tag_around(row, "data-code-field-box").contains(" hidden"));
}

#[tokio::test]
async fn a_markdown_file_is_edited_in_the_markdown_field_with_editor_split_and_preview() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;
    app.post(
        "/skills/release-notes",
        &save_body(
            "d",
            "b",
            "files",
            &[("references/style.md", "# Style\n", false)],
        ),
        &cookie,
    )
    .await;

    let html = page(&app, &cookie, "release-notes", "files").await;

    let row = &html[html.find("data-file-row=\"0\"").unwrap()..];
    let row = &row[..row.find("data-file-hint").unwrap() + 100];
    assert!(
        !tag_around(row, "data-markdown-field").contains(" hidden"),
        "{row}"
    );
    assert!(tag_around(row, "data-code-field-box").contains(" hidden"));
    for (view, label) in [
        ("editor", "Editor"),
        ("split", "Split"),
        ("preview", "Preview"),
    ] {
        let button = &row[row
            .find(&format!("role=\"radio\" data-view=\"{view}\""))
            .unwrap_or_else(|| panic!("no {view} switch: {row}"))..];
        let button = &button[..button.find("</button>").unwrap()];
        assert!(button.ends_with(label), "{view}: {button}");
    }
    assert!(row.contains("Markdown."), "{row}");
    assert!(tag_around(row, "data-executable-field").contains(" hidden"));
}

#[tokio::test]
async fn the_component_gets_the_extension_lists_of_the_server() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;

    let html = page(&app, &cookie, "release-notes", "files").await;

    for part in [
        "&quot;notExecutable&quot;:[&quot;md&quot;",
        "&quot;markdown&quot;:[&quot;md&quot;,&quot;markdown&quot;]",
        "&quot;sh&quot;:&quot;Shell&quot;",
    ] {
        assert!(html.contains(part), "{part}: {html}");
    }
}

#[tokio::test]
async fn a_conflicting_pair_of_paths_names_both() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;

    let response = app
        .post(
            "/skills/release-notes",
            &save_body(
                "d",
                "",
                "files",
                &[("scripts", "a", false), ("scripts/collect.sh", "b", false)],
            ),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(
        html.contains("`scripts` and `scripts/collect.sh` clash"),
        "{html}"
    );
    assert_eq!(versions(&app, "release-notes").await, [1]);
}

#[tokio::test]
async fn a_skill_over_256_kib_is_refused_with_the_limit_in_the_error() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;

    let response = app
        .post(
            "/skills/release-notes",
            &save_body("d", &"x".repeat(300 * 1024), "content", &[]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(html.contains("256 KiB"), "{html}");
    assert_eq!(versions(&app, "release-notes").await, [1]);
}

#[tokio::test]
async fn an_empty_description_on_the_page_is_an_error_on_the_general_tab() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;

    let response = app
        .post(
            "/skills/release-notes",
            &save_body("", "b", "content", &[]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert_eq!(open_tab(&html), "general");
    assert!(html.contains("Describe what the skill is for and when to load it."));
}

#[tokio::test]
async fn the_files_tab_lists_the_files_and_hides_executable_for_text_formats() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;
    app.post(
        "/skills/release-notes",
        &save_body(
            "d",
            "b",
            "files",
            &[
                ("scripts/collect.sh", "echo", true),
                ("references/style.md", "# Style", false),
            ],
        ),
        &cookie,
    )
    .await;

    let html = page(&app, &cookie, "release-notes", "files").await;

    let files = panel(&html, "files");
    assert!(files.contains("scripts/collect.sh") && files.contains("references/style.md"));
    assert!(
        files.contains(">executable<"),
        "the tag of the executable file: {files}"
    );
    // The checkbox of a Markdown file is hidden, the one of a script is shown.
    assert!(files.contains("Executable"), "{files}");
    assert!(files.contains("data-no-executable"), "{files}");
    assert!(files.contains("Relative to the skill directory, for example scripts/collect.sh."));
}

#[tokio::test]
async fn the_versions_tab_lists_the_versions_newest_first_with_the_current_one_labeled() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;
    for body in ["two", "three"] {
        app.post(
            "/skills/release-notes",
            &save_body("d", body, "content", &[]),
            &cookie,
        )
        .await;
    }

    let html = page(&app, &cookie, "release-notes", "versions").await;

    let versions = panel(&html, "versions");
    let order: Vec<usize> = ["Version 3", "Version 2", "Version 1"]
        .iter()
        .map(|label| {
            versions
                .find(label)
                .unwrap_or_else(|| panic!("{label}: {versions}"))
        })
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    assert_eq!(versions.matches(">Current<").count(), 1);
    assert!(versions.find(">Current<").unwrap() < versions.find("Version 2").unwrap());
}

#[tokio::test]
async fn a_built_in_skill_opens_read_only_without_save_delete_generate_or_versions() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    minion_on(&app).await;

    let html = page(&app, &cookie, BASICS_SKILL, "").await;

    assert!(
        html.contains(&format!("Built in · Dark Factory {DARK_FACTORY_VERSION}")),
        "{html}"
    );
    assert_eq!(tab_labels(&html), ["General", "Content", "Files"]);
    assert!(!html.contains("type=\"submit\""), "no Save: {html}");
    assert!(!html.contains("Delete"), "{html}");
    assert!(!html.contains("Generate description"), "{html}");
    assert!(html.contains(
        "Built-in skills ship with Dark Factory and cannot be changed. Every run gets this one."
    ));
    let post = app
        .post(
            &format!("/skills/{BASICS_SKILL}"),
            &save_body("x", "y", "", &[]),
            &cookie,
        )
        .await;
    assert_eq!(post.status(), StatusCode::FORBIDDEN);
    let delete = app
        .post(&format!("/skills/{BASICS_SKILL}/delete"), "", &cookie)
        .await;
    assert_eq!(delete.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn deleting_a_used_skill_asks_naming_the_users_and_then_removes_it() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    create(&app, &cookie, "release-notes", "d").await;
    let skill: uuid::Uuid = sqlx::query_scalar("SELECT id FROM skills")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO persona_skills (persona_id, skill_id) VALUES ($1, $2)")
        .bind(seed.persona)
        .bind(skill)
        .execute(&app.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO project_skills (project_id, skill_id) VALUES ($1, $2)")
        .bind(seed.project)
        .bind(skill)
        .execute(&app.pool)
        .await
        .unwrap();

    let html = page(&app, &cookie, "release-notes", "").await;

    assert!(html.contains("Delete release-notes?"), "{html}");
    assert!(html.contains("Persona linus and project DF use this skill. Deleting it removes it from them and deletes its versions."), "{html}");
    assert!(html.contains("Runs that already got it keep it until they end."));
    assert!(html.contains("Keep skill"));

    let response = app.post("/skills/release-notes/delete", "", &cookie).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(header_str(&response, "hx-redirect"), "/skills");
    assert!(versions(&app, "release-notes").await.is_empty());
    let assigned: i64 = sqlx::query_scalar("SELECT count(*) FROM persona_skills")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(assigned, 0);
    assert_eq!(audit(&app, "skill.delete").await.len(), 1);
}

#[tokio::test]
async fn the_description_button_is_disabled_with_a_reason_while_the_minion_is_off_or_the_body_is_empty()
 {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;

    let off = page(&app, &cookie, "release-notes", "").await;
    assert!(off.contains(OFF), "{off}");
    assert!(off.contains("Generate description from the skill content"));

    minion_on(&app).await;
    let on_empty = page(&app, &cookie, "release-notes", "").await;
    assert!(!on_empty.contains(OFF));
    assert!(on_empty.contains(NO_CONTENT), "{on_empty}");
}

#[tokio::test]
async fn the_description_suggestion_is_the_sanitized_answer_for_the_body_in_the_form() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    minion_on(&app).await;
    app.minion_call.script([Ok(df_minion::CompleteReply {
        text: "\"Write release notes.\nLoad it for releases.\"".into(),
        truncated: false,
    })]);

    let response = app
        .post(
            "/minion/skill-description-suggestion",
            &form(&[("body", "Explain release notes.")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        text(response).await,
        "Write release notes. Load it for releases."
    );
    let calls = app.minion_call.calls();
    assert_eq!(calls[0].caller.job, df_minion::JobKind::SkillDescription);
    assert!(calls[0].input.contains("Explain release notes."));
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM skill_versions")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0, "nothing is stored");
}

#[tokio::test]
async fn the_description_suggestion_refuses_an_empty_body_and_a_minion_that_is_off() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let off = app
        .post(
            "/minion/skill-description-suggestion",
            &form(&[("body", "text")]),
            &cookie,
        )
        .await;
    assert_eq!(off.status(), StatusCode::CONFLICT);

    minion_on(&app).await;
    let empty = app
        .post(
            "/minion/skill-description-suggestion",
            &form(&[("body", "  ")]),
            &cookie,
        )
        .await;
    assert_eq!(empty.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(text(empty).await, NO_CONTENT);
    assert!(app.minion_call.calls().is_empty());
}

#[tokio::test]
async fn a_failed_description_call_answers_with_the_marked_bad_gateway_and_the_page_has_the_error_text()
 {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "release-notes", "d").await;
    minion_on(&app).await;
    app.minion_call
        .script([Err(df_minion::ModelCallError::Retryable(
            "UNAVAILABLE: gone".into(),
        ))]);

    let response = app
        .post(
            "/minion/skill-description-suggestion",
            &form(&[("body", "text")]),
            &cookie,
        )
        .await;
    let html = page(&app, &cookie, "release-notes", "").await;

    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert!(
        html.contains("The factory minion could not write a description. Try again."),
        "{html}"
    );
}
