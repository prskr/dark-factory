//! The lifecycle of image builds on the control plane (`specs/image-builds`, design D2, D4):
//! preparation of the context, dispatch, the build pod, finishing, cancelling, the sweep and the
//! log follower.

mod follow;
mod manager;
pub mod prepare;
pub mod registry;

pub use follow::follow_build;
pub use manager::BuildManager;

#[cfg(test)]
mod tests;
