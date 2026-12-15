-- Project image source and image builds (project-image-builds design D1, D8).

-- Where a project's project image comes from: an explicit reference (`image`), a build from the
-- repository (`build`) or the instance's default image (`default`). Existing projects keep their
-- image.
ALTER TABLE projects ADD COLUMN image_source TEXT NOT NULL DEFAULT 'image';
ALTER TABLE projects ALTER COLUMN image DROP NOT NULL;
ALTER TABLE projects
    ADD CONSTRAINT projects_image_source_check CHECK (image_source IN ('image', 'build', 'default')),
    ADD CONSTRAINT projects_image_check CHECK (image_source <> 'image' OR image IS NOT NULL);

-- The image a run was provisioned with; set once, reused when the run is provisioned again.
ALTER TABLE runs ADD COLUMN image TEXT;

CREATE TABLE image_builds (
    id               UUID PRIMARY KEY,
    project_id       UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    number           BIGINT NOT NULL,
    state            TEXT NOT NULL DEFAULT 'queued',
    -- Commit and branch the build reads; set when the build is prepared.
    commit_sha       TEXT,
    base_branch      TEXT,
    context_hash     TEXT,
    -- The tag the image is pushed under and the digest the pusher reported.
    image_ref        TEXT,
    digest           TEXT,
    failure_reason   TEXT,
    -- Display name of the board member who started the build.
    created_by       TEXT NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    started_at       TIMESTAMPTZ,
    -- Last sign of life of the worker that prepares the build.
    heartbeat_at     TIMESTAMPTZ,
    finished_at      TIMESTAMPTZ,
    -- Bytes of the oldest log output dropped to keep the last 10 MiB.
    log_dropped_bytes BIGINT NOT NULL DEFAULT 0,
    CONSTRAINT image_builds_project_number_unique UNIQUE (project_id, number),
    CONSTRAINT image_builds_number_check CHECK (number >= 1),
    CONSTRAINT image_builds_state_check CHECK (
        state IN ('queued', 'preparing', 'running', 'succeeded', 'failed', 'cancelled')
    )
);
CREATE INDEX image_builds_state_idx ON image_builds (project_id, state);

CREATE TABLE image_build_logs (
    id        BIGSERIAL PRIMARY KEY,
    build_id  UUID NOT NULL REFERENCES image_builds(id) ON DELETE CASCADE,
    -- `builder` or `pusher`.
    container TEXT NOT NULL,
    -- lz4: chunks are written every second while a build runs; lz4 compresses and decompresses
    -- faster than the default pglz at a similar ratio (TOAST compresses values over about 2 KB).
    chunk     TEXT COMPRESSION lz4 NOT NULL,
    CONSTRAINT image_build_logs_container_check CHECK (container IN ('builder', 'pusher'))
);
CREATE INDEX image_build_logs_build_idx ON image_build_logs (build_id, id);

-- `.dark-factory/**` is a default protected glob (design D8): stored policies get it first unless
-- they list it. Their mode stays as it is.
UPDATE project_push_policies
SET protected_globs = array_prepend('.dark-factory/**', protected_globs)
WHERE NOT ('.dark-factory/**' = ANY (protected_globs));
