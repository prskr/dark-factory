//! PostgreSQL for tests: one shared server per machine, one database per test.
//!
//! Use it as a dev-dependency: it pulls in testcontainers, which must not end up in a binary.
//! The migrator is passed in, so this crate does not depend on the crate that owns the migrations.
//!
//! # Container lifecycle
//! testcontainers has no reaper (Ryuk) and does not drop statics at process exit, so a container
//! per process would leak. The container is marked reusable instead: all test binaries on the
//! machine share one container, which keeps running. Remove it with `docker ps -a` /
//! `docker rm -f <name>` (`df-test-postgres-*`). The name carries [`IMAGE_TAG`] and
//! [`CONFIG_REVISION`], because reuse matches by name only: changing the image or its settings
//! starts a new container.
//!
//! Tests never share a database. Test databases older than [`STALE_AFTER`] (10 s; temporary
//! templates [`TEMPLATE_STALE_AFTER`], 1 minute; the creation time is in the `UUIDv7` of the name)
//! are dropped when the server is first used by a test binary and
//! then while tests create databases, at most every [`SWEEP_INTERVAL`] (30 s) per process, so a
//! long run does not fill the container. Only databases without connections are dropped, and
//! `DROP DATABASE` has no `FORCE`: a database whose pool is still open, also in another test
//! binary, survives. Test pools keep one connection for their
//! whole lifetime (no idle timeout, no max lifetime), so a database without connections has no
//! pool. The databases of the last tests of a run stay until the next run sweeps them.
//!
//! # Templates
//! [`migrated_pool`] migrates a template database once per migration set and clones it for every
//! test (`CREATE DATABASE ... TEMPLATE`), which is much faster than migrating each database. The
//! template is named after the versions and checksums of the migrations, so changed migrations get
//! a new template. Old templates stay until the container is removed.
//!
//! When several test binaries start at the same time on a machine without the container, one
//! creates it and the others fail with a name conflict until it is running. They retry for up to
//! [`CONNECT_TIMEOUT`] and then find the container of the winner.
//!
//! # Unreachable container runtime
//! A start that fails is remembered for the process: every later [`server`], [`empty_pool`] and
//! [`migrated_pool`] call panics at once with the same message. A runtime that cannot be reached
//! at all (no socket, connection refused) is not retried; the message names `DOCKER_HOST`.
//! `DOCKER_HOST` need not be set: the default socket of Docker Engine works without it.
//!
//! # Existing server instead of a container
//! When [`URL_ENV`] is set (for example `postgres://postgres:postgres@localhost:5432/postgres`,
//! the PostgreSQL sidecar of an agent sandbox), no container is started: the URL names an
//! existing server, and host, port, user and password come from it. The role must be a
//! superuser; the tests rely on it. An unset variable keeps the container default. A set but
//! invalid URL, an unreachable server or a role without superuser fails every caller at once,
//! like an unreachable container runtime: the message names the variable and never prints the
//! password, and there is no fallback to a container. Per-test databases, templates and the
//! sweep of old databases work the same on both.

#![expect(
    clippy::disallowed_methods,
    reason = "test infrastructure that creates and drops databases (AGENTS.md, \"Database access\")"
)]

use std::{
    error::Error,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, ErrorKind},
    str::FromStr,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use sqlx::{
    Connection, PgConnection, PgPool,
    migrate::Migrator,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use testcontainers::{
    GenericImage, ImageExt, ReuseDirective, TestcontainersError,
    core::{ContainerPort, WaitFor, error::ClientError},
    runners::AsyncRunner,
};
use tokio::sync::OnceCell;
use url::Url;
use uuid::Uuid;

/// Tag of the `postgres` image.
const IMAGE_TAG: &str = "17-alpine";
/// Bump when changing the server settings or environment below, so existing containers are not reused.
const CONFIG_REVISION: u32 = 1;
const USER: &str = "postgres";
const PASSWORD: &str = "postgres";
const DATABASE_PREFIX: &str = "df_test_";
/// Migrated, connection-less databases that test databases are cloned from.
const TEMPLATE_PREFIX: &str = "df_tpl_";
/// A template under construction; renamed to its final name when complete.
const TEMPLATE_TMP_PREFIX: &str = "df_tpl_tmp_";
/// How test databases are cloned from the template: `FILE_COPY` or `WAL_LOG` (PostgreSQL 15+).
const CLONE_STRATEGY: &str = "FILE_COPY";
/// Test databases older than this (and without connections) are dropped by the sweep. A test
/// holds a connection from right after it creates its database, so the grace only covers that
/// gap. Short, because the databases of finished tests fill the container's disk: nextest creates
/// about 45 per second, each about 8 MB.
const STALE_AFTER: Duration = Duration::from_secs(10);
/// Temporary templates older than this (and without connections) are dropped by the sweep. Longer
/// than [`STALE_AFTER`]: a template has no connection between the end of its migrations and its
/// rename, and its age then includes the time the migrations took.
const TEMPLATE_STALE_AFTER: Duration = Duration::from_mins(1);
/// The sweep during a run happens at most this often per process.
const SWEEP_INTERVAL: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
const START_RETRY_PAUSE: Duration = Duration::from_millis(500);
/// Set to the URL of an existing PostgreSQL server to use it instead of starting a container.
pub const URL_ENV: &str = "DF_TEST_POSTGRES_URL";

/// The outcome of the first start, success or failure: a failed start is not retried by the
/// next test, every caller reports the same message.
static SERVER: OnceCell<Result<TestServer, String>> = OnceCell::const_new();

/// When this process last swept stale databases during a run.
static LAST_SWEEP: Mutex<Option<Instant>> = Mutex::new(None);

type StartError = Box<dyn Error + Send + Sync>;

/// Address of the shared PostgreSQL server; the role is a superuser.
///
/// Holds the connection options instead of host and port alone, because an existing server
/// ([`URL_ENV`]) also brings its own user and password.
pub struct TestServer {
    options: PgConnectOptions,
}

impl std::fmt::Debug for TestServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // PgConnectOptions' Debug may print the password; never show it.
        f.debug_struct("TestServer")
            .field("host", &self.options.get_host())
            .field("port", &self.options.get_port())
            .field("username", &self.options.get_username())
            .finish()
    }
}

/// The shared server, started on first use.
///
/// # Panics
/// When the container runtime is unreachable (at once, naming `DOCKER_HOST`), [`URL_ENV`] is
/// set but invalid or points at an unusable server, or PostgreSQL does not accept connections
/// in time. The failure is remembered: every later call in the process panics with the same
/// message instead of starting again.
pub async fn server() -> &'static TestServer {
    get_or_start(&SERVER, Box::pin(TestServer::start()))
        .await
        .as_ref()
        .expect("start the test PostgreSQL server")
}

/// A pool on a new, empty database.
pub async fn empty_pool() -> PgPool {
    server().await.database().await
}

/// A pool on a new database with `migrator` applied.
pub async fn migrated_pool(migrator: &Migrator) -> PgPool {
    let server = server().await;
    let template = server.template(migrator).await;
    server.database_from(Some(&template)).await
}

/// Waits until a connection of the pool's database waits for a lock, for a test that holds a row
/// and checks that another transaction queues behind it.
///
/// # Panics
/// When no connection waits for a lock within 10 seconds.
pub async fn wait_for_lock_wait(pool: &PgPool) {
    wait_for_lock_waits(pool, 1).await;
}

/// Waits until `n` connections of the pool's database wait for a lock, for a test that holds a
/// row and checks that several transactions queue behind it.
///
/// # Panics
/// When fewer than `n` connections wait for a lock within 10 seconds.
pub async fn wait_for_lock_waits(pool: &PgPool, n: i64) {
    let wait = async {
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .fetch_one(pool)
            .await
            .expect("read pg_stat_activity");
            if waiting >= n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .expect("no connection waited for a lock within 10 s");
}

/// Runs `start` on the first call and stores its outcome, a failure included.
async fn get_or_start<T>(
    cell: &OnceCell<Result<T, String>>,
    start: impl Future<Output = Result<T, String>>,
) -> &Result<T, String> {
    cell.get_or_init(|| start).await
}

/// Whether the container runtime cannot be reached at all (no socket, connection refused), as
/// opposed to a failure that goes away on retry such as the name conflict of the start race.
fn is_unreachable(error: &(dyn Error + 'static)) -> bool {
    if matches!(
        error.downcast_ref::<TestcontainersError>(),
        Some(TestcontainersError::Client(ClientError::Init(_)))
    ) {
        return true;
    }
    let mut current = Some(error);
    while let Some(e) = current {
        let refused = e.downcast_ref::<io::Error>().is_some_and(|io| {
            matches!(
                io.kind(),
                ErrorKind::NotFound | ErrorKind::ConnectionRefused
            )
        });
        if refused {
            return true;
        }
        current = e.source();
    }
    false
}

fn unreachable_message(docker_host: Option<&str>, error: &str) -> String {
    format!(
        "container runtime not reachable (DOCKER_HOST={}): {error}; set DOCKER_HOST, e.g. \
         unix://$XDG_RUNTIME_DIR/podman/podman.sock",
        docker_host.unwrap_or("<unset>")
    )
}

/// Where the shared server comes from: a container, or the existing server of [`URL_ENV`].
enum ServerSource {
    Container,
    Existing(Box<PgConnectOptions>),
}

/// The source of the shared server for the value of [`URL_ENV`]: `None` keeps the container
/// default; a set value must be a `postgres://`/`postgresql://` URL with user and host. The
/// error names the variable and never the password (the URL is not echoed back).
fn server_source(url: Option<&str>) -> Result<ServerSource, String> {
    let Some(url) = url else {
        return Ok(ServerSource::Container);
    };
    let invalid = |detail: String| {
        format!(
            "{URL_ENV} is set but not a usable PostgreSQL URL: {detail}; fix or unset {URL_ENV}"
        )
    };
    let parsed = Url::parse(url).map_err(|e| invalid(e.to_string()))?;
    if !matches!(parsed.scheme(), "postgres" | "postgresql") {
        return Err(invalid(format!(
            "scheme {:?} instead of postgres:// or postgresql://",
            parsed.scheme()
        )));
    }
    if parsed.username().is_empty() {
        return Err(invalid("no user in the URL".to_owned()));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(invalid("no host in the URL".to_owned()));
    }
    let options = PgConnectOptions::from_str(url).map_err(|e| invalid(e.to_string()))?;
    Ok(ServerSource::Existing(Box::new(options)))
}

/// Name of the template database for this migration set.
fn template_name(migrator: &Migrator) -> String {
    // The hash only has to be stable within one toolchain: a new toolchain builds a new template.
    let mut hasher = DefaultHasher::new();
    for migration in migrator.iter() {
        migration.version.hash(&mut hasher);
        migration.checksum.hash(&mut hasher);
    }
    format!("{TEMPLATE_PREFIX}{:016x}", hasher.finish())
}

/// Calls `attempt` until it succeeds or `timeout` has passed, pausing `pause` in between. Returns
/// the first error if it never succeeds (a later one is usually a consequence of it), and an
/// error that `is_fatal` at once.
#[expect(
    clippy::print_stderr,
    reason = "test utility: tests have no tracing subscriber"
)]
async fn retry_for<T, E: std::fmt::Display, F: Future<Output = Result<T, E>>>(
    timeout: Duration,
    pause: Duration,
    is_fatal: impl Fn(&E) -> bool,
    mut attempt: impl FnMut() -> F,
) -> Result<T, E> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut first_error = None;
    loop {
        match attempt().await {
            Ok(value) => return Ok(value),
            Err(e) if is_fatal(&e) => return Err(e),
            Err(e) => {
                // No tracing subscriber in tests.
                eprintln!("starting the PostgreSQL container failed, retrying: {e}");
                first_error.get_or_insert(e);
                if let Some(first) =
                    first_error.take_if(|_| tokio::time::Instant::now() >= deadline)
                {
                    return Err(first);
                }
                tokio::time::sleep(pause).await;
            }
        }
    }
}

impl TestServer {
    /// Starts the server this process uses: the existing server of [`URL_ENV`] when the variable
    /// is set, else the container. A set but unusable variable fails at once, with no fallback to
    /// a container.
    async fn start() -> Result<Self, String> {
        let url = match std::env::var(URL_ENV) {
            Ok(url) => Some(url),
            Err(std::env::VarError::NotPresent) => None,
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err(format!(
                    "{URL_ENV} is not valid Unicode; fix or unset {URL_ENV}"
                ));
            }
        };
        match server_source(url.as_deref())? {
            ServerSource::Container => Self::start_container_server().await,
            ServerSource::Existing(options) => Self::start_existing(*options).await,
        }
    }

    /// Starts (or finds) the container; retries because of the start race described in the module docs.
    /// An unreachable container runtime fails at once instead of after [`CONNECT_TIMEOUT`].
    async fn start_container_server() -> Result<Self, String> {
        let server = retry_for(
            CONNECT_TIMEOUT,
            START_RETRY_PAUSE,
            |e: &StartError| is_unreachable(&**e),
            Self::start_container,
        )
        .await
        .map_err(|e| {
            if is_unreachable(&*e) {
                unreachable_message(std::env::var("DOCKER_HOST").ok().as_deref(), &e.to_string())
            } else {
                e.to_string()
            }
        })?;
        server.wait_until_ready().await.map_err(|e| e.to_string())?;
        let admin = server
            .pool("postgres", 1)
            .await
            .map_err(|e| e.to_string())?;
        drop_stale_databases(&admin, STALE_AFTER, &[]).await;
        Ok(server)
    }

    /// Uses the existing server of [`URL_ENV`]: no container, no retry, no fallback. The role must
    /// be a superuser, like the `postgres` role of the container image.
    async fn start_existing(options: PgConnectOptions) -> Result<Self, String> {
        let server = Self { options };
        // Connect directly once: a pool retries a refused connection until its acquire timeout,
        // while an unusable existing server must fail at once.
        let options = server.options.clone().database("postgres");
        let mut connection =
            tokio::time::timeout(CONNECT_TIMEOUT, PgConnection::connect_with(&options))
                .await
                .map_err(|_elapsed| server.url_error("connection timed out"))?
                .map_err(|e| server.url_error(&e.to_string()))?;
        let superuser: bool =
            sqlx::query_scalar("SELECT rolsuper FROM pg_roles WHERE rolname = current_user")
                .fetch_one(&mut connection)
                .await
                .map_err(|e| server.url_error(&e.to_string()))?;
        connection
            .close()
            .await
            .map_err(|e| server.url_error(&e.to_string()))?;
        if !superuser {
            return Err(server.url_error("the role is not a superuser"));
        }
        let admin = server
            .pool("postgres", 1)
            .await
            .map_err(|e| server.url_error(&e.to_string()))?;
        drop_stale_databases(&admin, STALE_AFTER, &[]).await;
        Ok(server)
    }

    /// The message for a failure with the existing server of [`URL_ENV`]: it names the variable
    /// and the server, never the password.
    fn url_error(&self, error: &str) -> String {
        format!(
            "{URL_ENV} points at an unusable PostgreSQL server ({}:{}): {error}; fix or unset \
             {URL_ENV}",
            self.options.get_host(),
            self.options.get_port()
        )
    }

    async fn start_container() -> Result<Self, StartError> {
        let container = GenericImage::new("postgres", IMAGE_TAG)
            .with_exposed_port(ContainerPort::Tcp(5432))
            .with_wait_for(WaitFor::message_on_stderr(
                "database system is ready to accept connections",
            ))
            .with_env_var("POSTGRES_PASSWORD", PASSWORD)
            .with_cmd(["postgres", "-c", "fsync=off", "-c", "max_connections=500"])
            .with_container_name(format!("df-test-postgres-{IMAGE_TAG}-r{CONFIG_REVISION}"))
            .with_reuse(ReuseDirective::Always)
            .start()
            .await?;
        // Dropping the handle leaves a reusable container running.
        let host = match container.get_host().await?.to_string().as_str() {
            // `localhost` may resolve to `::1`, which VMs without IPv6 cannot reach.
            "localhost" => "127.0.0.1".to_owned(),
            host => host.to_owned(),
        };
        Ok(Self {
            options: PgConnectOptions::new()
                .host(&host)
                .port(container.get_host_port_ipv4(5432).await?)
                .username(USER)
                .password(PASSWORD),
        })
    }

    /// The image logs the "ready" message once for its temporary init server before the real one
    /// listens, so wait for an actual connection.
    async fn wait_until_ready(&self) -> Result<(), sqlx::Error> {
        let deadline = tokio::time::Instant::now() + CONNECT_TIMEOUT;
        loop {
            match self.pool("postgres", 1).await {
                Ok(_) => return Ok(()),
                Err(e) if tokio::time::Instant::now() >= deadline => return Err(e),
                Err(_) => tokio::time::sleep(Duration::from_millis(250)).await,
            }
        }
    }

    pub fn host(&self) -> &str {
        self.options.get_host()
    }

    pub fn port(&self) -> u16 {
        self.options.get_port()
    }

    /// A pool on the `postgres` database as the superuser, for role and database setup.
    pub async fn admin_pool(&self, max_connections: u32) -> PgPool {
        self.pool("postgres", max_connections)
            .await
            .expect("connect to the test server")
    }

    /// A pool on a new, empty database.
    pub async fn database(&self) -> PgPool {
        self.database_from(None).await
    }

    /// A pool on a new database, cloned from `template` if given.
    ///
    /// Pools are created per call and never cached in a static: every `#[tokio::test]` has its own
    /// runtime, and a pool must not outlive the runtime it was created on.
    async fn database_from(&self, template: Option<&str>) -> PgPool {
        let name = format!("{DATABASE_PREFIX}{}", Uuid::now_v7().simple());
        let template = template.map_or_else(String::new, |t| {
            format!(" TEMPLATE \"{t}\" STRATEGY {CLONE_STRATEGY}")
        });
        let admin = self.admin_pool(1).await;
        if take_sweep_slot(Instant::now()) {
            drop_stale_databases(&admin, STALE_AFTER, &[]).await;
        }
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE DATABASE \"{name}\"{template}"
        )))
        .execute(&admin)
        .await
        .expect("create the test database");
        self.pool(&name, 5)
            .await
            .expect("connect to the test database")
    }

    /// Name of the migrated template for `migrator`, built if it does not exist yet.
    ///
    /// Safe across processes: the template is built under a temporary name and renamed when done
    /// (atomic), so nobody clones a half-migrated database; the loser of a race drops its copy.
    async fn template(&self, migrator: &Migrator) -> String {
        let name = template_name(migrator);
        let admin = self.admin_pool(1).await;
        if database_exists(&admin, &name).await {
            return name;
        }

        let tmp = format!("{TEMPLATE_TMP_PREFIX}{}", Uuid::now_v7().simple());
        create_database(&admin, &tmp).await;
        let pool = self
            .pool(&tmp, 1)
            .await
            .expect("connect to the template database");
        migrator
            .run(&pool)
            .await
            .expect("apply migrations to the template database");
        pool.close().await;
        execute(
            &admin,
            &format!("ALTER DATABASE \"{tmp}\" WITH ALLOW_CONNECTIONS false IS_TEMPLATE true"),
        )
        .await
        .expect("mark the database as a template");

        // The closed sessions can take a moment to disappear; a taken name means another process won.
        for _ in 0..50 {
            match execute(
                &admin,
                &format!("ALTER DATABASE \"{tmp}\" RENAME TO \"{name}\""),
            )
            .await
            {
                Ok(()) => return name,
                Err(_) if database_exists(&admin, &name).await => break,
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
        // Lost the race, or gave up: the template must exist either way.
        execute(
            &admin,
            &format!("ALTER DATABASE \"{tmp}\" IS_TEMPLATE false"),
        )
        .await
        .ok(); // another test binary may have cleaned it up already
        execute(&admin, &format!("DROP DATABASE \"{tmp}\""))
            .await
            .ok(); // same as above
        assert!(
            database_exists(&admin, &name).await,
            "could not create the template database {name}"
        );
        name
    }

    async fn pool(&self, database: &str, max_connections: u32) -> Result<PgPool, sqlx::Error> {
        let options = self.options.clone().database(database);
        pool_options(max_connections).connect_with(options).await
    }
}

/// Test pools keep one connection for their whole lifetime: a database without connections then
/// has no pool, which is what the sweep relies on. The sqlx defaults (no minimum, idle timeout 10
/// minutes) would let an idle test lose its database.
fn pool_options(max_connections: u32) -> PgPoolOptions {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
}

/// Whether a sweep is due, given the instant of the last one.
fn sweep_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|last| now.saturating_duration_since(last) >= SWEEP_INTERVAL)
}

/// Claims the sweep for this process if one is due.
fn take_sweep_slot(now: Instant) -> bool {
    let mut last = LAST_SWEEP
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let due = sweep_due(*last, now);
    if due {
        *last = Some(now);
    }
    due
}

async fn execute(admin: &PgPool, sql: &str) -> Result<(), sqlx::Error> {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .execute(admin)
        .await
        .map(|_| ())
}

async fn create_database(admin: &PgPool, name: &str) {
    execute(admin, &format!("CREATE DATABASE \"{name}\""))
        .await
        .expect("create the database");
}

async fn database_exists(admin: &PgPool, name: &str) -> bool {
    sqlx::query_scalar("SELECT EXISTS (SELECT FROM pg_database WHERE datname = $1)")
        .bind(name)
        .fetch_one(admin)
        .await
        .expect("query pg_database")
}

/// When the database `name` (`<prefix><UUIDv7>`) was created, if it follows that scheme.
fn created_at(name: &str, prefix: &str) -> Option<SystemTime> {
    let (secs, nanos) = Uuid::parse_str(name.strip_prefix(prefix)?)
        .ok()?
        .get_timestamp()?
        .to_unix();
    Some(UNIX_EPOCH + Duration::new(secs, nanos))
}

/// Drops test databases and unfinished templates older than `grace` that have no connection (see
/// [`stale_databases`]); one that gets a connection meanwhile survives (no `FORCE`). Names that do
/// not follow the scheme are left alone; all errors are ignored (best effort). An empty `names`
/// sweeps all standard prefixes; otherwise only those exact names are considered.
async fn drop_stale_databases(admin: &PgPool, grace: Duration, names: &[&str]) {
    for name in stale_databases(admin, grace, names).await {
        if name.starts_with(TEMPLATE_TMP_PREFIX) {
            // A build that died after marking the database as template; templates cannot be dropped.
            execute(
                admin,
                &format!("ALTER DATABASE \"{name}\" IS_TEMPLATE false"),
            )
            .await
            .ok(); // another test binary may have dropped it already
        }
        execute(admin, &format!("DROP DATABASE \"{name}\""))
            .await
            .ok(); // another test binary may have dropped it or connected to it meanwhile
    }
}

/// Test databases older than `grace` and temporary templates older than [`TEMPLATE_STALE_AFTER`]
/// that have no connection. Databases in use are left out up front: `DROP DATABASE` would wait up
/// to 5 s for their connections to end. An empty `names` considers all standard prefixes;
/// otherwise only those exact names are considered.
async fn stale_databases(admin: &PgPool, grace: Duration, names: &[&str]) -> Vec<String> {
    let candidates: Vec<String> = sqlx::query_scalar(
        "SELECT datname FROM pg_database d
         WHERE NOT EXISTS (SELECT 1 FROM pg_stat_activity a WHERE a.datname = d.datname)",
    )
    .fetch_all(admin)
    .await
    .unwrap_or_default();
    let now = SystemTime::now();
    candidates
        .into_iter()
        .filter(|name| {
            (names.is_empty() || names.contains(&name.as_str()))
                && [
                    (TEMPLATE_TMP_PREFIX, TEMPLATE_STALE_AFTER),
                    (DATABASE_PREFIX, grace),
                ]
                .into_iter()
                .any(|(prefix, grace)| {
                    created_at(name, prefix).is_some_and(|created| created < now - grace)
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use sqlx::{
        SqlSafeStr,
        migrate::{Migration, MigrationType},
    };

    use super::*;

    static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

    async fn table_exists(pool: &PgPool, name: &str) -> sqlx::Result<bool> {
        sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
            .bind(name)
            .fetch_one(pool)
            .await
    }

    /// Polls `pg_stat_activity` until the server lists no connection to `name` (at most 10 s).
    async fn wait_until_unconnected(admin: &PgPool, name: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let connections: i64 =
                sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE datname = $1")
                    .bind(name)
                    .fetch_one(admin)
                    .await
                    .expect("query pg_stat_activity");
            assert!(
                connections == 0 || tokio::time::Instant::now() < deadline,
                "{connections} connection(s) to {name} remain 10 s after the pool was closed"
            );
            if connections == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn retry_for_succeeds_after_failures_and_keeps_the_first_error_when_giving_up()
    -> Result<(), String> {
        let mut calls = 0;
        let value = retry_for(
            Duration::from_secs(5),
            Duration::from_millis(1),
            |_: &String| false,
            || {
                calls += 1;
                let n = calls;
                std::future::ready(if n < 3 {
                    Err(format!("error {n}"))
                } else {
                    Ok(n)
                })
            },
        )
        .await?;
        assert_eq!(value, 3);

        let err = retry_for(
            Duration::from_millis(20),
            Duration::from_millis(5),
            |_: &String| false,
            || {
                calls += 1;
                let n = calls;
                async move { Err::<(), _>(format!("error {n}")) }
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err, "error 4");
        Ok(())
    }

    #[tokio::test]
    async fn a_failed_start_is_remembered_and_reported_to_every_caller() {
        let cell: OnceCell<Result<u8, String>> = OnceCell::const_new();
        let calls = std::sync::atomic::AtomicU32::new(0);
        let start = || async {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err::<u8, _>("no runtime".to_owned())
        };

        let first = get_or_start(&cell, start()).await;
        let second = get_or_start(&cell, start()).await;

        assert_eq!(first.as_ref().unwrap_err(), "no runtime");
        assert_eq!(second.as_ref().unwrap_err(), "no runtime");
        // `start()` is evaluated twice here, but only the first future is ever polled.
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn retry_for_gives_up_at_once_on_a_fatal_error() {
        let mut calls = 0;
        let err = retry_for(
            Duration::from_secs(60),
            Duration::from_millis(1),
            |e: &String| e == "fatal",
            || {
                calls += 1;
                std::future::ready(Err::<(), _>("fatal".to_owned()))
            },
        )
        .await
        .unwrap_err();
        assert_eq!((err.as_str(), calls), ("fatal", 1));
    }

    #[test]
    fn a_missing_socket_or_refused_connection_means_the_runtime_is_unreachable() {
        for kind in [ErrorKind::NotFound, ErrorKind::ConnectionRefused] {
            let error = TestcontainersError::Io(io::Error::from(kind));
            assert!(is_unreachable(&error), "{kind:?}");
        }
        let conflict = TestcontainersError::Io(io::Error::other("name conflict"));
        assert!(!is_unreachable(&conflict));
    }

    #[test]
    fn the_unreachable_message_names_docker_host_and_the_fix() {
        let message = unreachable_message(None, "Socket not found: /var/run/docker.sock");
        assert!(
            message.contains("DOCKER_HOST=<unset>")
                && message.contains("Socket not found: /var/run/docker.sock")
                && message.contains("set DOCKER_HOST"),
            "{message}"
        );
        assert!(
            unreachable_message(Some("unix:///x.sock"), "e").contains("DOCKER_HOST=unix:///x.sock")
        );
    }

    #[test]
    fn an_unset_url_variable_selects_the_container() {
        assert!(matches!(server_source(None), Ok(ServerSource::Container)));
    }

    #[test]
    fn a_set_url_variable_selects_the_existing_server_with_its_address() {
        let Ok(ServerSource::Existing(options)) =
            server_source(Some("postgres://alice:secret@db.example.com:5433/postgres"))
        else {
            panic!("expected the existing server");
        };
        assert_eq!(options.get_host(), "db.example.com");
        assert_eq!(options.get_port(), 5433);
        assert_eq!(options.get_username(), "alice");
    }

    #[test]
    fn the_url_variable_accepts_postgresql_scheme_and_defaults_the_port() {
        let Ok(ServerSource::Existing(options)) =
            server_source(Some("postgresql://alice:secret@db.example.com/otherdb"))
        else {
            panic!("expected the existing server");
        };
        assert_eq!(options.get_port(), 5432);
    }

    #[test]
    fn an_invalid_url_variable_fails_naming_the_variable_and_never_the_password() {
        for url in [
            "",
            "db.example.com",
            "http://alice:secret@db.example.com:5432/postgres",
            "postgres://db.example.com:5432/postgres",
            "postgres://alice:secret@/postgres",
            "postgres://:secret@db.example.com/postgres",
            "postgres://alice:secret@db.example.com:notaport/postgres",
            "postgres://alice:secret@db.example.com/postgres?port=notaport",
            "postgres://alice:secret%FF@db.example.com/postgres",
        ] {
            let Err(message) = server_source(Some(url)) else {
                panic!("{url:?} was accepted");
            };
            assert!(message.contains(URL_ENV), "{message}");
            assert!(!message.contains("secret"), "{message}");
        }
    }

    #[test]
    fn the_existing_server_error_and_debug_name_the_server_but_never_the_password() {
        let Ok(ServerSource::Existing(options)) =
            server_source(Some("postgres://alice:secret@db.example.com:5433/postgres"))
        else {
            panic!("expected the existing server");
        };
        let server = TestServer { options: *options };
        let debug = format!("{server:?}");
        assert!(!debug.contains("secret"), "{debug}");
        let message = server.url_error("connection refused");
        assert!(
            message.contains(URL_ENV)
                && message.contains("db.example.com")
                && message.contains("5433"),
            "{message}"
        );
        assert!(!message.contains("secret"), "{message}");
    }

    #[tokio::test]
    async fn pools_are_isolated() -> sqlx::Result<()> {
        let (a, b) = (empty_pool().await, empty_pool().await);
        sqlx::query("CREATE TABLE only_in_a (id int)")
            .execute(&a)
            .await?;
        assert!(table_exists(&a, "only_in_a").await?);
        assert!(!table_exists(&b, "only_in_a").await?);
        Ok(())
    }

    #[tokio::test]
    async fn migrated_pool_applies_the_migrator_and_empty_pool_does_not() -> sqlx::Result<()> {
        let migrated = migrated_pool(&MIGRATOR).await;
        let empty = empty_pool().await;
        assert!(table_exists(&migrated, "migrated").await?);
        assert!(!table_exists(&empty, "migrated").await?);
        Ok(())
    }

    #[tokio::test]
    async fn server_connects_as_superuser() -> sqlx::Result<()> {
        let server = server().await;
        assert_ne!(server.port(), 0);
        let superuser: bool =
            sqlx::query_scalar("SELECT rolsuper FROM pg_roles WHERE rolname = current_user")
                .fetch_one(&server.admin_pool(1).await)
                .await?;
        assert!(superuser);
        Ok(())
    }

    /// Name of a database created `age` ago, as `drop_stale_databases` reads it from the `UUIDv7`.
    fn aged_name(prefix: &str, age: Duration) -> String {
        let at = SystemTime::now() - age;
        let since_epoch = at.duration_since(UNIX_EPOCH).expect("after the epoch");
        let ts = uuid::Timestamp::from_unix(
            uuid::NoContext,
            since_epoch.as_secs(),
            since_epoch.subsec_nanos(),
        );
        format!("{prefix}{}", Uuid::new_v7(ts).simple())
    }

    #[tokio::test]
    async fn only_databases_older_than_the_grace_period_are_dropped() -> sqlx::Result<()> {
        let admin = server().await.admin_pool(1).await;
        // Build the template before timestamping the fixtures: a slow first migration must not
        // make a fresh fixture stale before it is created.
        migrated_pool(&MIGRATOR).await;
        let template = template_name(&MIGRATOR);
        let old = aged_name(DATABASE_PREFIX, STALE_AFTER + Duration::from_secs(60));
        let fresh = aged_name(DATABASE_PREFIX, Duration::ZERO);
        let old_tmp = aged_name(
            TEMPLATE_TMP_PREFIX,
            TEMPLATE_STALE_AFTER + Duration::from_secs(60),
        );
        let fresh_tmp = aged_name(TEMPLATE_TMP_PREFIX, Duration::ZERO);
        // A template whose migrations ran longer than a test database's grace period: between
        // closing its pool and the rename it has no connection.
        let migrating_tmp = aged_name(TEMPLATE_TMP_PREFIX, STALE_AFTER + Duration::from_secs(5));
        let unparsable = format!("{DATABASE_PREFIX}not_a_uuid_{}", Uuid::now_v7().simple());
        let fixtures = [
            old.as_str(),
            fresh.as_str(),
            old_tmp.as_str(),
            fresh_tmp.as_str(),
            migrating_tmp.as_str(),
            unparsable.as_str(),
        ];
        for name in fixtures.iter().copied() {
            create_database(&admin, name).await;
        }
        // A build that died between marking the database as template and renaming it.
        execute(
            &admin,
            &format!("ALTER DATABASE \"{old_tmp}\" WITH IS_TEMPLATE true"),
        )
        .await?;

        drop_stale_databases(&admin, STALE_AFTER, &fixtures).await;

        assert!(!database_exists(&admin, &old).await);
        assert!(!database_exists(&admin, &old_tmp).await);
        for kept in [&fresh, &fresh_tmp, &migrating_tmp, &unparsable, &template] {
            assert!(database_exists(&admin, kept).await, "{kept} was dropped");
        }
        Ok(())
    }

    #[tokio::test]
    async fn the_sweep_drops_released_databases_and_keeps_those_with_an_open_pool()
    -> sqlx::Result<()> {
        let server = server().await;
        let admin = server.admin_pool(1).await;
        // Younger than STALE_AFTER, so automatic sweeps of concurrent tests ignore these
        // databases; this test sweeps only its own fixtures with a shorter grace period.
        let grace = Duration::from_secs(1);
        let age = grace + Duration::from_secs(2);
        let released = aged_name(DATABASE_PREFIX, age);
        let open = aged_name(DATABASE_PREFIX, age);
        let bystander = aged_name(DATABASE_PREFIX, age);
        let fixtures = [released.as_str(), open.as_str()];
        create_database(&admin, &released).await;
        create_database(&admin, &open).await;
        create_database(&admin, &bystander).await;
        let released_pool = server.pool(&released, 5).await?;
        // Idle, like a test of another process that sends no query for a while.
        let open_pool = server.pool(&open, 5).await?;

        // While its pool is open, the old database survives.
        drop_stale_databases(&admin, grace, &fixtures).await;
        assert!(database_exists(&admin, &released).await);
        assert!(
            database_exists(&admin, &bystander).await,
            "a custom-grace sweep dropped another test's database"
        );

        released_pool.close().await;
        // Closing the pool does not wait for the server to end the backends: the sweep skips a
        // database it still lists a connection to.
        wait_until_unconnected(&admin, &released).await;
        drop_stale_databases(&admin, grace, &fixtures).await;

        assert!(!database_exists(&admin, &released).await);
        assert!(database_exists(&admin, &open).await);
        let one: i32 = sqlx::query_scalar("SELECT 1").fetch_one(&open_pool).await?;
        assert_eq!(one, 1);
        Ok(())
    }

    /// `DROP DATABASE` waits up to 5 s for the connections of a database in use before it fails;
    /// with many such databases in a busy run, sweeps blocked database creation for minutes.
    #[tokio::test]
    async fn the_sweep_does_not_try_databases_with_connections() -> sqlx::Result<()> {
        let server = server().await;
        let admin = server.admin_pool(1).await;
        // Younger than STALE_AFTER, so automatic sweeps of concurrent tests ignore these
        // databases; this test lists only its own candidates and drops nothing.
        let grace = Duration::from_secs(1);
        let age = Duration::from_secs(5);
        let released = aged_name(DATABASE_PREFIX, age);
        let open = aged_name(DATABASE_PREFIX, age);
        let fixtures = [released.as_str(), open.as_str()];
        create_database(&admin, &released).await;
        create_database(&admin, &open).await;
        let _open_pool = server.pool(&open, 5).await?;

        let candidates = stale_databases(&admin, grace, &fixtures).await;

        assert!(candidates.contains(&released), "{candidates:?}");
        assert!(!candidates.contains(&open), "{candidates:?}");
        Ok(())
    }

    #[test]
    fn the_sweep_is_due_at_most_once_per_interval() {
        let start = Instant::now();
        assert!(sweep_due(None, start));
        assert!(!sweep_due(Some(start), start));
        assert!(!sweep_due(Some(start), start + SWEEP_INTERVAL / 2));
        assert!(sweep_due(Some(start), start + SWEEP_INTERVAL));
    }

    #[test]
    fn test_pools_keep_one_connection_without_idle_timeout_or_max_lifetime() {
        let options = pool_options(5);
        assert_eq!(options.get_min_connections(), 1);
        assert_eq!(options.get_idle_timeout(), None);
        assert_eq!(options.get_max_lifetime(), None);
    }

    #[tokio::test]
    async fn template_is_built_once_and_cannot_be_connected_to() -> sqlx::Result<()> {
        let admin = server().await.admin_pool(1).await;
        let template = template_name(&MIGRATOR);
        let state = || async {
            sqlx::query_as::<_, (i32, bool, bool)>(
                "SELECT oid::int, datallowconn, datistemplate FROM pg_database WHERE datname = $1",
            )
            .bind(&template)
            .fetch_one(&admin)
            .await
        };

        migrated_pool(&MIGRATOR).await;
        let (oid, allow_connections, is_template) = state().await?;
        migrated_pool(&MIGRATOR).await;

        assert!(!allow_connections);
        assert!(is_template);
        assert_eq!(state().await?.0, oid, "the template was rebuilt");
        Ok(())
    }

    #[tokio::test]
    async fn concurrent_first_use_builds_exactly_one_template() -> sqlx::Result<()> {
        // A migration set no other test uses, so its template does not exist yet.
        let version = i64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("after the epoch")
                .as_micros(),
        )
        .expect("fits in i64");
        let migrator = std::sync::Arc::new(Migrator {
            migrations: Cow::Owned(vec![Migration::new(
                version,
                "unique".into(),
                MigrationType::Simple,
                "CREATE TABLE unique_table (id int)".into_sql_str(),
                false,
            )]),
            ..Migrator::DEFAULT
        });

        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..8 {
            let migrator = migrator.clone();
            tasks.spawn(async move { migrated_pool(&migrator).await });
        }
        let mut pools = Vec::new();
        while let Some(pool) = tasks.join_next().await {
            pools.push(pool.expect("task panicked"));
        }

        for pool in &pools {
            assert!(table_exists(pool, "unique_table").await?);
        }
        let admin = server().await.admin_pool(1).await;
        let templates: i64 =
            sqlx::query_scalar("SELECT count(*) FROM pg_database WHERE datname = $1")
                .bind(template_name(&migrator))
                .fetch_one(&admin)
                .await?;
        assert_eq!(templates, 1);
        Ok(())
    }
}
