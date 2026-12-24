use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use df_proto::webhook::v1::Header;

use crate::testing::{Harness, basic_route, deliver, hmac_route, raw_route};

fn bodies(harness: &Harness) -> Vec<String> {
    harness
        .records()
        .into_iter()
        .map(|r| String::from_utf8(r.event.unwrap().body.to_vec()).unwrap())
        .collect()
}

#[test]
fn unverified_events_are_checked_when_the_secrets_return() {
    let routes = || vec![hmac_route("github", "s3cret")];
    let harness = Harness::new(routes()).restart();
    deliver(&harness, "github", "s3cret", "a");
    deliver(&harness, "github", "wrong", "b");
    deliver(&harness, "github", "s3cret", "c");
    assert!(harness.records().iter().all(|r| r.unverified));

    harness.intake.apply_routes(routes()).unwrap();

    assert_eq!(bodies(&harness), ["a", "c"]);
    assert!(harness.records().iter().all(|r| !r.unverified));
    assert_eq!(harness.rejected("unverified_invalid"), 1.0);
}

#[test]
fn a_route_gone_after_a_restart_loses_its_unverified_events() {
    let harness = Harness::new(vec![hmac_route("github", "s3cret")]).restart();
    deliver(&harness, "github", "s3cret", "a");
    deliver(&harness, "github", "s3cret", "b");

    let other = vec![raw_route("probe", "X-Token", "t")];
    harness.intake.apply_routes(other).unwrap();

    assert!(harness.records().is_empty());
    assert_eq!(harness.rejected("route_removed"), 2.0);
    assert!(!harness.intake.serves("github"));
}

#[test]
fn an_unverified_basic_event_is_accepted_when_the_credential_returns() {
    let routes = || vec![basic_route("probe", "df:pa55")];
    let harness = Harness::new(routes()).restart();
    let send = |credential: &str| {
        let header = Header {
            name: "authorization".into(),
            value: format!("basic {}", STANDARD.encode(credential)),
        };
        harness
            .intake
            .receive("probe", vec![header], "{}".into())
            .unwrap();
    };
    send("df:pa55");
    send("df:wrong");

    harness.intake.apply_routes(routes()).unwrap();

    let [record] = &harness.records()[..] else {
        panic!("the right credential only");
    };
    assert!(!record.unverified && record.credential_digest.is_empty());
    assert!(record.event.as_ref().unwrap().verified_by_receiver);
}
