//! What `just e2e-local` prepares before the tests run, as code under `cargo test`: the Forgejo
//! instance ([`forgejo`]), the Secrets of the fake credentials ([`secrets`]), the names of the
//! image the fake pusher reports ([`built_image`]) and the check that the Playwright versions
//! agree ([`versions`]). The `setup` binary (`src/bin/setup.rs`) is the command line around it.

pub mod built_image;
pub mod forgejo;
pub mod secrets;
pub mod versions;
