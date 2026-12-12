//! End-to-end suite for the iteration 1 demo (`docs/demo.md`) and the seed program with its
//! well-known data.
//!
//! The tests (`tests/`) act as a board member through the web UI and read everything the UI does
//! not show from Forgejo and the database. All targets come from the environment ([`E2eEnv`]),
//! nothing here is specific to the kind cluster of `just e2e-local`.

// Clippy applies `disallowed_macros` at the crate root only (an `expect` or `allow` in a module
// does not reach it), so this opt-out stays here. The ban on `Locator` picks is `disallowed_methods`,
// which `db.rs` and `seed/demo/write.rs` opt out of per module.
#![expect(
    clippy::disallowed_macros,
    reason = "`db.rs` checks the database with `sqlx::query!` macros (AGENTS.md, \"Database access\")"
)]

pub mod browser;
pub mod contrast;
pub mod data;
pub mod db;
pub mod env;
pub mod fixture;
pub mod forgejo;
pub mod kube;
pub mod kube_secrets;
pub mod seed;
pub mod setup;
pub mod wait;

pub use env::E2eEnv;
