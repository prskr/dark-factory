-- Routines (iter3-routines D1, `specs/routines/spec.md`): a persona and prompt in a project,
-- fired by a cron expression in a timezone.
--
-- `last_task_id` is the task the last firing created; after a skipped firing it stays the open
-- task that caused the skip, so the overlap check and the outcome column read the same column.
-- `next_fire_at` is NULL while the routine is disabled.
CREATE TABLE routines (
    id            UUID PRIMARY KEY,
    project_id    UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name          TEXT NOT NULL CHECK (name <> ''),
    persona_id    UUID NOT NULL REFERENCES personas(id),
    prompt        TEXT NOT NULL CHECK (prompt <> ''),
    schedule      TEXT NOT NULL,
    timezone      TEXT NOT NULL DEFAULT 'UTC',
    enabled       BOOLEAN NOT NULL DEFAULT TRUE,
    next_fire_at  TIMESTAMPTZ,
    last_fired_at TIMESTAMPTZ,
    last_outcome  TEXT CHECK (last_outcome IN ('created', 'skipped')),
    last_task_id  UUID REFERENCES tasks(id) ON DELETE SET NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (project_id, name)
);

CREATE INDEX routines_due ON routines (next_fire_at) WHERE enabled;
