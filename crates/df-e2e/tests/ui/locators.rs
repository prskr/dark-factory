//! Locators of `ui.rs` that pick an element by position because the position is the point. Each
//! carries the opt-out of the ban on `Locator::first`, `last` and `nth` (`clippy.toml`) with the
//! meaning of the position as its reason.

use df_e2e::browser::Session;
use playwright_rs::protocol::Locator;

/// A count link of the project row `row`: the row has one per status, any of them opens the
/// filtered task list.
#[expect(
    clippy::disallowed_methods,
    reason = "any count link of the row opens the filtered task list"
)]
pub(crate) fn any_count_link(session: &Session, row: &str, key: &str) -> Locator {
    session
        .page
        .locator(format!("{row} a[href^='/tasks?project={key}&status=']"))
        .first()
}

/// The input of the model that was added last: the form lists the models of the provider, and a
/// new one comes after them.
#[expect(
    clippy::disallowed_methods,
    reason = "the newest model row is the last one of the form"
)]
pub(crate) fn newest_model_row(rows: &Locator) -> Locator {
    rows.last()
}

/// The last tab of the visible tab row.
#[expect(
    clippy::disallowed_methods,
    reason = "the test is about the last tab of the row"
)]
pub(crate) fn last_tab(session: &Session) -> Locator {
    session.page.locator("[role=tab]:visible").last()
}

/// The details button of the newest row of the flows table: the rows are newest first.
#[expect(
    clippy::disallowed_methods,
    reason = "the newest flow row is the first one of the table"
)]
pub(crate) fn newest_flow_details_button(session: &Session) -> Locator {
    session
        .page
        .locator("#flows button[aria-label^='Request details for']:visible")
        .first()
}

// Probe: keeps the ban on `Locator::nth` honest in the test files. Its `expect` fails as
// unfulfilled when `clippy.toml` stops reaching the method here.
#[expect(
    dead_code,
    clippy::disallowed_methods,
    reason = "probe: the ban on Locator::nth reaches the test files"
)]
fn nth_probe(rows: &Locator) -> Locator {
    rows.nth(0)
}
