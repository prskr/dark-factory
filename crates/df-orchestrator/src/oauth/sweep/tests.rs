use std::sync::atomic::{AtomicUsize, Ordering};

use df_db::oauth_grants::{NO_EXPIRY, TokenSet};
use secrecy::ExposeSecret;

use super::*;
use crate::oauth::TokenEndpointError;
use crate::oauth::fixture::{Fixture, HOUR, minutes, secret};

fn sweep(f: &Fixture) -> RefreshSweep {
    RefreshSweep::new(f.pool.clone(), Arc::clone(&f.grants))
}

async fn access(f: &Fixture, grant: uuid::Uuid) -> String {
    f.read(grant)
        .await
        .unwrap()
        .tokens
        .access_token
        .expose_secret()
        .to_owned()
}

#[tokio::test]
async fn a_due_grant_is_refreshed_without_anyone_asking() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(14), HOUR).await;
    f.endpoint.push_token("t2", Some("r2"), Some(3600));

    let refreshed = sweep(&f).sweep(Timestamp::now()).await.unwrap();

    assert_eq!(refreshed, 1);
    assert_eq!(access(&f, grant).await, "t2");
}

#[tokio::test]
async fn a_grant_that_is_not_due_yet_is_left_alone() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(20), HOUR).await;

    let refreshed = sweep(&f).sweep(Timestamp::now()).await.unwrap();

    assert_eq!(refreshed, 0);
    assert_eq!(access(&f, grant).await, "t1");
    assert!(f.endpoint.calls().is_empty());
}

#[tokio::test]
async fn a_grant_without_expiry_is_not_picked() {
    let f = Fixture::new().await;
    f.store_tokens(
        "instance",
        &TokenSet {
            access_token: secret("t1"),
            refresh_token: Some(secret("r1")),
            obtained_at: Timestamp::now(),
            expires_at: NO_EXPIRY,
            scopes: vec![],
        },
    )
    .await;

    assert_eq!(sweep(&f).sweep(Timestamp::now()).await.unwrap(), 0);
    assert!(f.endpoint.calls().is_empty());
}

#[tokio::test]
async fn one_failing_grant_does_not_stop_the_others() {
    let f = Fixture::new().await;
    let first = f.store_for("a", "ta", Some("ra"), minutes(46), HOUR).await;
    let second = f.store_for("b", "tb", Some("rb"), minutes(47), HOUR).await;
    f.endpoint.push(Err(TokenEndpointError::Timeout));
    f.endpoint.push_token("new", Some("rn"), Some(3600));

    let refreshed = sweep(&f).sweep(Timestamp::now()).await.unwrap();

    assert_eq!(refreshed, 1);
    assert_eq!(f.endpoint.calls().len(), 2);
    let names = [access(&f, first).await, access(&f, second).await];
    assert!(names.contains(&"new".to_owned()), "{names:?}");
    assert!(names.iter().any(|n| n == "ta" || n == "tb"), "{names:?}");
}

#[test]
fn the_sweep_interval_is_one_minute() {
    assert_eq!(SWEEP_INTERVAL, Duration::from_secs(60));
}

/// The timing alone, on a paused clock and without a database.
#[tokio::test(start_paused = true)]
async fn a_replica_sweeps_every_minute_only_while_it_is_the_leader() {
    let (leader_tx, leader_rx) = watch::channel(false);
    let (stop_tx, stop_rx) = watch::channel(false);
    let sweeps = Arc::new(AtomicUsize::new(0));
    let task = tokio::spawn({
        let sweeps = Arc::clone(&sweeps);
        run_loop(leader_rx, stop_rx, move || {
            sweeps.fetch_add(1, Ordering::SeqCst);
            async {}
        })
    });
    let seconds = |s: u64| tokio::time::sleep(Duration::from_secs(s));

    seconds(150).await;
    assert_eq!(sweeps.load(Ordering::SeqCst), 0, "not the leader: no sweep");

    leader_tx.send_replace(true);
    seconds(29).await; // t = 179 s, the next tick is at 180 s
    assert_eq!(sweeps.load(Ordering::SeqCst), 0, "a tick has not come yet");
    seconds(2).await;
    assert_eq!(
        sweeps.load(Ordering::SeqCst),
        1,
        "the sweep runs at the tick"
    );
    seconds(58).await;
    assert_eq!(sweeps.load(Ordering::SeqCst), 1, "none within the minute");
    seconds(2).await;
    assert_eq!(
        sweeps.load(Ordering::SeqCst),
        2,
        "the next one a minute later"
    );

    stop_tx.send_replace(true);
    task.await.unwrap();
}
