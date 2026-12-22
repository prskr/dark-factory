//! The unit tests of [`super`]: the probes that keep the ban on a positional pick of a `Locator`
//! honest, and the helpers of the module.

use std::future::pending;
use std::time::Duration;

use playwright_rs::protocol::Locator;

use super::{check_ui_status, lands_on_the_ui, submitted_description, within, within_for};

// The probes keep the ban on a positional pick of a `Locator` honest: each carries its
// `expect`, which fails as unfulfilled when `clippy.toml` stops reaching the method in this
// module (`first` is covered by `any_occurrence_of`).
#[expect(
    dead_code,
    clippy::disallowed_methods,
    reason = "probe: the ban on Locator::last reaches this module"
)]
fn last_probe(locator: &Locator) -> Locator {
    locator.last()
}

#[expect(
    dead_code,
    clippy::disallowed_methods,
    reason = "probe: the ban on Locator::nth reaches this module"
)]
fn nth_probe(locator: &Locator) -> Locator {
    locator.nth(0)
}

/// Slices and iterators have methods of the same names, outside any `expect`: clippy must not
/// report them.
#[test]
fn the_ban_does_not_reach_the_methods_of_slices_and_iterators() {
    let values = [1, 2, 3];
    assert_eq!(values.first(), Some(&1));
    assert_eq!(values.last(), Some(&3));
    assert_eq!((1..=3).nth(1), Some(2));
    assert_eq!((1..=3).last(), Some(3));
}

#[test]
fn an_error_page_of_the_ui_is_not_a_login() {
    assert!(check_ui_status(Some(200)).is_ok());
    assert!(check_ui_status(None).is_ok());
    let error = check_ui_status(Some(502)).unwrap_err();
    assert!(error.to_string().contains("502"), "{error}");
    assert!(check_ui_status(Some(404)).is_err());
}

#[test]
fn a_page_of_the_ui_is_not_the_login_form() {
    let base = "http://127.0.0.1:13001";

    assert!(lands_on_the_ui("http://127.0.0.1:13001", base));
    assert!(lands_on_the_ui("http://127.0.0.1:13001/", base));
    assert!(lands_on_the_ui(
        "http://127.0.0.1:13001/tasks?project=DF",
        base
    ));
    assert!(!lands_on_the_ui(
        "http://dex.dex.svc:5556/dex/auth?client_id=dark-factory",
        base
    ));
}

#[test]
fn another_port_with_the_same_prefix_is_not_the_ui() {
    assert!(!lands_on_the_ui(
        "http://127.0.0.1:130010/",
        "http://127.0.0.1:13001"
    ));
}

#[test]
fn a_submitted_description_ends_in_the_suffix_of_the_test() {
    let suffix = "1a2b3c4d".to_owned();

    assert_eq!(
        submitted_description("Add a greeting file", Some(&suffix)),
        "Add a greeting file [1a2b3c4d]"
    );
}

#[test]
fn a_description_without_a_suffix_is_submitted_as_it_is() {
    assert_eq!(
        submitted_description("Add a greeting file", None),
        "Add a greeting file"
    );
}

#[tokio::test]
async fn a_setup_step_that_never_answers_fails_with_its_description() {
    let step = pending::<Result<(), std::io::Error>>();

    let error = within_for(
        Duration::from_millis(10),
        "connect to ws://playwright",
        step,
    )
    .await
    .expect_err("the step times out");

    assert!(
        error
            .to_string()
            .starts_with("connect to ws://playwright: no answer within"),
        "{error}"
    );
}

#[tokio::test]
async fn a_failing_setup_step_keeps_its_error_with_the_description() {
    let step = async { Err::<(), _>(std::io::Error::other("refused")) };

    let error = within("open a page", step)
        .await
        .expect_err("the step fails");

    assert_eq!(format!("{error:#}"), "open a page: refused");
}
