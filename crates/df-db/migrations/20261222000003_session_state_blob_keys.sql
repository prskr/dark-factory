-- Session snapshots on the `BlobStore` seam (change `task-retention`, design D13), expand step:
-- the archive moves to `stored_blobs` under a `blob_key`. `data` stays, nullable, so replicas of
-- the previous release keep reading and writing during a rolling update; new writes set it to
-- NULL and reads use `blob_key` when set, else `data`. This migration deletes no data.
ALTER TABLE task_session_states
    ADD COLUMN blob_key TEXT,
    ALTER COLUMN data DROP NOT NULL;

-- The backfill: every existing archive gets a stored blob under a fresh key (the same scheme
-- `BlobKey::session_state` builds) and the row gets that key; `data` stays in place.
WITH keys AS (
    SELECT task_id,
           'tasks/' || task_id || '/session-state/' || gen_random_uuid() AS key
    FROM task_session_states
),
moved AS (
    INSERT INTO stored_blobs (key, size, data, created_at)
    SELECT k.key, s.size_bytes, s.data, s.updated_at
    FROM task_session_states s
    JOIN keys k ON k.task_id = s.task_id
)
UPDATE task_session_states s
SET blob_key = k.key
FROM keys k
WHERE k.task_id = s.task_id;
