//! The range read of the minion summary job (`better-continuation-summary` design D6).

use super::*;

/// Stores one agent message and returns its item id.
async fn say(f: &Fixture, run: RunId, seq: u64, turn: &str, text: &str) -> i64 {
    // A message id of its own starts a new item.
    let mut event = event_of(Kind::AgentMessageChunk(
        df_proto::transcript::v1::AgentMessageChunk {
            message_id: text.into(),
            content: Some(df_proto::transcript::v1::ContentBlock::text(text)),
        },
    ));
    event.turn_id = turn.into();
    testing::store_event(&f.pool, f.task, run, seq, event)
        .await
        .unwrap()
        .expect("a new item")
}

async fn end(f: &Fixture, run: RunId) {
    sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
        .bind(run.as_uuid())
        .execute(&f.pool)
        .await
        .unwrap();
}

// Scenario "Whole turns at the input limit": the next job starts after the stored cover id.
#[tokio::test]
async fn the_range_holds_the_items_after_the_cover_id_up_to_the_limit_with_their_ids() {
    let f = Fixture::new().await;
    let first = say(&f, f.run, 1, "t1", "one").await;
    let second = say(&f, f.run, 2, "t2", "two").await;
    let third = say(&f, f.run, 3, "t3", "three").await;

    let range = ContinuationRange::ids_between(first, third - 1);
    let rows = continuation_range(&f.pool, f.task, range).await.unwrap();

    let seen: Vec<_> = rows.iter().map(|row| (row.id, row.text.as_str())).collect();
    assert_eq!(seen, [(second, "two")]);
}

#[tokio::test]
async fn the_range_excludes_the_given_run_only_when_one_is_given() {
    let f = Fixture::new().await;
    say(&f, f.run, 1, "t1", "one").await;
    end(&f, f.run).await;
    let other = seed_run(&f.pool, f.task, 2).await;
    say(&f, other, 1, "t1", "two").await;

    let all = continuation_range(&f.pool, f.task, ContinuationRange::ids_between(0, i64::MAX))
        .await
        .unwrap();
    let without = continuation_range(&f.pool, f.task, ContinuationRange::all_of_other_runs(other))
        .await
        .unwrap();

    assert_eq!((all.len(), without.len()), (2, 1));
}

// Scenario "Stored summary used": the last 2 turns come with their output although the stored
// summary covers them.
#[tokio::test]
async fn the_range_keeps_the_items_of_the_last_two_turns_when_asked_even_below_the_cover_id() {
    let f = Fixture::new().await;
    for (seq, turn) in [(1, "t1"), (2, "t2"), (3, "t3")] {
        say(&f, f.run, seq, turn, &format!("said in {turn}")).await;
    }
    let last = say(&f, f.run, 4, "t3", "said last in t3").await;

    let none = RunId::new();
    let with = ContinuationRange::after_stored_summary(none, last);
    let with = continuation_range(&f.pool, f.task, with).await.unwrap();
    let without = ContinuationRange::ids_between(last, i64::MAX);
    let without = continuation_range(&f.pool, f.task, without).await.unwrap();

    let texts: Vec<_> = with.iter().map(|row| row.text.as_str()).collect();
    assert_eq!(texts, ["said in t2", "said in t3", "said last in t3"]);
    assert!(without.is_empty());
}

// Scenario "Active run not covered".
#[tokio::test]
async fn the_summary_limit_is_the_highest_item_of_an_ended_run() {
    let f = Fixture::new().await;
    say(&f, f.run, 1, "t1", "one").await;
    let last_of_first = say(&f, f.run, 2, "t2", "two").await;
    end(&f, f.run).await;
    let second = seed_run(&f.pool, f.task, 2).await;
    say(&f, second, 1, "t1", "three").await;

    let limit = summary_limit(&f.pool, f.task).await.unwrap();

    assert_eq!(limit, Some(last_of_first));
}

#[tokio::test]
async fn the_summary_limit_is_none_while_no_run_has_ended() {
    let f = Fixture::new().await;
    say(&f, f.run, 1, "t1", "one").await;

    assert_eq!(summary_limit(&f.pool, f.task).await.unwrap(), None);
}
