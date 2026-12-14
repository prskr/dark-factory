-- Question addressee (iter3-parent-questions design D1): a question is addressed to the agent of
-- the asking task's parent, or to humans. A question to a parent whose task ended is readdressed
-- to humans in place; `addressee_task_id` stays so that the card can name the parent that ended.
-- Existing requests keep NULL, which means addressed to humans.

ALTER TABLE agent_requests
    ADD COLUMN addressee_task_id UUID REFERENCES tasks(id),
    ADD COLUMN readdressed_at TIMESTAMPTZ,
    -- The inbox and its count list the requests addressed to humans.
    ADD COLUMN addressed_to_humans BOOLEAN
        GENERATED ALWAYS AS (addressee_task_id IS NULL OR readdressed_at IS NOT NULL) STORED,
    ADD CONSTRAINT agent_requests_approval_to_humans_check
        CHECK (kind <> 'approval' OR addressee_task_id IS NULL),
    ADD CONSTRAINT agent_requests_readdressed_check
        CHECK (readdressed_at IS NULL OR addressee_task_id IS NOT NULL);

-- Readdressing a task's questions when it ends.
CREATE INDEX agent_requests_addressee_pending_idx
    ON agent_requests (addressee_task_id) WHERE state = 'pending';
