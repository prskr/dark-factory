-- The `BlobStore` seam (change `task-retention`, design D13): the table of its PostgreSQL
-- implementation `PgBlobStore`. Keys are validated relative paths, unique per write (`BlobKey`),
-- so a `put` never overwrites an object a committed metadata row references. The sweep of
-- unreferenced keys (D5 step 3) comes with the purge; this migration deletes no data.
CREATE TABLE stored_blobs (
    key        TEXT PRIMARY KEY,
    size       BIGINT NOT NULL,
    data       BYTEA NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
