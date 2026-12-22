-- Task retention (change `task-retention`, design D1, D3, D4, D6, D8, D11): the tombstone
-- columns of `tasks`, the closed time maintained by a trigger, the retention periods (instance
-- and project), the usage totals, the export leases and the blob references, with the backfill
-- of `closed_at` and `blob_refs`. This migration deletes no data.

-- D1: the tombstone. `deleted_at` and `deleted_by` are both null or both set; `purged_at` only
-- with `deleted_at`. D8: the Keep exemption of a task from automatic deletion.
ALTER TABLE tasks
    ADD COLUMN deleted_at TIMESTAMPTZ,
    ADD COLUMN deleted_by JSONB,
    ADD COLUMN purge_started_at TIMESTAMPTZ,
    ADD COLUMN purged_at TIMESTAMPTZ,
    ADD COLUMN closed_at TIMESTAMPTZ,
    ADD COLUMN retention_hold BOOLEAN NOT NULL DEFAULT false,
    ADD CONSTRAINT tasks_deleted_check CHECK ((deleted_at IS NULL) = (deleted_by IS NULL)),
    ADD CONSTRAINT tasks_purged_check CHECK (purged_at IS NULL OR deleted_at IS NOT NULL);

-- D3: the closed time, maintained in one place instead of every status update path. A task is
-- closed in `completed`, `cancelled` or `failed`, a chat when it is archived; leaving the state
-- clears the time again, so a reopened task counts from its next close.
CREATE FUNCTION tasks_maintain_closed_at() RETURNS trigger AS $$
BEGIN
    IF NEW.kind = 'chat' THEN
        IF NEW.archived_at IS NOT NULL AND OLD.archived_at IS NULL THEN
            NEW.closed_at := now();
        ELSIF NEW.archived_at IS NULL AND OLD.archived_at IS NOT NULL THEN
            NEW.closed_at := NULL;
        END IF;
    ELSIF NEW.status IN ('completed', 'cancelled', 'failed')
        AND OLD.status NOT IN ('completed', 'cancelled', 'failed') THEN
        NEW.closed_at := now();
    ELSIF NEW.status NOT IN ('completed', 'cancelled', 'failed')
        AND OLD.status IN ('completed', 'cancelled', 'failed') THEN
        NEW.closed_at := NULL;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER tasks_maintain_closed_at
    BEFORE UPDATE ON tasks
    FOR EACH ROW EXECUTE FUNCTION tasks_maintain_closed_at();

-- The backfill of `closed_at`: the later of `updated_at` and the last run's `ended_at` (a chat:
-- `archived_at`). The update changes no status and no archive record, so the trigger above
-- leaves the backfilled values alone.
UPDATE tasks t
SET closed_at = CASE
        WHEN t.kind = 'chat' THEN t.archived_at
        ELSE GREATEST(t.updated_at, (SELECT max(r.ended_at) FROM runs r WHERE r.task_id = t.id))
    END
WHERE (t.kind = 'chat' AND t.archived_at IS NOT NULL)
   OR (t.kind <> 'chat' AND t.status IN ('completed', 'cancelled', 'failed'));

-- D5: the due tasks of a scan, indexed.
CREATE INDEX tasks_closed_at_idx ON tasks (closed_at) WHERE deleted_at IS NULL;

-- D3: the project period (NULL = instance default, 0 = never, > 0 = days) and the time a change
-- of it started the 7-day grace.
ALTER TABLE projects
    ADD COLUMN task_retention_days INTEGER
        CONSTRAINT projects_task_retention_days_check CHECK (task_retention_days >= 0),
    ADD COLUMN task_retention_changed_at TIMESTAMPTZ;

-- D3: the instance period, one row that always exists. The leader keeps it in step with
-- `taskRetention.deleteAfterDays` at start and sets `changed_at` when that turns retention on or
-- shortens it.
CREATE TABLE instance_retention (
    id                BOOLEAN PRIMARY KEY DEFAULT true CHECK (id),
    delete_after_days INTEGER NOT NULL DEFAULT 0 CHECK (delete_after_days >= 0),
    changed_at        TIMESTAMPTZ
);

INSERT INTO instance_retention (id) VALUES (true);

-- D4: the usage sums the purge aggregates the per-request records into before it deletes them.
CREATE TABLE model_usage_totals (
    task_id            UUID NOT NULL REFERENCES tasks(id),
    run_id             UUID REFERENCES runs(id),
    minion_job         TEXT,
    model              TEXT NOT NULL DEFAULT '',
    wire_api           TEXT NOT NULL,
    requests           BIGINT NOT NULL DEFAULT 0,
    unknown_requests   BIGINT NOT NULL DEFAULT 0,
    input_tokens       BIGINT NOT NULL DEFAULT 0,
    output_tokens      BIGINT NOT NULL DEFAULT 0,
    cache_read_tokens  BIGINT NOT NULL DEFAULT 0,
    cache_write_tokens BIGINT NOT NULL DEFAULT 0,
    CONSTRAINT model_usage_totals_unique
        UNIQUE NULLS NOT DISTINCT (task_id, run_id, minion_job, model, wire_api)
);

-- D11: a running export holds its task; the purge skips a task with an unexpired lease.
CREATE TABLE task_export_leases (
    id         UUID PRIMARY KEY,
    task_id    UUID NOT NULL REFERENCES tasks(id),
    expires_at TIMESTAMPTZ NOT NULL,
    finished_at TIMESTAMPTZ,
    failed_at  TIMESTAMPTZ
);

CREATE INDEX task_export_leases_task_idx ON task_export_leases (task_id);

-- D6: which task refers to which blob. `NO ACTION`, not `CASCADE`: the reference of another task
-- must never vanish silently when a blob is deleted.
CREATE TABLE blob_refs (
    task_id UUID NOT NULL REFERENCES tasks(id),
    sha256  TEXT NOT NULL REFERENCES blobs(sha256) ON DELETE NO ACTION,
    PRIMARY KEY (task_id, sha256)
);

-- The purge checks whether any task still refers to a blob.
CREATE INDEX blob_refs_sha256_idx ON blob_refs (sha256);

-- D6: the backfill of `blob_refs`. Lax mode skips the many payloads without a `sha256` member
-- instead of raising an error; only hashes with a blob row are inserted, the rest is counted in
-- a notice.
DO $$
DECLARE
    skipped BIGINT;
BEGIN
    CREATE TEMPORARY TABLE blob_ref_backfill ON COMMIT DROP AS
    SELECT i.task_id, h.value #>> '{}' AS sha256
    FROM transcript_items i,
         LATERAL jsonb_path_query(i.payload, 'lax $.**.sha256 ? (@.type() == "string")') AS h(value)
    UNION
    SELECT r.task_id, h.value #>> '{}' AS sha256
    FROM tool_calls tc
    JOIN runs r ON r.id = tc.run_id,
         LATERAL jsonb_path_query(tc.result, 'lax $.**.sha256 ? (@.type() == "string")') AS h(value);

    SELECT count(*) INTO skipped
    FROM blob_ref_backfill ref
    WHERE NOT EXISTS (SELECT 1 FROM blobs b WHERE b.sha256 = ref.sha256);

    INSERT INTO blob_refs (task_id, sha256)
    SELECT DISTINCT ref.task_id, ref.sha256
    FROM blob_ref_backfill ref
    JOIN blobs b ON b.sha256 = ref.sha256
    ON CONFLICT DO NOTHING;

    IF skipped > 0 THEN
        RAISE NOTICE 'blob_refs backfill: % hashes without a blob row were skipped', skipped;
    END IF;
END;
$$;
