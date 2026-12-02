//! Credentials of the snapshot through the read cache (specs `credential-resolution`, `secret-store`).

use anyhow::Result;
use df_core::secret_cache::ReadCache;

use super::*;

#[tokio::test]
async fn credentials_come_from_the_read_cache_until_it_expires_and_an_expired_entry_is_no_fallback()
-> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    let secrets = Arc::new(TestSecrets::new("sk-1"));
    let now = Arc::new(Mutex::new(Instant::now()));
    let clock = Arc::clone(&now);
    let cache = ReadCache::with_clock(
        secrets.clone(),
        Duration::from_secs(30),
        Arc::new(move || *clock.lock().unwrap()),
    );
    let cached = cache.cached();
    let credential = |update: PolicyUpdate| {
        update.snapshot.unwrap().provider_credentials[&seed.credential.to_string()]
            .value
            .clone()
    };

    // Two snapshots within the lifetime read the store once.
    let first = credential(snapshot::build(&pool, cached.as_ref(), &git_settings()).await?);
    secrets.set("sk-2");
    let second = credential(snapshot::build(&pool, cached.as_ref(), &git_settings()).await?);
    assert_eq!((first.as_str(), second.as_str()), ("sk-1", "sk-1"));
    assert_eq!(secrets.reads(), 1);

    // After the lifetime the rotated value arrives.
    *now.lock().unwrap() += Duration::from_secs(31);
    let third = credential(snapshot::build(&pool, cached.as_ref(), &git_settings()).await?);
    assert_eq!(third, "sk-2");
    assert_eq!(secrets.reads(), 2);

    // An expired entry is not returned when the store fails.
    *now.lock().unwrap() += Duration::from_secs(31);
    secrets.fail();
    let failed = snapshot::build(&pool, cached.as_ref(), &git_settings()).await?;
    assert!(failed.snapshot.unwrap().provider_credentials.is_empty());
    Ok(())
}
