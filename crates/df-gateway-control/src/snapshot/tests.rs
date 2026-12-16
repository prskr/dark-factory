//! Tests of the policy snapshot: Git routes, forge credentials and push policies.

use super::*;
use df_db::HostScope;
use uuid::Uuid;

fn run(project: Uuid, key: &str) -> ActiveRun {
    ActiveRun {
        run_id: Uuid::now_v7(),
        pod_ip: "10.0.0.1".into(),
        task_id: Uuid::now_v7(),
        task_key: format!("{key}-1"),
        run_number: 2,
        project_id: project,
        project_key: key.into(),
        persona_id: Uuid::now_v7(),
        repo_url: "https://example.test/r.git".into(),
        base_branch: "main".into(),
        task_branch: format!("factory/task/{key}-1"),
        rewrite_policy: RewritePolicy::WithLease,
        commit_identity: df_core::CommitIdentity {
            name: "Linus".into(),
            email: "linus@example.org".into(),
        },
        signing_public_key: None,
        forge_credential: None,
        read_only: false,
    }
}

fn settings() -> GitSettings {
    GitSettings {
        username: "dark-factory".into(),
        allow_plain_http: false,
    }
}

fn assemble(version: u64, runs: &[ActiveRun], entries: &[HostEntry]) -> PolicyUpdate {
    assemble_with(version, runs, entries, &settings(), &PushData::default())
}

fn assemble_with(
    version: u64,
    runs: &[ActiveRun],
    entries: &[HostEntry],
    git: &GitSettings,
    push: &PushData,
) -> PolicyUpdate {
    assemble_routed(version, runs, entries, &RoutingTable::default(), git, push)
}

fn assemble_routed(
    version: u64,
    runs: &[ActiveRun],
    entries: &[HostEntry],
    routes: &RoutingTable,
    git: &GitSettings,
    push: &PushData,
) -> PolicyUpdate {
    assemble_refusing(
        version,
        runs,
        entries,
        &Refusals::default(),
        routes,
        git,
        push,
    )
}

fn assemble_refusing(
    version: u64,
    runs: &[ActiveRun],
    entries: &[HostEntry],
    refusals: &Refusals,
    routes: &RoutingTable,
    git: &GitSettings,
    push: &PushData,
) -> PolicyUpdate {
    super::assemble(
        version,
        runs,
        &Egress { entries, refusals },
        &Routing { git, routes },
        push,
        &HashMap::new(),
        &McpData::default(),
    )
}

fn entry(scope: HostScope, host: &str) -> HostEntry {
    HostEntry {
        id: Uuid::now_v7(),
        scope,
        host: host.into(),
        port: 443,
    }
}

#[test]
fn effective_allowlist_is_the_union_of_instance_own_project_and_own_task_entries() {
    let (df, other) = (Uuid::now_v7(), Uuid::now_v7());
    let (df_run, other_run) = (run(df, "DF"), run(other, "WEB"));
    let update = assemble(
        9,
        &[df_run.clone(), other_run],
        &[
            entry(HostScope::Instance, "api.anthropic.com"),
            entry(HostScope::Project(df), "*.crates.io"),
            entry(HostScope::Project(other), "pypi.org"),
            entry(HostScope::Task(df_run.task_id), "files.pythonhosted.org"),
            entry(HostScope::Task(Uuid::now_v7()), "registry.npmjs.org"),
        ],
    );
    assert_eq!(update.version, 9);
    let sandboxes = update.snapshot.unwrap().sandboxes;
    assert!(sandboxes.iter().all(|sandbox| sandbox.run_number == 2));
    let hosts = |sandbox: &SandboxEntry| -> Vec<(String, String)> {
        sandbox
            .hosts
            .iter()
            .map(|h| (h.pattern.clone(), h.scope.clone()))
            .collect()
    };
    assert_eq!(
        hosts(&sandboxes[0]),
        [
            ("api.anthropic.com".to_string(), "instance".to_string()),
            ("*.crates.io".to_string(), "project".to_string()),
            ("files.pythonhosted.org".to_string(), "task".to_string())
        ]
    );
    assert_eq!(
        hosts(&sandboxes[1]),
        [
            ("api.anthropic.com".to_string(), "instance".to_string()),
            ("pypi.org".to_string(), "project".to_string())
        ]
    );
    assert_eq!(sandboxes[0].task_key, "DF-1");
    assert_eq!(sandboxes[0].project_key, "DF");
}

#[test]
fn no_runs_is_an_empty_snapshot() {
    let update = assemble(1, &[], &[entry(HostScope::Instance, "x.com")]);
    assert!(update.snapshot.unwrap().sandboxes.is_empty());
}

#[test]
fn a_run_gets_full_ref_names_and_the_commit_identity_in_its_git_route() {
    let update = assemble(1, &[run(Uuid::now_v7(), "DF")], &[]);
    let route = update.snapshot.unwrap().sandboxes[0].git.clone().unwrap();
    assert_eq!(route.upstream_url, "https://example.test/r.git");
    assert_eq!(route.base_branch, "refs/heads/main");
    assert_eq!(route.task_branch, "refs/heads/factory/task/DF-1");
    assert_eq!(route.wip_branch, "refs/heads/factory/wip/DF-1");
    assert_eq!(route.credential_ref, "");
    assert_eq!(
        (route.commit_name.as_str(), route.commit_email.as_str()),
        ("Linus", "linus@example.org")
    );
}

#[test]
fn a_chat_run_gets_a_read_only_git_route_without_task_and_wip_branches() {
    let mut chat = run(Uuid::now_v7(), "DF");
    chat.task_key = "DF-12-CHAT".into();
    chat.task_branch = String::new();
    chat.read_only = true;

    let update = assemble(1, &[chat, run(Uuid::now_v7(), "DF")], &[]);

    let sandboxes = update.snapshot.unwrap().sandboxes;
    let chat_route = sandboxes[0].git.clone().unwrap();
    assert!(chat_route.read_only);
    assert_eq!(chat_route.task_branch, "");
    assert_eq!(chat_route.wip_branch, "");
    assert_eq!(chat_route.base_branch, "refs/heads/main");
    assert!(!sandboxes[1].git.clone().unwrap().read_only);
}

#[test]
fn a_read_only_workspace_gets_a_read_only_route_whatever_its_key_says() {
    let mut read_only = run(Uuid::now_v7(), "DF");
    read_only.read_only = true;
    // A key and a stored branch of a writable task: only the property decides.
    assert_eq!(read_only.task_key, "DF-1");
    assert_eq!(read_only.task_branch, "factory/task/DF-1");

    let update = assemble(1, &[read_only], &[]);

    let route = update.snapshot.unwrap().sandboxes[0].git.clone().unwrap();
    assert!(route.read_only);
    assert_eq!(route.task_branch, "");
    assert_eq!(route.wip_branch, "");
    assert_eq!(route.base_branch, "refs/heads/main");
}

// Design D3 of `read-only-subtasks`: a read-only subtask (kind `task`, key `DF-21`, no branch) is
// routed read-only on the branch of its base task, with no task and no WIP branch, so every ref
// update is rejected.
#[test]
fn a_read_only_subtask_gets_a_read_only_route_on_its_base_branch_without_task_and_wip_branches() {
    let mut subtask = run(Uuid::now_v7(), "DF");
    subtask.task_key = "DF-21".into();
    subtask.task_branch = String::new();
    subtask.base_branch = "factory/task/DF-20".into();
    subtask.read_only = true;

    let update = assemble(1, &[subtask], &[]);

    let route = update.snapshot.unwrap().sandboxes[0].git.clone().unwrap();
    assert!(route.read_only);
    assert_eq!(route.base_branch, "refs/heads/factory/task/DF-20");
    assert_eq!(route.task_branch, "");
    assert_eq!(route.wip_branch, "");
}

#[test]
fn a_run_on_an_existing_branch_routes_that_branch_with_the_rewrite_policy() {
    let mut existing = run(Uuid::now_v7(), "DF");
    existing.task_branch = "renovate/serde-1.x".into();
    existing.base_branch = "release/1.2".into();
    existing.rewrite_policy = RewritePolicy::Never;
    let update = assemble(1, &[existing], &[]);
    let route = update.snapshot.unwrap().sandboxes[0].git.clone().unwrap();
    assert_eq!(route.task_branch, "refs/heads/renovate/serde-1.x");
    assert_eq!(route.base_branch, "refs/heads/release/1.2");
    assert_eq!(route.wip_branch, "refs/heads/factory/wip/DF-1");
    assert_eq!(route.rewrite_policy(), pb::RewritePolicy::Never);
}

#[test]
fn a_repository_that_is_not_https_gets_no_git_route() {
    let mut ssh = run(Uuid::now_v7(), "DF");
    ssh.repo_url = "ssh://git@example.test/r.git".into();
    let update = assemble(1, &[ssh], &[]);
    assert_eq!(update.snapshot.unwrap().sandboxes[0].git, None);
}

#[test]
fn a_plain_http_repository_gets_a_git_route_only_when_plain_http_is_allowed() {
    let mut plain = run(Uuid::now_v7(), "DF");
    plain.repo_url = "http://forgejo.forgejo.svc:3000/factory/demo".into();
    let runs = [plain];
    let update = assemble(1, &runs, &[]);
    assert_eq!(update.snapshot.unwrap().sandboxes[0].git, None);

    let allowing = GitSettings {
        allow_plain_http: true,
        ..settings()
    };
    let update = assemble_with(1, &runs, &[], &allowing, &PushData::default());
    let route = update.snapshot.unwrap().sandboxes[0].git.clone().unwrap();
    assert_eq!(
        route.upstream_url,
        "http://forgejo.forgejo.svc:3000/factory/demo"
    );
}

#[test]
fn every_project_of_a_run_gets_one_push_policy_with_the_defaults_unless_stored() {
    let (df, web) = (Uuid::now_v7(), Uuid::now_v7());
    let runs = [run(df, "DF"), run(df, "DF"), run(web, "WEB")];
    let stored = PushPolicy {
        protected_globs: vec!["deploy/**".into()],
        protected_mode: CheckMode::Reject,
        hidden_globs: vec!["talos/**".into()],
        max_blob_bytes: 1024,
        linear_history: true,
        ..PushPolicy::default()
    };
    let push = PushData {
        policies: HashMap::from([(web, stored)]),
        ..PushData::default()
    };

    let update = assemble_with(1, &runs, &[], &settings(), &push);

    let policies = update.snapshot.unwrap().push_policies;
    assert_eq!(policies.len(), 2);
    let defaults = &policies["DF"];
    assert_eq!(
        defaults.protected_globs,
        push_checks::DEFAULT_PROTECTED_GLOBS
    );
    assert_eq!(
        (
            defaults.protected_mode(),
            defaults.secret_mode(),
            defaults.size_mode()
        ),
        (
            pb::CheckMode::Approval,
            pb::CheckMode::Approval,
            pb::CheckMode::Approval
        )
    );
    assert_eq!(defaults.max_blob_bytes, 5 * 1024 * 1024);
    assert!(!defaults.linear_history);
    let web = &policies["WEB"];
    assert_eq!(web.protected_globs, ["deploy/**"]);
    assert_eq!(web.hidden_globs, ["talos/**"]);
    assert!(defaults.hidden_globs.is_empty());
    assert_eq!(
        (web.protected_mode(), web.secret_mode()),
        (pb::CheckMode::Reject, pb::CheckMode::Approval)
    );
    assert_eq!((web.max_blob_bytes, web.linear_history), (1024, true));
}

#[test]
fn a_sandbox_gets_the_exceptions_of_its_task_only() {
    let project = Uuid::now_v7();
    let (first, second) = (run(project, "DF"), run(project, "DF"));
    let push = PushData {
        exceptions: HashMap::from([(first.task_id, vec!["path:CODEOWNERS".to_string()])]),
        ..PushData::default()
    };

    let update = assemble_with(1, &[first, second], &[], &settings(), &push);

    let sandboxes = update.snapshot.unwrap().sandboxes;
    assert_eq!(sandboxes[0].exceptions, ["path:CODEOWNERS"]);
    assert!(sandboxes[1].exceptions.is_empty());
}

#[test]
fn deny_rules_are_in_the_snapshot_and_refused_pairs_in_the_sandboxes_of_their_task() {
    let project = Uuid::now_v7();
    let (first, second) = (run(project, "DF"), run(project, "DF"));
    let refusals = Refusals {
        deny_rules: vec!["*.datadoghq.com".into()],
        refused: HashMap::from([(
            first.task_id,
            vec![
                ("example.com".to_string(), 443),
                ("a.example.org".into(), 8443),
            ],
        )]),
    };

    let update = assemble_refusing(
        1,
        &[first, second],
        &[],
        &refusals,
        &RoutingTable::default(),
        &settings(),
        &PushData::default(),
    );

    let snapshot = update.snapshot.unwrap();
    assert_eq!(snapshot.deny_rules, ["*.datadoghq.com"]);
    let pairs = |sandbox: &SandboxEntry| -> Vec<(String, u32)> {
        sandbox
            .refused
            .iter()
            .map(|pair| (pair.host.clone(), pair.port))
            .collect()
    };
    assert_eq!(
        pairs(&snapshot.sandboxes[0]),
        [
            ("example.com".to_string(), 443),
            ("a.example.org".into(), 8443)
        ]
    );
    assert!(snapshot.sandboxes[1].refused.is_empty());
}

use std::sync::Arc;

use df_core::config::{HostRoute, HostWithApiUrl};
use df_core::testing::{FakeCredentialTokens, fixed_token};
use df_core::{
    ApiUrl, CredentialRefId, CredentialToken, CredentialTokenError, PluginConfig, SecretError,
    SecretRef,
};

fn credential(name: &str) -> CredentialRef {
    CredentialRef {
        id: CredentialRefId::new(),
        name: name.into(),
        kind: CredentialKind::Token {
            secret_ref: SecretRef::parse(&format!("k8s://{name}/token")).unwrap(),
        },
    }
}

fn github_app(name: &str) -> CredentialRef {
    CredentialRef {
        id: CredentialRefId::new(),
        name: name.into(),
        kind: CredentialKind::GitHubApp {
            secret_ref: SecretRef::parse("k8s://gh-app/private-key").unwrap(),
            app_id: 12345,
            installation_id: 678,
            api_url: ApiUrl::parse("https://api.github.com").unwrap(),
        },
    }
}

/// github.com is served by the GitHub plugin, git.example.org by the Forgejo plugin.
fn routes() -> RoutingTable {
    let claim = |host: &str, api_url: &str| {
        let mut config = PluginConfig::new("/p.wasm");
        config.hosts = vec![HostRoute::WithApiUrl(HostWithApiUrl {
            host: host.into(),
            api_url: api_url.into(),
        })];
        config
    };
    RoutingTable::from_plugins(&std::collections::BTreeMap::from([
        (
            "github".to_string(),
            claim("github.com", "https://api.github.com"),
        ),
        (
            "forgejo".to_string(),
            claim("git.example.org", "https://git.example.org"),
        ),
    ]))
    .unwrap()
}

fn run_on(repo_url: &str, key: &str, credential: &CredentialRef) -> ActiveRun {
    ActiveRun {
        repo_url: repo_url.into(),
        forge_credential: Some(credential.clone()),
        ..run(Uuid::now_v7(), key)
    }
}

#[tokio::test]
async fn only_credentials_of_built_git_routes_are_asked_once_each() {
    let shared = credential("shared");
    let unused = credential("unused");
    let mut first = run(Uuid::now_v7(), "DF");
    first.forge_credential = Some(shared.clone());
    let mut second = run(Uuid::now_v7(), "WEB");
    second.forge_credential = Some(shared.clone());
    let mut no_route = run(Uuid::now_v7(), "SSH");
    no_route.repo_url = "ssh://git@example.test/r.git".into();
    no_route.forge_credential = Some(unused.clone());
    let runs = [first, second, no_route];
    let update = assemble(1, &runs, &[]);
    let tokens = FakeCredentialTokens::new();
    tokens.push_fixed(shared.id, "shared-token");
    tokens.push_fixed(unused.id, "unused-token");

    let credentials = forge_credentials(
        &tokens,
        &runs,
        &update.snapshot.unwrap().sandboxes,
        "dark-factory",
    )
    .await;

    assert_eq!(tokens.token_calls(shared.id), 1);
    assert_eq!(tokens.token_calls(unused.id), 0);
    assert_eq!(
        credentials.keys().collect::<Vec<_>>(),
        [&shared.id.to_string()]
    );
}

// Scenario "Token credential" keeps `agent.gitUsername`.
#[tokio::test]
async fn token_credential_keeps_the_instance_git_user_name() {
    let token = credential("forge");
    let runs = [run_on("https://git.example.org/o/r.git", "DF", &token)];
    let update = assemble_routed(1, &runs, &[], &routes(), &settings(), &PushData::default());
    let tokens = FakeCredentialTokens::new();
    tokens.push_fixed(token.id, "pat");

    let credentials = forge_credentials(
        &tokens,
        &runs,
        &update.snapshot.unwrap().sandboxes,
        "dark-factory",
    )
    .await;

    let sent = &credentials[&token.id.to_string()];
    assert_eq!(
        (sent.username.as_str(), sent.password.as_str()),
        ("dark-factory", "pat")
    );
}

// Scenario "GitHub App credential".
#[tokio::test]
async fn github_app_credential_is_sent_as_x_access_token_with_the_minted_password() {
    let app = github_app("gh-app");
    let runs = [run_on("https://github.com/o/r.git", "DF", &app)];
    let update = assemble_routed(1, &runs, &[], &routes(), &settings(), &PushData::default());
    let tokens = FakeCredentialTokens::new();
    tokens.push(
        app.id,
        Ok(CredentialToken {
            git_username: Some("x-access-token"),
            ..fixed_token("ghs_minted")
        }),
    );
    let sandboxes = update.snapshot.unwrap().sandboxes;
    assert_eq!(
        sandboxes[0].git.as_ref().unwrap().credential_ref,
        app.id.to_string()
    );

    let credentials = forge_credentials(&tokens, &runs, &sandboxes, "dark-factory").await;

    let sent = &credentials[&app.id.to_string()];
    assert_eq!(
        (sent.username.as_str(), sent.password.as_str()),
        ("x-access-token", "ghs_minted")
    );
}

// Scenario "Credential shared by a GitHub and a Forgejo project".
#[tokio::test]
async fn github_app_shared_with_a_forgejo_project_stays_on_the_github_route() {
    let (captured, _guard) = df_telemetry::testing::capture("warn");
    let app = github_app("gh-app");
    let runs = [
        run_on("https://github.com/o/r.git", "GH", &app),
        run_on("https://git.example.org/o/r.git", "FJ", &app),
    ];
    let update = assemble_routed(1, &runs, &[], &routes(), &settings(), &PushData::default());
    let tokens = FakeCredentialTokens::new();
    tokens.push_fixed(app.id, "ghs_minted");

    let sandboxes = update.snapshot.unwrap().sandboxes;
    let credential_of = |i: usize| sandboxes[i].git.as_ref().unwrap().credential_ref.clone();
    assert_eq!(credential_of(0), app.id.to_string());
    assert_eq!(credential_of(1), "");
    let log = captured.text();
    assert!(log.contains("gh-app") && log.contains("FJ"), "{log}");
    let credentials = forge_credentials(&tokens, &runs, &sandboxes, "dark-factory").await;
    assert_eq!(credentials.len(), 1);
    assert_eq!(tokens.token_calls(app.id), 1);
}

#[tokio::test]
async fn github_app_asked_for_by_no_route_is_not_asked_for_a_token() {
    let app = github_app("gh-app");
    let runs = [run_on("https://git.example.org/o/r.git", "FJ", &app)];
    let update = assemble_routed(1, &runs, &[], &routes(), &settings(), &PushData::default());
    let tokens = FakeCredentialTokens::new();
    tokens.push_fixed(app.id, "ghs_minted");

    let credentials = forge_credentials(
        &tokens,
        &runs,
        &update.snapshot.unwrap().sandboxes,
        "dark-factory",
    )
    .await;

    assert!(credentials.is_empty());
    assert_eq!(tokens.token_calls(app.id), 0);
}

fn oauth(name: &str, issuer: &str) -> CredentialRef {
    CredentialRef {
        id: CredentialRefId::new(),
        name: name.into(),
        kind: CredentialKind::OAuth {
            issuer: Some(issuer.to_owned()),
            resource: None,
        },
    }
}

// Scenario "Push with an OAuth credential" and "Token renewed in the snapshot".
#[tokio::test]
async fn oauth_credential_is_sent_with_the_instance_git_user_name_and_the_current_token() {
    let app = oauth("forgejo-app", "https://git.example.org");
    let runs = [run_on("https://git.example.org/o/r.git", "DF", &app)];
    let update = assemble_routed(1, &runs, &[], &routes(), &settings(), &PushData::default());
    let sandboxes = update.snapshot.unwrap().sandboxes;
    let tokens = FakeCredentialTokens::new();
    tokens.push_fixed(app.id, "oauth-1");
    tokens.push_fixed(app.id, "oauth-2");

    let first = forge_credentials(&tokens, &runs, &sandboxes, "dark-factory").await;
    let second = forge_credentials(&tokens, &runs, &sandboxes, "dark-factory").await;

    let sent = &first[&app.id.to_string()];
    assert_eq!(
        (sent.username.as_str(), sent.password.as_str()),
        ("dark-factory", "oauth-1")
    );
    assert_eq!(second[&app.id.to_string()].password, "oauth-2");
}

// Scenario "Credential of another Forgejo instance".
#[tokio::test]
async fn oauth_credential_of_another_instance_gets_no_route_credential_and_a_warning_with_both_urls()
 {
    let (captured, _guard) = df_telemetry::testing::capture("warn");
    let app = oauth("forgejo-app", "https://elsewhere.example.com");
    let runs = [run_on("https://git.example.org/o/r.git", "FJ", &app)];
    let update = assemble_routed(1, &runs, &[], &routes(), &settings(), &PushData::default());
    let tokens = FakeCredentialTokens::new();
    tokens.push_fixed(app.id, "oauth-1");

    let sandboxes = update.snapshot.unwrap().sandboxes;
    let credentials = forge_credentials(&tokens, &runs, &sandboxes, "dark-factory").await;

    assert_eq!(sandboxes[0].git.as_ref().unwrap().credential_ref, "");
    assert!(credentials.is_empty());
    assert_eq!(tokens.token_calls(app.id), 0);
    let log = captured.text();
    for part in [
        "forgejo-app",
        "https://elsewhere.example.com",
        "https://git.example.org",
    ] {
        assert!(log.contains(part), "{part} in {log}");
    }
}

// Scenario "Credential that needs authorization".
#[tokio::test]
async fn credential_that_needs_authorization_is_left_out_with_a_warning_naming_it() {
    let (captured, _guard) = df_telemetry::testing::capture("warn");
    let app = oauth("forgejo-app", "https://git.example.org");
    let runs = [run_on("https://git.example.org/o/r.git", "DF", &app)];
    let update = assemble_routed(1, &runs, &[], &routes(), &settings(), &PushData::default());
    let tokens = FakeCredentialTokens::new();
    tokens.push(
        app.id,
        Err(CredentialTokenError::NotConnected {
            credential: "forgejo-app".into(),
            reason: Some(df_core::AuthorizationNeededReason::RefreshRejected),
        }),
    );

    let credentials = forge_credentials(
        &tokens,
        &runs,
        &update.snapshot.unwrap().sandboxes,
        "dark-factory",
    )
    .await;

    assert!(credentials.is_empty());
    assert!(captured.text().contains("forgejo-app"));
}

#[tokio::test]
async fn token_error_leaves_the_credential_out_and_logs_its_name_without_a_value() {
    let (captured, _guard) = df_telemetry::testing::capture("warn");
    let token = credential("forge");
    let runs = [run_on("https://git.example.org/o/r.git", "DF", &token)];
    let update = assemble_routed(1, &runs, &[], &routes(), &settings(), &PushData::default());
    let tokens = FakeCredentialTokens::new();
    tokens.push(
        token.id,
        Err(CredentialTokenError::Secret {
            credential: "forge".into(),
            source: SecretError::Backend("store is down".into()),
        }),
    );

    let credentials = forge_credentials(
        &tokens,
        &runs,
        &update.snapshot.unwrap().sandboxes,
        "dark-factory",
    )
    .await;

    assert!(credentials.is_empty());
    assert!(captured.text().contains("forge"));
}

/// A clock the test moves.
struct TestClock(std::sync::Mutex<jiff::Timestamp>);

impl df_plugins::Clock for TestClock {
    fn now(&self) -> jiff::Timestamp {
        *self.0.lock().unwrap()
    }
}

/// Answers each mint with the token `ghs_<n>`, valid for one hour from the test clock.
struct Mints {
    clock: Arc<TestClock>,
    count: std::sync::atomic::AtomicUsize,
}

impl wiremock::Respond for Mints {
    fn respond(&self, _request: &wiremock::Request) -> wiremock::ResponseTemplate {
        let n = self.count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let expires =
            df_plugins::Clock::now(self.clock.as_ref()) + jiff::SignedDuration::from_mins(60);
        wiremock::ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "token": format!("ghs_{n}"),
            "expires_at": expires.to_string(),
        }))
    }
}

// Scenario "Token renewed in the snapshot", with the real token implementation.
#[tokio::test]
async fn token_with_8_minutes_left_is_renewed_in_the_next_snapshot() {
    use rsa::pkcs1::EncodeRsaPrivateKey;
    use wiremock::matchers::{method, path};

    let server = wiremock::MockServer::start().await;
    let clock = Arc::new(TestClock(std::sync::Mutex::new(jiff::Timestamp::now())));
    wiremock::Mock::given(method("GET"))
        .and(path("/app"))
        .respond_with(
            wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!({"slug": "acme"})),
        )
        .mount(&server)
        .await;
    wiremock::Mock::given(method("POST"))
        .and(path("/app/installations/678/access_tokens"))
        .respond_with(Mints {
            clock: clock.clone(),
            count: std::sync::atomic::AtomicUsize::new(0),
        })
        .mount(&server)
        .await;
    let mut config = PluginConfig::new("/p.wasm");
    config.hosts = vec![HostRoute::WithApiUrl(HostWithApiUrl {
        host: "github.example".into(),
        api_url: server.uri(),
    })];
    let routes = RoutingTable::from_plugins_allowing_plain_http(&std::collections::BTreeMap::from(
        [("github".to_string(), config)],
    ))
    .unwrap();
    let mut app = github_app("gh-app");
    let CredentialKind::GitHubApp { api_url, .. } = &mut app.kind else {
        panic!("a GitHub App credential");
    };
    *api_url = ApiUrl::parse(&server.uri()).unwrap();
    let key = rsa::PrivateKey::new(&mut getrandom::SysRng, 2048).unwrap();
    let secrets = df_core::testing::FakeSecretStore::new();
    secrets.insert(
        app.secret_ref().unwrap(),
        key.to_pkcs1_pem(rsa::pkcs8::LineEnding::LF)
            .unwrap()
            .to_string(),
    );
    let tokens = df_plugins::HostCredentialTokens::with_clock(
        Arc::new(secrets),
        routes.clone(),
        clock.clone(),
    )
    .unwrap();
    let runs = [run_on("https://github.example/o/r.git", "DF", &app)];
    let update = assemble_routed(1, &runs, &[], &routes, &settings(), &PushData::default());
    let sandboxes = update.snapshot.unwrap().sandboxes;
    let password = |credentials: HashMap<String, ForgeCredential>| {
        credentials[&app.id.to_string()].password.clone()
    };

    let first = forge_credentials(&tokens, &runs, &sandboxes, "dark-factory").await;
    *clock.0.lock().unwrap() += jiff::SignedDuration::from_mins(52);
    let second = forge_credentials(&tokens, &runs, &sandboxes, "dark-factory").await;

    assert_eq!(password(first), "ghs_1");
    assert_eq!(password(second), "ghs_2");
}
