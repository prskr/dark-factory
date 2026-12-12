-- Read-only workspaces without a volume (read-only-workspace-emptydir design D1, D6, D10).

-- Whether the workspace of a task is read-only: no PVC, no push, no WIP branch. Today exactly the
-- chats; a later change lets other tasks set it and relaxes the check.
ALTER TABLE tasks ADD COLUMN read_only_workspace BOOLEAN NOT NULL DEFAULT false;
UPDATE tasks SET read_only_workspace = true WHERE kind = 'chat';
ALTER TABLE tasks
    ADD CONSTRAINT tasks_read_only_workspace_check CHECK (read_only_workspace = (kind = 'chat'));

-- The PVCs of existing chats are deleted by hand (upgrade notes): the columns read as "no volume",
-- as `delete_volume` leaves them.
UPDATE tasks
SET volume_deleted_at = COALESCE(volume_deleted_at, now()),
    volume_provisioned_at = NULL
WHERE read_only_workspace;

-- The harness session of the last run of a task with a read-only workspace. `data` is an opaque
-- zstd-compressed tar archive of at most 8 MiB; it is already compressed, so TOAST doesn't try.
CREATE TABLE task_session_states (
    task_id            UUID PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    run_id             UUID NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    harness_session_id TEXT NOT NULL,
    data               BYTEA NOT NULL,
    size_bytes         INTEGER NOT NULL,
    updated_at         TIMESTAMPTZ NOT NULL
);
ALTER TABLE task_session_states ALTER COLUMN data SET STORAGE EXTERNAL;
