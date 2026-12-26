-- The rule "a subtask on its parent's branch waits for the parent's turn" (`run-orchestration`,
-- "Subtasks on the parent's branch wait for the parent's turn"; design D9): one function answers
-- for `due_tasks` and `claim_held_back_messages` whether the parent of a task is its base task
-- and is at work. The parent is at work while its run is `pending`, `provisioning`, `connecting`,
-- `preparing`, `running` or `finalizing` (a turn is open or about to start, or the last push runs),
-- or `awaiting_input` with an undelivered message of its own (the next turn is about to start).
-- `awaiting_input` without one, any other state and no run at all mean no turn is open.
--
-- The run-state list below is a known copy of the Rust set `RunState` (`df-core`): a state added
-- there needs a decision here, and the sweep of `RunState::ALL` in
-- `runs::tests::parent_turn::the_run_state_of_the_parent_decides_whether_the_subtask_waits`
-- fails until the list and its match decide it.

CREATE FUNCTION parent_at_work(task UUID) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT EXISTS (
        SELECT 1 FROM tasks t
        JOIN tasks p ON p.id = t.parent_id AND p.id = t.base_task_id
        JOIN runs r ON r.task_id = p.id
        WHERE t.id = task
          AND (r.state = ANY (ARRAY[
                  'pending', 'provisioning', 'connecting', 'preparing', 'running', 'finalizing'
              ])
               OR (r.state = 'awaiting_input' AND EXISTS (
                   SELECT 1 FROM task_messages m
                   WHERE m.task_id = p.id AND m.undelivered
               )))
    )
$$;

-- Whether a message is from the agent of the task's parent task (`author->>'task_id'` names the
-- parent task): such a message waits for the parent's turn (`run-orchestration`, "Messages of
-- the parent's agent wait in an open run"). Shared by `due_tasks` and
-- `claim_held_back_messages`, as `parent_at_work` is.

CREATE FUNCTION parent_agent_message(author JSONB, task UUID) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT author->>'kind' = 'agent'
       AND author->>'task_id' = (SELECT parent_id::text FROM tasks WHERE id = task)
$$;
