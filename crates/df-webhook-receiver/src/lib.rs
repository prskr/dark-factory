//! The webhook receiver (ADR-0074): the only public component of an instance. It takes forge
//! webhooks, checks them, spools them and hands them to the control plane, which dials in.

mod auth;
pub mod config;
mod http;
pub mod intake;
mod link;
pub mod metrics;
mod ratelimit;
mod routes;
pub mod server;
pub mod spool;
#[cfg(test)]
mod testing;
mod tls;
mod verify;
