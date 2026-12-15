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
    /// collaborator and the webhooks; prints `{"forgejo-token": …, "reviewer-token": …}`. Safe to
    /// run again: users are kept, their `e2e` token and the repositories are replaced. The
    /// Forgejo OAuth tests register their own OAuth applications.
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
    },
    /// Checks that the Playwright versions of the browser server image, its base image and the
    /// test driver agree (run from the repository root); prints
    /// `{"playwright": …, "node": …}` for the driver install.
    PlaywrightVersions,
    /// Reads the listing of `ctr images ls name==<source>` from stdin; prints
    /// `{"digest": …, "names": […]}`: the digest the fake pusher reports and the names the node
    /// must give the loaded image for the projects of the image build tests.
    BuiltImage {
        /// The loaded image, by its tag.
        #[arg(long)]
        source: String,
    },
    /// Prints the Secrets of the fake credentials as a `List` for `kubectl apply -f -`: the ones
    /// of the credential references in the release namespace and the keys the fake upstreams
    /// expect in theirs.
    Secrets {
        /// The release namespace.
        #[arg(long)]
        namespace: String,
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
        } => print_json(
            &df_e2e::setup::forgejo::run(&url, &admin_user, &admin_password, &webhook_url).await?,
        ),
        Command::PlaywrightVersions => print_json(&df_e2e::setup::versions::read(Path::new("."))?),
        Command::BuiltImage { source } => {
            let mut listing = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut listing)
                .context("read the image listing")?;
            print_json(&df_e2e::setup::built_image::plan(&listing, &source)?)
        }
        Command::Secrets { namespace } => print_json(&df_e2e::setup::secrets::manifest(&namespace)),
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
