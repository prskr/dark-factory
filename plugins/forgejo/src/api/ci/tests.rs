use std::cell::RefCell;
use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;
use forge_common::log::StderrLog;

const STATUS: &str = "/api/v1/repos/o/r/commits/feature%2Fx/status";

/// Answers by path without query (404 for anything unknown) and records the requests.
#[derive(Default)]
struct Routes {
    responses: RefCell<HashMap<String, Response>>,
    requests: RefCell<Vec<Request>>,
    warnings: RefCell<Vec<String>>,
}

use super::super::Response;

impl Log for &Routes {
    fn warn(&self, message: &str) {
        self.warnings.borrow_mut().push(message.to_string());
    }
}

impl Transport for &Routes {
    fn send(&self, request: Request) -> Result<Response, Error> {
        let path = request
            .path
            .split('?')
            .next()
            .unwrap_or_default()
            .to_string();
        let page_two = request.path.contains("page=2");
        self.requests.borrow_mut().push(request);
        let found = self.responses.borrow().get(&path).cloned();
        // Listings of statuses have a second, empty page.
        Ok(match found {
            // As Forgejo does: `null`, not `[]`.
            Some(_) if page_two => json_response(200, &json!({"statuses": null})),
            Some(r) => r,
            None => json_response(404, &json!({"message": format!("no route {path}")})),
        })
    }
}

impl Routes {
    fn get(&self, path: &str, body: &Value) {
        self.responses
            .borrow_mut()
            .insert(path.to_string(), json_response(200, body));
    }

    fn fail(&self, path: &str, status: u16) {
        self.responses.borrow_mut().insert(
            path.to_string(),
            json_response(status, &json!({"message": "refused"})),
        );
    }

    fn version(&self, version: &str) {
        self.get("/api/v1/version", &json!({ "version": version }));
    }

    fn paths(&self) -> Vec<String> {
        self.requests
            .borrow()
            .iter()
            .map(|r| r.path.clone())
            .collect()
    }
}

fn json_response(status: u16, body: &Value) -> Response {
    Response {
        status,
        retry_after: None,
        body: body.to_string().into_bytes(),
    }
}

fn repo() -> RepoRef {
    RepoRef {
        owner: "o".into(),
        name: "r".into(),
    }
}

fn forgejo(routes: &Routes) -> Forgejo<&Routes, &Routes> {
    Forgejo::new(routes, routes, Vec::new())
}

fn statuses() -> Value {
    json!({
        "state": "failure", "sha": "abc123",
        "statuses": [
            {"context": "ci / test (pull_request)", "status": "failure", "target_url": "/o/r/actions/runs/5/jobs/1"},
            // A workflow without `name:` has an empty name in its context.
            {"context": "/ lint (pull_request)", "status": "success", "target_url": "/o/r/actions/runs/5/jobs/0"},
            {"context": "deploy-preview", "status": "pending", "target_url": "https://preview"},
        ]
    })
}

/// Run number 5 of the repository, in the shape Forgejo 16 and 17 answer (checked against
/// codeberg.org): the run has no workflow name, its jobs are a bare array in the order of the job
/// positions.
fn actions(routes: &Routes) {
    routes.get(
        "/api/v1/repos/o/r/actions/runs",
        &json!({"total_count": 1, "workflow_runs": [{
            "id": 9005, "index_in_repo": 5, "title": "Fix it", "workflow_id": "ci.yml",
            "event": "pull_request", "trigger_event": "pull_request", "commit_sha": "abc123",
            "html_url": "https://git/o/r/actions/runs/5",
        }]}),
    );
    routes.get(
        "/api/v1/repos/o/r/actions/runs/9005/jobs",
        &json!([
            {"id": 811, "run_id": 9005, "name": "lint", "status": "success"},
            {"id": 812, "run_id": 9005, "name": "test", "status": "failure"},
        ]),
    );
}

#[test]
fn v16_checks_carry_the_job_id_of_forgejo_actions_jobs() -> anyhow::Result<()> {
    let routes = Routes::default();
    routes.version("16.0.0+gitea-1.22.0");
    routes.get(STATUS, &statuses());
    actions(&routes);

    let status = forgejo(&routes).ci_status(&repo(), "feature/x")?;

    assert_eq!(status.state, CiState::Failure);
    let checks: Vec<_> = status
        .checks
        .iter()
        .map(|c| (c.name.as_str(), c.state, c.job_id, c.url.as_deref()))
        .collect();
    assert_eq!(
        checks,
        [
            (
                "ci / test (pull_request)",
                CiState::Failure,
                Some(812),
                Some("/o/r/actions/runs/5/jobs/1")
            ),
            (
                "/ lint (pull_request)",
                CiState::Success,
                Some(811),
                Some("/o/r/actions/runs/5/jobs/0")
            ),
            (
                "deploy-preview",
                CiState::Pending,
                None,
                Some("https://preview")
            ),
        ]
    );
    // Both checks belong to run 5: it is read once.
    let actions: Vec<_> = routes
        .paths()
        .into_iter()
        .filter(|p| p.contains("/actions/"))
        .collect();
    assert_eq!(
        actions,
        [
            "/api/v1/repos/o/r/actions/runs?run_number=5&limit=1",
            "/api/v1/repos/o/r/actions/runs/9005/jobs"
        ]
    );
    Ok(())
}

#[test]
fn a_status_of_another_ci_whose_url_looks_like_a_run_has_no_job_id() -> anyhow::Result<()> {
    let routes = Routes::default();
    routes.version("17.0.5");
    routes.get(
        STATUS,
        &json!({"sha": "abc123", "statuses": [{
            // The same run number, position and job name as the local run 5.
            "context": "ci / test (push)", "status": "success",
            "target_url": "https://elsewhere/o/r/actions/runs/5/jobs/1",
        }]}),
    );
    actions(&routes);

    let status = forgejo(&routes).ci_status(&repo(), "feature/x")?;

    assert_eq!(status.checks[0].job_id, None);
    Ok(())
}

#[test]
fn a_refused_or_failed_actions_lookup_keeps_the_checks_and_warns() -> anyhow::Result<()> {
    for code in [403, 500] {
        let routes = Routes::default();
        routes.version("17.0.5");
        routes.get(STATUS, &statuses());
        routes.fail("/api/v1/repos/o/r/actions/runs", code);

        let status = forgejo(&routes).ci_status(&repo(), "feature/x")?;

        assert_eq!((status.state, status.checks.len()), (CiState::Failure, 3));
        assert!(status.checks.iter().all(|c| c.job_id.is_none()));
        let warnings = routes.warnings.borrow();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("run 5") && warnings[0].contains("refused"));
    }
    Ok(())
}

#[test]
fn a_rate_limited_actions_lookup_fails_so_the_host_retries_it() {
    let routes = Routes::default();
    routes.version("17.0.5");
    routes.get(STATUS, &statuses());
    routes.fail("/api/v1/repos/o/r/actions/runs", 429);

    let err = forgejo(&routes)
        .ci_status(&repo(), "feature/x")
        .unwrap_err();

    assert!(matches!(err, Error::RateLimited(_)), "{err:?}");
}

/// Forgejo replaces the placeholder of a dynamic matrix by its jobs, so later jobs move up while
/// the links of older statuses keep the old position.
#[test]
fn a_moved_job_is_found_by_its_exact_name() {
    let job = |id, name: &str| ApiJob {
        id,
        name: name.into(),
    };
    let jobs = HashMap::from([(
        5,
        vec![
            job(1, "build (arm)"),
            job(2, "build"),
            job(3, "twice"),
            job(4, "twice"),
        ],
    )]);
    let id = |context: &str, position: usize| {
        let status = ApiStatus {
            context: context.into(),
            status: "failure".into(),
            target_url: format!("/o/r/actions/runs/5/jobs/{position}"),
        };
        job_id(&status, &jobs)
    };

    assert_eq!(id("ci / build (arm) (push)", 1), Some(1));
    assert_eq!(id("ci / build (push)", 0), Some(2));
    assert_eq!(id("ci / build (push)", 9), Some(2));
    // The position tells jobs with the same name apart; without it the job stays unknown.
    assert_eq!(id("ci / twice (push)", 3), Some(4));
    assert_eq!(id("ci / twice (push)", 0), None);
    assert_eq!(id("ci / gone (push)", 1), None);
}

#[test]
fn a_skipped_job_does_not_keep_the_ref_pending() -> anyhow::Result<()> {
    let routes = Routes::default();
    routes.version("17.0.5");
    routes.get(
        STATUS,
        &json!({"sha": "abc123", "statuses": [
            {"context": "ci / test (push)", "status": "success", "target_url": ""},
            {"context": "ci / release (push)", "status": "skipped", "target_url": ""},
        ]}),
    );

    let status = forgejo(&routes).ci_status(&repo(), "feature/x")?;

    assert_eq!(status.state, CiState::Success);
    Ok(())
}

#[test]
fn the_run_and_job_position_are_read_from_the_target_url() {
    assert_eq!(run_and_position("/o/r/actions/runs/5/jobs/1"), Some((5, 1)));
    assert_eq!(
        run_and_position("/git/o/r/actions/runs/5/jobs/1/attempt/2"),
        Some((5, 1))
    );
    // Forgejo's own links have no host.
    assert_eq!(
        run_and_position("https://git/o/r/actions/runs/5/jobs/1"),
        None
    );
    assert_eq!(run_and_position("/o/r/actions/runs/5"), None);
    assert_eq!(run_and_position("https://preview"), None);
    assert_eq!(run_and_position(""), None);
}

#[test]
fn v15_checks_have_state_and_url_without_job_id() -> anyhow::Result<()> {
    let routes = Routes::default();
    routes.version("15.0.1+gitea-1.22.0");
    routes.get(STATUS, &statuses());

    let status = forgejo(&routes).ci_status(&repo(), "feature/x")?;

    assert_eq!(status.state, CiState::Failure);
    assert!(status.checks.iter().all(|c| c.job_id.is_none()));
    assert_eq!(status.checks.len(), 3);
    assert!(!routes.paths().iter().any(|p| p.contains("/actions/")));
    Ok(())
}

#[test]
fn a_repository_without_actions_still_has_its_statuses() -> anyhow::Result<()> {
    let routes = Routes::default();
    routes.version("16.0.0");
    routes.get(STATUS, &statuses());
    // `/actions/runs` is not routed: Forgejo answers 404.

    let status = forgejo(&routes).ci_status(&repo(), "feature/x")?;

    assert_eq!(status.checks.len(), 3);
    assert!(status.checks.iter().all(|c| c.job_id.is_none()));
    Ok(())
}

#[test]
fn a_ref_without_statuses_is_none_and_asks_nothing_else() -> anyhow::Result<()> {
    let routes = Routes::default();
    routes.get(STATUS, &json!({"state": "", "sha": "abc", "statuses": []}));

    let status = forgejo(&routes).ci_status(&repo(), "feature/x")?;

    assert_eq!((status.state, status.checks.len()), (CiState::None, 0));
    assert_eq!(routes.paths().len(), 1);
    Ok(())
}

#[test]
fn pending_without_failures_is_pending_and_all_success_is_success() {
    let check = |state| Check {
        name: String::new(),
        state,
        url: None,
        job_id: None,
    };
    assert_eq!(
        combined_state(&[check(CiState::Success), check(CiState::Pending)]),
        CiState::Pending
    );
    assert_eq!(combined_state(&[check(CiState::Success)]), CiState::Success);
}

#[test]
fn an_unknown_ref_is_not_found() {
    let routes = Routes::default();
    let err = forgejo(&routes).ci_status(&repo(), "nope").unwrap_err();
    assert!(matches!(err, Error::NotFound(_)), "{err:?}");
}

/// Serves `body` for the job log and records the request.
struct LogServer {
    body: Vec<u8>,
    requests: RefCell<Vec<Request>>,
}

impl Transport for &LogServer {
    fn send(&self, request: Request) -> Result<Response, Error> {
        let version = request.path == "/api/v1/version";
        self.requests.borrow_mut().push(request);
        let body = if version {
            br#"{"version": "16.1.0"}"#.to_vec()
        } else {
            self.body.clone()
        };
        Ok(Response {
            status: 200,
            retry_after: None,
            body,
        })
    }
}

#[test]
fn a_log_is_read_with_a_range_for_its_tail() -> anyhow::Result<()> {
    let server = LogServer {
        body: b"line 1\nerror: boom\n".to_vec(),
        requests: RefCell::default(),
    };
    let log = Forgejo::new(&server, StderrLog, Vec::new()).job_log(&repo(), 812)?;

    assert_eq!(log.text, "line 1\nerror: boom\n");
    assert!(!log.head_dropped);
    let requests = server.requests.borrow();
    let request = requests.last().expect("a request");
    assert_eq!(request.path, "/api/v1/repos/o/r/actions/jobs/812/logs");
    assert_eq!(request.headers, [("range", "bytes=-4194304".to_string())]);
    Ok(())
}

#[test]
fn a_log_over_4_mib_keeps_its_end_and_says_so() -> anyhow::Result<()> {
    let mut body = vec![b'a'; 1024];
    body.extend(vec![b'b'; log_tail::MAX_BYTES]);
    let server = LogServer {
        body,
        requests: RefCell::default(),
    };

    let log = Forgejo::new(&server, StderrLog, Vec::new()).job_log(&repo(), 813)?;

    assert!(log.head_dropped);
    assert_eq!(log.text.len(), log_tail::MAX_BYTES);
    assert!(log.text.bytes().all(|b| b == b'b'));
    Ok(())
}

#[test]
fn logs_on_v15_are_unsupported_and_name_v16() {
    let routes = Routes::default();
    routes.version("15.0.0+gitea-1.22.0");

    let err = forgejo(&routes).job_log(&repo(), 812).unwrap_err();

    assert!(
        matches!(&err, Error::Unsupported(m) if m.contains("v16")),
        "{err:?}"
    );
    assert_eq!(routes.paths(), ["/api/v1/version"]);
}

#[test]
fn an_expired_log_is_not_found() {
    let routes = Routes::default();
    routes.version("16.0.0");
    let err = forgejo(&routes).job_log(&repo(), 1).unwrap_err();
    assert!(matches!(err, Error::NotFound(_)), "{err:?}");
}
