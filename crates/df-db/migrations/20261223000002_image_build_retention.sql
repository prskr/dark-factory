-- Build retention (change `image-build-retention`, design D2): when build retention deleted a
-- build's log and its image, and the registry's refusal of an image delete (D5 `Refused`; set
-- once, never retried). Existing builds start with all three null, so the first scan after the
-- upgrade deletes what is already due.

ALTER TABLE image_builds
    ADD COLUMN log_deleted_at     TIMESTAMPTZ,
    ADD COLUMN image_deleted_at   TIMESTAMPTZ,
    ADD COLUMN image_delete_error TEXT;

-- The due rule of build retention (design D1) in one place, shared by the due-builds query and
-- the in-use check of an image: a build is due when it is finished (`states` is the terminal
-- state list), finished at least `retention_seconds` ago, and is neither the project's latest
-- succeeded build nor its latest finished build (by number). A NULL `retention_seconds` (a value
-- the interval cannot represent) means no build is due.
CREATE FUNCTION build_retention_due(
    build UUID, states TEXT[], at TIMESTAMPTZ, retention_seconds BIGINT
) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT b.state = ANY(states)
       AND retention_seconds IS NOT NULL
       AND b.finished_at < at - retention_seconds * interval '1 second'
       AND b.id IS DISTINCT FROM (
           SELECT s.id FROM image_builds s
           WHERE s.project_id = b.project_id AND s.state = 'succeeded'
           ORDER BY s.number DESC LIMIT 1)
       AND b.id IS DISTINCT FROM (
           SELECT f.id FROM image_builds f
           WHERE f.project_id = b.project_id AND f.state = ANY(states)
           ORDER BY f.number DESC LIMIT 1)
    FROM image_builds b
    WHERE b.id = build
$$;
