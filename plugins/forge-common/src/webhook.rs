//! What the plugins' `handle-webhook` implementations share: header and payload reading, the
//! payload parts both forges send alike and the mention helper.

use serde::Deserialize;
use serde::de::DeserializeOwned;

/// The value of the header `name`, matched case-insensitively.
pub fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// The JSON payload `body` of the forge named `forge`; the error is the `invalid-input` message.
pub fn payload<P: DeserializeOwned>(forge: &str, body: &[u8]) -> Result<P, String> {
    serde_json::from_slice(body).map_err(|e| format!("malformed {forge} webhook payload: {e}"))
}

/// `text` with every code span and fenced block replaced by a space, so no mention is read there.
pub fn without_code(text: &str) -> String {
    let mut prose = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let (before, from) = rest.split_at(start);
        prose.push_str(before);
        let ticks = from.len() - from.trim_start_matches('`').len();
        let (fence, after) = from.split_at(ticks);
        if let Some(end) = after.find(fence) {
            prose.push(' ');
            rest = after.split_at(end + ticks).1;
        } else {
            // An unclosed run of backticks is literal text.
            prose.push_str(fence);
            rest = after;
        }
    }
    prose.push_str(rest);
    prose
}

#[derive(Deserialize)]
pub struct User {
    pub login: String,
}

#[derive(Deserialize)]
pub struct Repository {
    pub id: u64,
    html_url: String,
    name: String,
    owner: User,
}

impl Repository {
    /// The web URL and the plugin's repository reference, built from owner and name.
    pub fn into_parts<R: From<(String, String)>>(self) -> (String, R) {
        (self.html_url, R::from((self.owner.login, self.name)))
    }
}

#[derive(Deserialize)]
struct RepositoryId {
    id: u64,
}

/// The head of a pull request.
#[derive(Deserialize)]
pub struct Branch {
    #[serde(rename = "ref")]
    branch: String,
    /// `null` once a fork is deleted.
    repo: Option<RepositoryId>,
}

impl Branch {
    /// The branch name, `None` for a branch of another repository than `base`: a fork's branch can
    /// carry a task branch name.
    pub fn of_repository(self, base: u64) -> Option<String> {
        self.repo
            .is_some_and(|r| r.id == base)
            .then_some(self.branch)
    }
}

/// Defines `describe(events: &[ParsedEvent]) -> Vec<String>` for a plugin's webhook tests: one
/// line per event, so a test compares all fields at once. The caller has `ParsedEvent` and
/// `WebhookEvent` of its bindings in scope.
#[macro_export]
macro_rules! describe_events {
    () => {
        fn describe(events: &[ParsedEvent]) -> Vec<String> {
            events
                .iter()
                .map(|e| {
                    let event = match &e.event {
                        WebhookEvent::ReviewSubmitted(r) => format!(
                            "review {}/{}#{} head={} actor={} {:?}",
                            r.pr.repo.owner,
                            r.pr.repo.name,
                            r.pr.number,
                            r.head,
                            r.actor,
                            r.verdict
                        ),
                        WebhookEvent::PullRequestClosed(c) => format!(
                            "closed {}/{}#{} head={} actor={} merged={}",
                            c.pr.repo.owner, c.pr.repo.name, c.pr.number, c.head, c.actor, c.merged
                        ),
                        WebhookEvent::CiFailed(f) => format!(
                            "ci-failed {}/{} head={} check={} url={}",
                            f.repo.owner, f.repo.name, f.head, f.check, f.url
                        ),
                        WebhookEvent::CommentCreated(c) => format!(
                            "comment {}/{}#{} pr={} actor={} mentions={}",
                            c.issue.repo.owner,
                            c.issue.repo.name,
                            c.issue.number,
                            c.is_pull_request,
                            c.actor,
                            c.mentions.join(",")
                        ),
                    };
                    format!("{} {event}", e.repo_url)
                })
                .collect()
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_is_found_whatever_its_case() {
        let headers = [("X-Forge-Event".to_string(), "push".to_string())];
        assert_eq!(header(&headers, "x-forge-event"), Some("push"));
        assert_eq!(header(&headers, "x-other"), None);
    }

    #[test]
    fn a_malformed_payload_names_the_forge() {
        let error = payload::<User>("GitHub", b"{").err().unwrap_or_default();
        assert!(
            error.starts_with("malformed GitHub webhook payload: "),
            "{error}"
        );
    }

    #[test]
    fn code_spans_and_fences_become_spaces_and_an_unclosed_run_stays() {
        assert_eq!(without_code("a `@b` c ```\n@d\n``` e"), "a   c   e");
        assert_eq!(without_code("a ``@b c"), "a ``@b c");
    }

    #[test]
    fn a_repository_yields_its_url_and_reference() -> Result<(), String> {
        let repository: Repository = payload(
            "Forge",
            br#"{"id":1,"html_url":"https://f.test/o/r","name":"r","owner":{"login":"o"}}"#,
        )?;
        let (url, repo): (String, (String, String)) = repository.into_parts();
        assert_eq!(url, "https://f.test/o/r");
        assert_eq!(repo, ("o".to_string(), "r".to_string()));
        Ok(())
    }

    #[test]
    fn only_a_branch_of_the_base_repository_counts() -> Result<(), String> {
        let head = |json: &str| payload::<Branch>("Forge", json.as_bytes());
        let own = head(r#"{"ref":"task","repo":{"id":1}}"#)?;
        assert_eq!(own.of_repository(1), Some("task".to_string()));
        for foreign in [
            r#"{"ref":"task","repo":{"id":2}}"#,
            r#"{"ref":"task","repo":null}"#,
        ] {
            assert_eq!(head(foreign)?.of_repository(1), None, "{foreign}");
        }
        Ok(())
    }
}
