-- Run state `awaiting_job` (change `run-job-tool`, design D4): the turn ended and a job is
-- pending. No partial index changes: the only one that lists run states names the terminal ones.
ALTER TABLE runs DROP CONSTRAINT runs_state_check;
ALTER TABLE runs ADD CONSTRAINT runs_state_check CHECK (
    state IN (
        'pending',
        'provisioning',
        'connecting',
        'preparing',
        'running',
        'awaiting_input',
        'awaiting_job',
        'finalizing',
        'succeeded',
        'failed',
        'cancelled'
    )
);
-- Like `awaiting_input`, `awaiting_job` has no open turn: the parent is at work only with an
-- undelivered message of its own. Otherwise a long job of the parent would hold back its
-- subtasks.
CREATE OR REPLACE FUNCTION parent_at_work(task UUID) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT EXISTS (
        SELECT 1 FROM tasks t
        JOIN tasks p ON p.id = t.parent_id AND p.id = t.base_task_id
        JOIN runs r ON r.task_id = p.id
        WHERE t.id = task
          AND (r.state = ANY (ARRAY[
                  'pending', 'provisioning', 'connecting', 'preparing', 'running', 'finalizing'
              ])
               OR (r.state IN ('awaiting_input', 'awaiting_job') AND EXISTS (
                   SELECT 1 FROM task_messages m
                   WHERE m.task_id = p.id AND m.undelivered
               )))
    )
$$;
