-- Usage of the factory minion (factory-minion design D9): a record has either a run or the minion
-- as its caller. A minion record names its job and the project, task and persona the job belongs
-- to; a reference that is gone is cleared and the record stays.

ALTER TABLE model_usage
    ALTER COLUMN run_id DROP NOT NULL,
    ADD COLUMN caller_kind TEXT NOT NULL DEFAULT 'run' CHECK (caller_kind IN ('run', 'minion')),
    ADD COLUMN minion_job TEXT,
    ADD COLUMN project_id UUID REFERENCES projects(id) ON DELETE SET NULL,
    ADD COLUMN task_id UUID REFERENCES tasks(id) ON DELETE SET NULL,
    ADD COLUMN persona_id UUID REFERENCES personas(id) ON DELETE SET NULL,
    ADD CONSTRAINT model_usage_caller_check CHECK (
        (caller_kind = 'run' AND run_id IS NOT NULL AND minion_job IS NULL) OR
        (caller_kind = 'minion' AND run_id IS NULL AND minion_job IS NOT NULL));

CREATE INDEX model_usage_task_idx ON model_usage (task_id) WHERE caller_kind = 'minion';
