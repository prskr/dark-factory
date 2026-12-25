//! `ci.status` from commit statuses and `ci.job-log` from the Actions API.

use std::collections::HashMap;

use serde::Deserialize;

use crate::darkfactory::integrations::types::{Error, RepoRef};
use crate::error;
use crate::exports::darkfactory::integrations::ci::{Check, CiState, CiStatus, LogTail};
use forge_common::http;
use forge_common::log::Log;
use forge_common::log_tail;
use forge_common::url;

use super::{Forgejo, Method, PAGE_SIZE, Request, Transport, null_as_empty, repo_path};

/// The Actions API (job ids and logs) exists from this Forgejo version.
const ACTIONS_API_VERSION: u32 = 16;

impl<T: Transport, L: Log> Forgejo<T, L> {
    /// The checks of `git_ref`, one per status context. On Forgejo v16 or later, a check of a
    /// Forgejo Actions job carries the job id.
    pub fn ci_status(&self, repo: &RepoRef, git_ref: &str) -> Result<CiStatus, Error> {
        // Forgejo routes `commits/{ref}/status` by one path segment: a `/` of the ref is `%2F`.
        let path = format!(
            "{}/commits/{}/status",
            repo_path(repo),
            url::encode(git_ref)
        );
        let mut statuses = Vec::new();
        for page in 1.. {
            let combined: ApiCombinedStatus = self.call(
                Method::Get,
                format!("{path}?page={page}&limit={PAGE_SIZE}"),
                None,
            )?;
            if combined.statuses.is_empty() {
                break;
            }
            statuses.extend(combined.statuses);
        }
        let jobs = if statuses.is_empty() || self.major_version()? < ACTIONS_API_VERSION {
            HashMap::new()
        } else {
            self.jobs_by_run(repo, &statuses)?
        };
        let checks: Vec<Check> = statuses
            .into_iter()
            .map(|s| Check {
                state: check_state(&s.status),
                job_id: job_id(&s, &jobs),
                url: Some(s.target_url).filter(|u| !u.is_empty()),
                name: s.context,
            })
            .collect();
        Ok(CiStatus {
            state: combined_state(&checks),
            checks,
        })
    }

    /// At most the last 4 MiB of the log of job `job_id`. Needs Forgejo v16 or later.
    pub fn job_log(&self, repo: &RepoRef, job_id: u64) -> Result<LogTail, Error> {
        self.require_version(ACTIONS_API_VERSION, "job logs need")?;
        let path = format!("{}/actions/jobs/{job_id}/logs", repo_path(repo));
        let request_line = http::request_line(Method::Get, &path);
        let request = Request {
            method: Method::Get,
            path,
            body: None,
            headers: vec![("range", format!("bytes=-{}", log_tail::MAX_BYTES))],
        };
        let (response, cut) = self.transport.send_tail(request, log_tail::MAX_BYTES)?;
        if !(200..300).contains(&response.status) {
            return Err(error::with_request(
                error::from_status(response.status, response.retry_after, &response.body),
                &request_line,
            ));
        }
        Ok(LogTail {
            text: log_tail::text(&response.body, cut),
            head_dropped: cut,
        })
    }

    /// The jobs of every Actions run the `statuses` link to, by run number.
    fn jobs_by_run(
        &self,
        repo: &RepoRef,
        statuses: &[ApiStatus],
    ) -> Result<HashMap<u64, Vec<ApiJob>>, Error> {
        let mut jobs = HashMap::new();
        for (run_number, _) in statuses
            .iter()
            .filter_map(|s| run_and_position(&s.target_url))
        {
            if jobs.contains_key(&run_number) {
                continue;
            }
            let of_run = match self.jobs_of_run(repo, run_number) {
                // The run is gone, or Actions are disabled for the repository.
                Err(Error::NotFound(_)) => Vec::new(),
                // The checks are worth more than their job ids. Other errors fail the call: the
                // host retries a rate limit, and an answer that can't be read is a bug.
                Err(e @ (Error::Unauthorized(_) | Error::Upstream(_))) => {
                    self.log.warn(&format!(
                        "cannot read the jobs of Actions run {run_number}, its checks have no job \
                         id: {e:?}"
                    ));
                    Vec::new()
                }
                other => other?,
            };
            jobs.insert(run_number, of_run);
        }
        Ok(jobs)
    }

    /// The jobs of the run with `run_number`, the number in its web URL, in the order of their
    /// positions. The jobs endpoint wants the run's id, which only the run itself tells.
    fn jobs_of_run(&self, repo: &RepoRef, run_number: u64) -> Result<Vec<ApiJob>, Error> {
        let runs: ApiRuns = self.call(
            Method::Get,
            format!(
                "{}/actions/runs?run_number={run_number}&limit=1",
                repo_path(repo)
            ),
            None,
        )?;
        let Some(run) = runs.workflow_runs.first() else {
            return Ok(Vec::new());
        };
        self.call(
            Method::Get,
            format!("{}/actions/runs/{}/jobs", repo_path(repo), run.id),
            None,
        )
    }
}

/// Run number and job position from the URL Forgejo Actions gives a commit status:
/// `/<owner>/<repo>/actions/runs/<run number>/jobs/<position>`. It has no host: a URL with one is
/// from another CI, maybe another Forgejo.
fn run_and_position(target_url: &str) -> Option<(u64, usize)> {
    let (path, run) = target_url.rsplit_once("/actions/runs/")?;
    if !path.starts_with('/') {
        return None;
    }
    let (number, job) = run.split_once("/jobs/")?;
    let position = job.split('/').next()?;
    Some((number.parse().ok()?, position.parse().ok()?))
}

/// The id of the job `status` links to: the job at the linked position if the status context
/// (`<workflow> / <job> (<event>)`) names it, else the only job of the run that it names. Positions
/// move when Forgejo expands a dynamic matrix, and the links of older statuses stay as they were.
fn job_id(status: &ApiStatus, jobs_by_run: &HashMap<u64, Vec<ApiJob>>) -> Option<u64> {
    let (run_number, position) = run_and_position(&status.target_url)?;
    let jobs = jobs_by_run.get(&run_number)?;
    let (workflow_and_job, _event) = status.context.rsplit_once(" (")?;
    let is_named = |job: &&ApiJob| workflow_and_job.ends_with(&format!("/ {}", job.name));
    if let Some(job) = jobs.get(position).filter(is_named) {
        return Some(job.id);
    }
    let mut named = jobs.iter().filter(is_named);
    match (named.next(), named.next()) {
        (Some(job), None) => Some(job.id),
        _ => None,
    }
}

fn check_state(status: &str) -> CiState {
    match status {
        "success" | "warning" | "skipped" => CiState::Success,
        "failure" | "error" => CiState::Failure,
        _ => CiState::Pending,
    }
}

/// `failure` if any check failed, else `pending` if any is, else `success`; `none` without checks.
fn combined_state(checks: &[Check]) -> CiState {
    let any = |state| checks.iter().any(|c| c.state == state);
    if checks.is_empty() {
        CiState::None
    } else if any(CiState::Failure) {
        CiState::Failure
    } else if any(CiState::Pending) {
        CiState::Pending
    } else {
        CiState::Success
    }
}

#[derive(Deserialize)]
struct ApiCombinedStatus {
    #[serde(default, deserialize_with = "null_as_empty")]
    statuses: Vec<ApiStatus>,
}

#[derive(Deserialize)]
struct ApiStatus {
    context: String,
    status: String,
    #[serde(default)]
    target_url: String,
}

#[derive(Deserialize)]
struct ApiRuns {
    #[serde(default, deserialize_with = "null_as_empty")]
    workflow_runs: Vec<ApiRun>,
}

#[derive(Deserialize)]
struct ApiRun {
    id: u64,
}

#[derive(Deserialize)]
struct ApiJob {
    id: u64,
    name: String,
}

#[cfg(test)]
mod tests;
