//! The forge integration an instance runs, for display (`specs/configuration-management`), and
//! what a Forgejo OAuth application stores.

use crate::seams::ApiUrl;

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
