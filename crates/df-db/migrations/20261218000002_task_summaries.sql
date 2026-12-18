-- The stored minion summary of a task (better-continuation-summary design D6): at most one per
-- task, updated by the job that a run end enqueues.
CREATE TABLE task_summaries (
    task_id        UUID PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    covers_through BIGINT NOT NULL,      -- highest transcript_items.id the text covers
    text           TEXT NOT NULL,
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
