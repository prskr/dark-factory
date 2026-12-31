//! PostgreSQL persistence, migrations, notifications, audit log, and blob storage for Dark Factory.

#![expect(
    clippy::disallowed_macros,
    reason = "df-db is the only crate that talks SQL (AGENTS.md, \"Database access\")"
)]
#![cfg_attr(test, expect(clippy::disallowed_methods, reason = "test fixtures"))]

use sqlx::migrate::Migrator;

pub mod artifacts;
pub mod audit;
pub mod blob_store;
pub mod blobs;
pub mod board_alerts;
pub mod catalog;
pub mod chat_views;
pub mod chats;
pub mod create_issue;
pub mod data_keys;
pub mod egress;
pub mod event_subscriptions;
pub mod git_pushes;
pub mod history_search;
pub mod image_builds;
pub mod jobs;
pub mod lifecycle_events;
pub mod mcp_servers;
pub mod memories;
pub mod migrate;
pub mod minion;
pub mod model_providers;
pub mod model_usage;
pub mod network_access;
pub mod notify;
pub mod oauth_clients;
pub mod oauth_grants;
pub mod outbox;
pub mod persona_keys;
pub mod placement;
pub mod pool;
pub mod projects;
pub mod push_checks;
pub mod requests;
pub mod routines;
pub mod run_events;
pub mod runs;
pub mod skills;
pub mod storage_metrics;
pub mod task_events;
pub mod task_export;
pub mod task_retention;
pub mod task_session_states;
pub mod task_summaries;
pub mod task_updates;
pub mod task_views;
pub mod tasks;
pub mod tool_calls;
pub mod transcript;
pub mod users;
pub mod volumes;
pub mod webhooks;

#[cfg(test)]
mod index_predicates;
#[cfg(test)]
mod oauth_testing;

pub use audit::{AuditLogRow, CredentialRefAuditDetails, NewAuditEntry, write_audit_entry};
pub use blob_store::{BlobKey, BlobStore, BlobStoreError, PgBlobStore};
pub use blobs::{BlobRow, TranscriptBlobs, sha256_hex};
pub use egress::{
    ActiveRun, ClusterServiceRule, EntryKind, EntryRecord, HostEntry, HostScope, active_runs,
    add_entry, create_http_host_entry, delete_entry, get_entry, http_host_entries,
    list_cluster_services, list_entries, lock_allowlist, make_global, next_policy_version,
    update_entry,
};
pub use migrate::run_migrate;
pub use notify::{Notification, Notifier, publish};
pub use placement::{PlacementError, place_on_branch};
pub use pool::{DbError, build_connect_options, connect_pool, ping, validate_sql_identifier};
pub use projects::{ForgeTarget, forge_target};
pub use run_events::apply_run_event;
pub use sqlx::PgPool;
pub use task_events::apply_task_event;
pub use task_retention::{
    DeletePolicy, DeletePrecondition, DueSoonTree, DueTree, PeriodSource, ProjectRetention,
    count_newly_due, delete_due_task, delete_task, deleted_key, due_soon_trees, due_trees,
    lock_live_task, project_retention, retention_on_anywhere, set_project_period,
    set_retention_hold, sync_instance_period,
};
pub use tasks::{
    AttachedPr, ClosingCancel, ClosingCancelReason, DelegationLimit, NewDependency, NewTask,
    OpenSubtask, SubtaskToMerge, SubtreeLock, TaskMessageRow, TaskPlacement, TaskRow, base_branch,
    cancel_subtask, cancel_task, claim_held_back_messages, complete_on_merge_as_tx,
    complete_on_merge_locked_tx, complete_on_merge_tx, create_task, create_task_on,
    create_task_on_tx, create_task_tx, edit_queued_message, format_assignment_prompt, get_task,
    interrupt_turn, list_undelivered_messages, lock_task_status, mark_prompt_delivered,
    mark_task_done, open_subtasks, queue_message, queue_message_tx, remove_queued_message,
    rename_task, set_task_title, stop_run, subtask_to_merge, text_block,
};

/// Embedded database migrations from `crates/df-db/migrations`.
pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");
