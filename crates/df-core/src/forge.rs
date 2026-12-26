//! The forge integration an instance runs, for display (`specs/configuration-management`), and
//! what a Forgejo OAuth application stores.

use std::collections::HashMap;
use std::time::Duration;

use crate::ids::ProjectId;
use crate::seams::{ApiUrl, ForgeClient, PullRequestState};

/// Which forge integration serves the projects of this instance. It follows the plugin name from
/// the instance configuration, not the host of a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgeKind {
    Forgejo,
    GitHub,
    /// A plugin the UI has no icon for; shown with the generic Git icon and the plugin name.
    Other(String),
}

impl ForgeKind {
    /// The kind of the forge plugin with this name (`plugins.<name>` in the instance config).
    pub fn from_plugin(name: &str) -> Self {
        match name {
            "forgejo" => Self::Forgejo,
            "github" => Self::GitHub,
            other => Self::Other(other.to_string()),
        }
    }

    /// Name shown next to the icon.
    pub fn label(&self) -> &str {
        match self {
            Self::Forgejo => "Forgejo",
            Self::GitHub => "GitHub",
            Self::Other(name) => name,
        }
    }
}

/// The scopes a Forgejo OAuth application requests: `read:user` for the account lookup,
/// `write:repository` for contents, pull requests, branches, statuses and Actions, `write:issue`
/// for issues, comments and labels.
pub const FORGEJO_OAUTH_SCOPES: [&str; 3] = ["read:user", "write:repository", "write:issue"];

/// The forge's answers by pull request number, as a closing reads them (design D7, step 2): a
/// pull request without an entry has no answer and its subtask stays open.
pub type PullRequestStates = HashMap<u64, PullRequestState>;

/// How long one closing may wait for the forge's answers about the pull requests of the
/// subtasks it closes (design D7, step 2; `task-tree` "Reading pull request states"): the read
/// happens before any task is locked, for all subtasks at once.
pub const FORGE_READ_WAIT: Duration = Duration::from_secs(3);

/// How long one webhook delivery may wait for the forge's answers over all the closings it
/// applies (design D7; `task-tree` "Reading pull request states"): one budget of 2 seconds
/// covers every closing of the delivery, taken at the start of the delivery.
pub const FORGE_DELIVERY_WAIT: Duration = Duration::from_secs(2);

/// Asks the forge for the state of all `numbers` of `project`'s repository in parallel, until
/// `deadline` (design D7, step 2). Every error — also "not found", because a wrong repository
/// setting or token looks the same — and the deadline itself is no answer: the number stays out
/// of the map, and a subtask whose pull request has no answer stays open at a closing.
pub async fn pull_request_states(
    forge: &dyn ForgeClient,
    project: &ProjectId,
    numbers: &[u64],
    deadline: tokio::time::Instant,
) -> PullRequestStates {
    let answers = futures::future::join_all(numbers.iter().map(|&number| async move {
        let answer =
            tokio::time::timeout_at(deadline, forge.get_pull_request(project, number)).await;
        (number, answer)
    }))
    .await;
    let mut states = HashMap::new();
    for (number, answer) in answers {
        if let Ok(Ok(pr)) = answer {
            states.insert(number, pr.state);
        }
    }
    states
}

/// What a Forgejo OAuth client stores, derived from the route's API URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgejoOAuthClient {
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub scopes: Vec<String>,
    /// `client_secret_post` with a client secret, no client authentication without.
    pub client_secret_post: bool,
}

/// The endpoints, scopes and client authentication of a Forgejo OAuth application on the Forgejo
/// instance `api_url` (the route's API URL: Forgejo is its own authorization server).
pub fn forgejo_oauth_client(api_url: &ApiUrl, has_client_secret: bool) -> ForgejoOAuthClient {
    ForgejoOAuthClient {
        authorization_endpoint: format!("{api_url}/login/oauth/authorize"),
        token_endpoint: format!("{api_url}/login/oauth/access_token"),
        scopes: FORGEJO_OAUTH_SCOPES.map(str::to_owned).to_vec(),
        client_secret_post: has_client_secret,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::ProjectId;
    use crate::seams::{PullRequest, PullRequestRef, RepoRef};
    use crate::testing::FakeForgeClient;
    use std::collections::HashMap;
    use std::time::Duration;

    fn pr(number: u64, state: PullRequestState) -> PullRequest {
        PullRequest {
            id: PullRequestRef {
                repo: RepoRef {
                    owner: "prskr".into(),
                    name: "dark-factory".into(),
                },
                number,
            },
            url: format!("https://forge.example.test/prskr/dark-factory/pulls/{number}"),
            head: "factory/task/DF-1".into(),
            base: "main".into(),
            title: "T".into(),
            body: String::new(),
            draft: false,
            state,
            head_sha: "0000000000000000000000000000000000000000".into(),
        }
    }

    fn deadline() -> tokio::time::Instant {
        tokio::time::Instant::now() + Duration::from_secs(3)
    }

    // A closing asks the forge for all numbers at once; each answer maps to its state.
    #[tokio::test(start_paused = true)]
    async fn pull_request_states_asks_all_numbers_and_maps_the_answers() {
        let forge = FakeForgeClient::new();
        let project = ProjectId::new();
        forge.insert_pull_request(project, pr(1, PullRequestState::Open));
        forge.insert_pull_request(project, pr(2, PullRequestState::Merged));
        forge.insert_pull_request(project, pr(3, PullRequestState::Closed));

        let states = pull_request_states(&forge, &project, &[1, 2, 3], deadline()).await;

        assert_eq!(
            states,
            HashMap::from([
                (1, PullRequestState::Open),
                (2, PullRequestState::Merged),
                (3, PullRequestState::Closed),
            ])
        );
        assert_eq!(forge.calls().len(), 3, "{:?}", forge.calls());
    }

    // Every error is no answer: a pull request the forge does not know stays out of the map.
    #[tokio::test(start_paused = true)]
    async fn an_error_from_the_forge_is_no_answer() {
        let forge = FakeForgeClient::new();
        let project = ProjectId::new();
        forge.insert_pull_request(project, pr(1, PullRequestState::Open));

        let states = pull_request_states(&forge, &project, &[1, 2], deadline()).await;

        assert_eq!(states, HashMap::from([(1, PullRequestState::Open)]));
    }

    // Scenario "Slow forge" (the reading part): the forge answers for one pull request at once
    // and not within the deadline for another; the unanswered one stays out of the map.
    #[tokio::test(start_paused = true)]
    async fn a_slow_forge_leaves_the_unanswered_numbers_out() {
        let forge = FakeForgeClient::new();
        let project = ProjectId::new();
        forge.insert_pull_request(project, pr(1, PullRequestState::Merged));
        forge.hang_get_pull_request(2);

        let states = pull_request_states(&forge, &project, &[1, 2], deadline()).await;

        assert_eq!(states, HashMap::from([(1, PullRequestState::Merged)]));
    }

    // A closing without any pull request to ask for makes no call (design D7).
    #[tokio::test(start_paused = true)]
    async fn no_numbers_means_no_call_to_the_forge() {
        let forge = FakeForgeClient::new();
        let project = ProjectId::new();

        let states = pull_request_states(&forge, &project, &[], deadline()).await;

        assert!(states.is_empty());
        assert!(forge.calls().is_empty());
    }

    #[test]
    fn forgejo_oauth_client_derives_endpoints_scopes_and_authentication_from_the_route() {
        let api_url = ApiUrl::parse("https://git.example.org").unwrap();
        let confidential = forgejo_oauth_client(&api_url, true);
        assert_eq!(
            confidential.authorization_endpoint,
            "https://git.example.org/login/oauth/authorize"
        );
        assert_eq!(
            confidential.token_endpoint,
            "https://git.example.org/login/oauth/access_token"
        );
        assert_eq!(
            confidential.scopes,
            ["read:user", "write:repository", "write:issue"]
        );
        assert!(confidential.client_secret_post);
        assert!(!forgejo_oauth_client(&api_url, false).client_secret_post);
    }

    #[test]
    fn forgejo_oauth_client_keeps_the_path_of_a_route_below_a_prefix() {
        let api_url = ApiUrl::parse("https://example.org/forgejo").unwrap();
        assert_eq!(
            forgejo_oauth_client(&api_url, false).authorization_endpoint,
            "https://example.org/forgejo/login/oauth/authorize"
        );
    }

    #[test]
    fn known_plugins_have_their_own_kind_and_others_keep_their_name() {
        assert_eq!(ForgeKind::from_plugin("forgejo"), ForgeKind::Forgejo);
        assert_eq!(ForgeKind::from_plugin("github").label(), "GitHub");
        let other = ForgeKind::from_plugin("gitea");
        assert_eq!(other, ForgeKind::Other("gitea".into()));
        assert_eq!(other.label(), "gitea");
        assert_eq!(ForgeKind::Forgejo.label(), "Forgejo");
    }
}
