//! `setup`: what `just e2e-local` prepares before the tests, with the names of the suite's
//! fixtures. Prints JSON on stdout for the script (`jq`); logs and errors go to stderr.

use std::path::Path;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use serde::Serialize;

#[derive(Parser)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Creates the users and their tokens, the repositories, the issue, the hidden file, the
    /// collaborator, the webhooks and the bot's OAuth application; prints `{"forgejo-token": …,
    /// "reviewer-token": …, "oauth-client-id": …, "oauth-client-secret": …}`. Safe to run again:
    /// users are kept, their `e2e` token, the repositories and the application are replaced.
    Forgejo {
        /// Forgejo as the test host reaches it.
        #[arg(long, env = "E2E_FORGEJO_URL")]
        url: String,
        /// Admin user the Forgejo chart created.
        #[arg(long, env = "E2E_FORGEJO_ADMIN_USER")]
        admin_user: String,
        #[arg(long, env = "E2E_FORGEJO_ADMIN_PASSWORD", hide_env_values = true)]
        admin_password: String,
        /// Where the repository webhooks post to (the control plane, as Forgejo reaches it).
        #[arg(long)]
        webhook_url: String,
        /// The control plane's `publicUrl` as the browser reaches it: the bot's OAuth application
        /// gets the redirect URI `<public-url>/oauth/callback`.
        #[arg(long)]
        public_url: String,
    },
    /// Checks that the Playwright versions of the browser server image, its base image and the
    /// test driver agree (run from the repository root); prints
    /// `{"playwright": …, "node": …}` for the driver install.
    PlaywrightVersions,
    /// Prints the Secrets of the fake credentials as a `List` for `kubectl apply -f -`: the ones
    /// of the credential references in the release namespace and the keys the fake upstreams
    /// expect in theirs.
    Secrets {
        /// The release namespace.
        #[arg(long)]
        namespace: String,
        /// The client secret of the bot's OAuth application (`setup forgejo` prints it): adds its
        /// Secret.
        #[arg(long, env = "E2E_FORGEJO_OAUTH_CLIENT_SECRET", hide_env_values = true)]
        forgejo_oauth_client_secret: Option<String>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    match Args::parse().command {
        Command::Forgejo {
            url,
            admin_user,
            admin_password,
            webhook_url,
            public_url,
        } => {
            let redirect_uri = format!("{}/oauth/callback", public_url.trim_end_matches('/'));
            print_json(
                &df_e2e::setup::forgejo::run(
                    &url,
                    &admin_user,
                    &admin_password,
                    &webhook_url,
                    &redirect_uri,
                )
                .await?,
            )
        }
        Command::PlaywrightVersions => print_json(&df_e2e::setup::versions::read(Path::new("."))?),
        Command::Secrets {
            namespace,
            forgejo_oauth_client_secret,
        } => print_json(&df_e2e::setup::secrets::manifest(
            &namespace,
            forgejo_oauth_client_secret.as_deref(),
        )),
    }
}

#[expect(clippy::print_stdout, reason = "CLI output")]
fn print_json(value: &impl Serialize) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string(value).context("encode the output")?
    );
    Ok(())
}
