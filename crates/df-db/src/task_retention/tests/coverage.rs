//! Coverage test (change `task-retention`, task 4.3, design D2): every foreign key to `tasks`,
//! `runs` and `blobs` from `pg_constraint`, plus the text-reference tables without a foreign
//! key, is classified as design D2 classifies it — removed with the purge or kept deliberately.
//! The test fails for a reference that is not classified, so a later table or column cannot
//! escape the purge silently, and for a classified entry that no reference has any more.

use sqlx::PgPool;

/// What design D2 does with the rows that reference a purged task, run or blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    /// The purge (or the scan, for the export leases) removes the referencing rows.
    Removed,
    /// The rows stay; the reference stays valid against the tombstone or the kept row.
    Kept,
}

/// The classification of design D2, per referencing table and column. Every foreign key to
/// `tasks`, `runs` and `blobs` must appear here; an entry without a foreign key fails too.
/// `blob_refs` is `Removed` for both of its keys: the references go with the purge, the
/// unreferenced `blobs` stay until the contract release (D6).
const CLASSIFIED: &[(&str, &str, Class)] = &[
    ("agent_requests", "addressee_task_id", Class::Removed),
    ("agent_requests", "run_id", Class::Removed),
    ("agent_requests", "task_id", Class::Removed),
    ("blob_refs", "sha256", Class::Removed),
    ("blob_refs", "task_id", Class::Removed),
    ("egress_allowlist", "task_id", Class::Removed),
    ("git_pushes", "run_id", Class::Removed),
    ("mcp_calls", "run_id", Class::Removed),
    ("memories", "created_by_run_id", Class::Kept),
    ("memories", "created_by_task_id", Class::Kept),
    ("memories", "updated_by_run_id", Class::Kept),
    ("memories", "updated_by_task_id", Class::Kept),
    ("memory_changes", "run_id", Class::Kept),
    ("memory_changes", "task_id", Class::Kept),
    ("model_usage", "run_id", Class::Removed),
    ("model_usage", "task_id", Class::Removed),
    ("model_usage_totals", "run_id", Class::Kept),
    ("model_usage_totals", "task_id", Class::Kept),
    ("push_check_exceptions", "task_id", Class::Removed),
    ("routines", "last_task_id", Class::Kept),
    ("run_memory_context", "run_id", Class::Removed),
    ("run_skills", "run_id", Class::Removed),
    ("runs", "task_id", Class::Kept),
    ("task_artifacts", "task_id", Class::Removed),
    ("task_dependencies", "depends_on_task_id", Class::Kept),
    ("task_dependencies", "task_id", Class::Kept),
    ("task_export_leases", "task_id", Class::Removed),
    ("task_messages", "delivered_run_id", Class::Removed),
    ("task_messages", "task_id", Class::Removed),
    ("task_session_states", "run_id", Class::Removed),
    ("task_session_states", "task_id", Class::Removed),
    ("task_summaries", "task_id", Class::Removed),
    ("tasks", "base_task_id", Class::Kept),
    ("tasks", "parent_id", Class::Kept),
    ("tool_calls", "run_id", Class::Removed),
    ("transcript_items", "run_id", Class::Removed),
    ("transcript_items", "task_id", Class::Removed),
];

/// The tables that reference a task by id without a foreign key (D2): they keep their rows and
/// clean up on their own.
const TEXT_REFERENCES: &[&str] = &["audit_log", "lifecycle_events", "outbox"];

/// The class of one referencing column, when design D2 classifies it.
fn class_of(table: &str, column: &str) -> Option<Class> {
    CLASSIFIED
        .iter()
        .find(|(t, c, _)| *t == table && *c == column)
        .map(|(_, _, class)| *class)
}

/// Every foreign key to `tasks`, `runs` and `blobs`, as `pg_constraint` lists it: the
/// referencing table, the referencing column and the referenced table.
async fn foreign_keys(pool: &PgPool) -> Vec<(String, String, String)> {
    sqlx::query_as(
        r"SELECT src.relname::text, a.attname::text, tgt.relname::text
           FROM pg_constraint c
           JOIN pg_class src ON src.oid = c.conrelid
           JOIN pg_class tgt ON tgt.oid = c.confrelid
           CROSS JOIN LATERAL unnest(c.conkey) AS k(attnum)
           JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum
           WHERE c.contype = 'f' AND tgt.relname IN ('tasks', 'runs', 'blobs')
           ORDER BY 1, 2, 3",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

// Task 4.3, design D2: the classification covers every foreign key to `tasks`, `runs` and
// `blobs` and nothing stale, and the text-reference tables have no foreign key.
#[tokio::test]
async fn every_reference_to_a_purged_row_is_classified() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fks = foreign_keys(&pool).await;
    assert!(!fks.is_empty(), "the query lists the foreign keys");

    let mut problems = Vec::new();
    for (table, column, ref_table) in &fks {
        if class_of(table, column).is_none() {
            problems.push(format!(
                "unclassified foreign key {table}.{column} -> {ref_table}"
            ));
        }
    }
    for (table, column, _) in CLASSIFIED {
        if !fks.iter().any(|(t, c, _)| t == table && c == column) {
            problems.push(format!(
                "classified entry {table}.{column} has no foreign key any more"
            ));
        }
    }
    for table in TEXT_REFERENCES {
        if fks.iter().any(|(t, _, _)| t == table) {
            problems.push(format!(
                "text-reference table {table} has a foreign key now; classify it in CLASSIFIED"
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "design D2 coverage:\n{}",
        problems.join("\n")
    );

    // The D2 decisions this release depends on, pinned: the summary goes with the purge, the
    // routine link, the usage totals and the tombstone links stay.
    assert_eq!(class_of("task_summaries", "task_id"), Some(Class::Removed));
    assert_eq!(class_of("routines", "last_task_id"), Some(Class::Kept));
    assert_eq!(class_of("model_usage_totals", "task_id"), Some(Class::Kept));
    assert_eq!(class_of("tasks", "parent_id"), Some(Class::Kept));
    assert_eq!(class_of("runs", "task_id"), Some(Class::Kept));
}
