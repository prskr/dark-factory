//! The right to follow the logs of one build: a session advisory lock, so that of all replicas
//! only one follows a build (design D4).

use df_core::ImageBuildId;
use sqlx::{PgConnection, PgPool};

use crate::pool::DbError;

/// Holds the lock while it lives. The lock belongs to a connection that left the pool: dropping the
/// value closes the connection, which releases the lock, also when the follower stops abruptly.
pub struct FollowLock {
    _connection: PgConnection,
}

/// Key of the lock of `build`: the first 8 bytes of its id.
fn lock_key(build: ImageBuildId) -> i64 {
    let bytes = build.as_uuid().as_u64_pair().0;
    i64::from_ne_bytes(bytes.to_ne_bytes())
}

/// Takes the follow lock of `build`; `None` while another replica holds it.
pub async fn try_follow(pool: &PgPool, build: ImageBuildId) -> Result<Option<FollowLock>, DbError> {
    let mut connection = pool.acquire().await?.detach();
    let locked = sqlx::query_scalar!(
        r#"SELECT pg_try_advisory_lock($1) AS "locked!""#,
        lock_key(build)
    )
    .fetch_one(&mut connection)
    .await?;
    Ok(locked.then_some(FollowLock {
        _connection: connection,
    }))
}
