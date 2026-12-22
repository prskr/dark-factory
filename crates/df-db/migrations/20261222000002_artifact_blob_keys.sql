-- Artifacts on the `BlobStore` seam (change `task-retention`, design D13), expand step: the
-- content moves to `stored_blobs` under a `blob_key`. The `content` column stays, nullable, so
-- replicas of the previous release keep reading and writing during a rolling update; new writes
-- set it to NULL and reads use `blob_key` when set, else `content`. Dropping `content` is the
-- contract step of a later release. This migration deletes no data.
ALTER TABLE task_artifacts
    ADD COLUMN blob_key TEXT,
    ALTER COLUMN content DROP NOT NULL;

-- The backfill: every existing content gets a stored blob under a fresh key (the same scheme
-- `BlobKey::artifact` builds) and the row gets that key; `content` stays in place.
WITH keys AS (
    SELECT task_id, name,
           'tasks/' || task_id || '/artifacts/' || name || '/' || gen_random_uuid() AS key
    FROM task_artifacts
),
moved AS (
    INSERT INTO stored_blobs (key, size, data, created_at)
    SELECT k.key, a.size, a.content, a.updated_at
    FROM task_artifacts a
    JOIN keys k ON k.task_id = a.task_id AND k.name = a.name
)
UPDATE task_artifacts a
SET blob_key = k.key
FROM keys k
WHERE k.task_id = a.task_id AND k.name = a.name;
