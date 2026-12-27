//! PostgreSQL connection pool construction with file-backed passwords and schema `search_path`.

use df_core::{ConfigError, DatabaseConfig};
use secrecy::ExposeSecret;
use sqlx::Executor;
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use thiserror::Error;

/// Database layer error type.
#[derive(Debug, Error)]
pub enum DbError {
    #[error("configuration error: {0}")]
    Config(#[from] ConfigError),
    #[error("invalid SQL identifier `{0}`")]
    InvalidIdentifier(String),
    #[error("invalid database data: {0}")]
    InvalidData(String),
    #[error("invalid database data: {0}")]
    Parse(#[from] df_core::ParseEnumError),
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("not found: {0}")]
    NotFound(String),
    /// The change violates a uniqueness or immutability rule.
    #[error("conflict: {0}")]
    Conflict(String),
    /// An MCP server cannot be saved; says which field is the problem.
    #[error("conflict: {}", .0.message())]
    McpServer(crate::mcp_servers::McpServerConflict),
    /// A credential reference cannot be deleted: something uses or owns it. The message is the
    /// text the credentials list shows.
    #[error("conflict: {0}")]
    CredentialInUse(String),
    /// The kind of a credential reference does not fit one of its consumers; the message is the
    /// text the form shows.
    #[error("conflict: {0}")]
    CredentialKind(String),
    /// The Forgejo instance of an `oauth` credential reference cannot change: project `.0` uses it
    /// and is not served by a route with the new instance.
    #[error("conflict: project `{0}` is on another forge")]
    ProjectOnAnotherForge(String),
    /// The forge credential of a project does not fit the forge that serves its repository.
    #[error("conflict: the credential belongs to another forge")]
    CredentialOnAnotherForge,
    /// A credential was edited, disconnected or deleted while a connect for it was in flight.
    #[error("conflict: the credential changed during the connect")]
    CredentialChanged,
    /// A model or wire API of a model provider is in use, or a persona's model does not fit its
    /// provider or harness.
    #[error("conflict: {0}")]
    ModelConflict(String),
    /// Another persona, `@holder`, already uses the handle or commit email (`field`) of a saved
    /// persona.
    #[error("conflict: @{holder} already uses this {field}")]
    PersonaFieldTaken {
        field: crate::catalog::PersonaField,
        holder: String,
    },
    /// The handle, display name or commit email of a saved persona breaks the rules of
    /// `df_core::PersonaIdentity`.
    #[error("invalid persona identity: {0}")]
    InvalidPersonaIdentity(df_core::IdentityError),
    /// A dependency of a new task can never be satisfied: the target is not a task of the project
    /// or is named twice, or it is a chat, the new task's parent task, a task above it, or a task
    /// that waits for one of them (design D2).
    #[error("invalid dependency `{key}`: {problem}")]
    InvalidDependency {
        key: String,
        problem: df_core::task_waits::DependencyProblem,
    },
    /// The `base_task` of a new task is no task of the project, or one that is Done, failed or
    /// cancelled.
    #[error("invalid base task `{0}`")]
    InvalidBaseTask(String),
    /// A new task would exceed `tasks.maxDepth` or `tasks.maxOpenSubtasks`.
    #[error("{0}")]
    DelegationLimit(#[from] crate::tasks::DelegationLimit),
    /// The branch of a new or reopened task is held by another open task of the project
    /// (`tasks_open_branch`). `task` is `None` when only the unique index noticed it.
    #[error("{}", branch_held_message(task.as_ref()))]
    BranchHeld { task: Option<df_core::TaskKey> },
    /// A board member interrupts a task whose run has no turn running.
    #[error("no turn is running")]
    NoTurnRunning,
    /// Marking the task done would cancel subtasks, or the forge gave no answer about a
    /// subtask's pull request: nothing is written; the lists are what the confirmation dialog
    /// of "Mark done" shows (design D8).
    #[error("marking the task done closes subtasks; confirmation required")]
    ConfirmClosing {
        /// The subtasks that would be cancelled, with the reason the dialog shows.
        cancelled: Vec<crate::tasks::ClosingCancel>,
        /// The subtasks whose pull request the forge did not answer.
        unknown: Vec<df_core::TaskKey>,
    },
    /// A command or a content write for a task that was deleted: deleted tasks are final
    /// (`task-retention` D9). Carries the task key.
    #[error("task `{0}` was deleted")]
    TaskDeleted(df_core::TaskKey),
    /// A descendant of a closing subtree was final at the first read and is open under the
    /// locks now: locking its run row now would hold task rows already. The caller
    /// rolls the transaction back and starts again, so the run row is locked before any task
    /// row.
    #[error("the subtree changed under the locks; roll back and retry")]
    SubtreeChanged,
    /// A subtree operation exhausted [`crate::tasks::MAX_SUBTREE_RETRIES`] attempts and the
    /// subtree kept changing under its locks; it fails instead of looping while writers keep
    /// reopening descendants.
    #[error("the subtree kept changing under the locks after {0} attempts")]
    SubtreeRetriesExhausted(u32),
    /// The content a write put under its key is gone: the sweep of unreferenced keys removed
    /// it before the metadata transaction locked the key row (`task-retention` D13, step 2).
    /// The writer puts again under a fresh key.
    #[error("the stored blob `{0}` is gone")]
    BlobKeyGone(String),
    /// A delete request for a task that is not deletable (spec "Deletable tasks"); the reason
    /// names the blocking task or run.
    #[error("task `{key}` cannot be deleted: {reason}")]
    NotDeletable {
        key: df_core::TaskKey,
        reason: crate::task_retention::DeletePrecondition,
    },
    #[error("permission or role management error: {0}")]
    RoleManagement(String),
}

/// Checks that the database answers a query (readiness probe).
pub async fn ping(pool: &PgPool) -> Result<(), DbError> {
    sqlx::query!("SELECT 1 AS one").fetch_one(pool).await?;
    Ok(())
}

/// Maximum length of a PostgreSQL identifier (`NAMEDATALEN - 1` = 63 bytes).
pub const MAX_SQL_IDENTIFIER_LEN: usize = 63;

/// Validates that `ident` is a safe PostgreSQL identifier (`^[a-zA-Z0-9_-]+$`)
/// up to 63 bytes (`MAX_SQL_IDENTIFIER_LEN`) for double-quoted SQL interpolation
/// and catalog lookups.
pub fn validate_sql_identifier(ident: &str) -> Result<&str, DbError> {
    if ident.is_empty()
        || ident.len() > MAX_SQL_IDENTIFIER_LEN
        || !ident
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(DbError::InvalidIdentifier(ident.to_string()));
    }
    Ok(ident)
}

/// Builds [`PgConnectOptions`] from [`DatabaseConfig`], reading the password from `password_file`.
pub fn build_connect_options(cfg: &DatabaseConfig) -> Result<PgConnectOptions, DbError> {
    validate_sql_identifier(&cfg.schema)?;
    let password = cfg.read_password()?;
    Ok(PgConnectOptions::new()
        .host(&cfg.host)
        .port(cfg.port)
        .database(&cfg.database)
        .username(&cfg.user)
        .password(password.expose_secret()))
}

/// A stored key that does not parse is invalid database data.
impl From<df_core::KeyError> for DbError {
    fn from(error: df_core::KeyError) -> Self {
        Self::InvalidData(error.to_string())
    }
}

/// Creates a [`PgPool`] from [`DatabaseConfig`] that sets `search_path` to `cfg.schema` on every connection.
#[expect(
    clippy::disallowed_methods,
    reason = "dynamic SQL: SET search_path with a validated identifier"
)]
pub async fn connect_pool(cfg: &DatabaseConfig) -> Result<PgPool, DbError> {
    let schema = validate_sql_identifier(&cfg.schema)?.to_string();
    let connect_options = build_connect_options(cfg)?;

    let pool = PgPoolOptions::new()
        .max_connections(cfg.max_connections)
        // Report every wait for a connection at DEBUG, so that the telemetry layer can turn
        // it into a span (design D3 of `sql-query-spans`). At `RUST_LOG=debug` the log gains
        // one line per connection taken from the pool.
        .acquire_time_level(log::LevelFilter::Debug)
        .after_connect(move |conn, _meta| {
            let schema = schema.clone();
            Box::pin(async move {
                let query = format!("SET search_path TO \"{schema}\"");
                // `schema` was validated by `validate_sql_identifier`
                conn.execute(sqlx::AssertSqlSafe(query)).await?;
                Ok(())
            })
        })
        .connect_with(connect_options)
        .await?;

    Ok(pool)
}

fn branch_held_message(task: Option<&df_core::TaskKey>) -> String {
    match task {
        Some(task) => format!("the branch is held by {task}"),
        None => "the branch is held by another task".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use df_core::config::MigrateRoleConfig;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn a_malformed_stored_task_key_is_invalid_database_data() {
        let error: DbError = "not a key".parse::<df_core::TaskKey>().unwrap_err().into();

        assert!(matches!(error, DbError::InvalidData(_)), "{error}");
    }

    #[test]
    fn validates_sql_identifiers() {
        assert!(validate_sql_identifier("dark_factory").is_ok());
        assert!(validate_sql_identifier("dark-factory-dev-app").is_ok());
        assert!(validate_sql_identifier("_schema1").is_ok());
        assert!(validate_sql_identifier("").is_err());
        assert!(validate_sql_identifier("1bad").is_ok());
        assert!(validate_sql_identifier("-bad").is_ok());
        assert!(validate_sql_identifier("bad\"quote").is_err());
        assert!(validate_sql_identifier("bad; DROP TABLE users;--").is_err());
        assert!(validate_sql_identifier("bad name").is_err());
        let exact_63 = "a".repeat(63);
        assert!(validate_sql_identifier(&exact_63).is_ok());
        let too_long_64 = "a".repeat(64);
        assert!(validate_sql_identifier(&too_long_64).is_err());
    }

    #[tokio::test]
    async fn connect_pool_sets_schema_search_path() {
        let server = df_test_postgres::server().await;
        let pool = server.database().await;
        sqlx::query("CREATE SCHEMA IF NOT EXISTS custom_df_schema")
            .execute(&pool)
            .await
            .unwrap();

        let row: (String,) = sqlx::query_as("SELECT current_database()")
            .fetch_one(&pool)
            .await
            .unwrap();
        let db_name = row.0;

        let mut pw_file = NamedTempFile::new().unwrap();
        writeln!(pw_file, "postgres").unwrap();

        let cfg = DatabaseConfig {
            host: server.host().into(),
            port: server.port(),
            database: db_name,
            user: "postgres".into(),
            password_file: pw_file.path().to_path_buf(),
            schema: "custom_df_schema".into(),
            max_connections: 2,
            migrate: MigrateRoleConfig::default(),
        };

        let custom_pool = connect_pool(&cfg).await.unwrap();
        let (current_schema,): (String,) = sqlx::query_as("SELECT current_schema()")
            .fetch_one(&custom_pool)
            .await
            .unwrap();
        assert_eq!(current_schema, "custom_df_schema");
    }
}
