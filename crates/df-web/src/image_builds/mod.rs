//! Image builds in the web UI (`specs/image-builds`): the build list of a project's settings page,
//! the build page with its live log, and the actions "Build image" and "Cancel build".
//!
//! The actions post on their own: the buttons belong to the empty form of [`form_anchor`], so the
//! project form around them does not send its fields (see `egress::project_tab`).

use axum::Router;
use axum::routing::{get, post};
use maud::{Markup, html};

use crate::WebState;

mod list;
mod log;
mod page;
mod stream;

pub(crate) use list::{Section, section};

/// The empty form the posting buttons of the build list belong to.
const ACTIONS_FORM: &str = "image-build-actions";

#[cfg(test)]
mod tests;

/// The page of a build.
fn page_url(project_key: &str, number: i64) -> String {
    format!("/projects/{project_key}/builds/{number}")
}

/// The empty form that the buttons of the build list belong to; the project page places it
/// outside the project form.
pub(crate) fn form_anchor() -> Markup {
    html! { form id=(ACTIONS_FORM) {} }
}

pub(crate) fn routes() -> Router<WebState> {
    Router::new()
        .route("/projects/{key}/builds", post(list::start))
        .route("/projects/{key}/builds/{number}", get(page::show))
        .route("/projects/{key}/builds/{number}/cancel", post(list::cancel))
        .route(
            "/projects/{key}/builds/{number}/events",
            get(stream::events),
        )
}
