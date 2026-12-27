-- The stalls of a task in a row (change `wake-parent-on-stopped-subtask`, design D3): the count
-- goes up by one with each stall of the task, back to zero when the task waits for another
-- reason, completes, becomes done or is cancelled. The parent is told of a stall while the count
-- stays below the maximum (3); from the third stall on the task waits for a person. Tasks that
-- wait now keep their count of zero until a message arrives; no backfill.

ALTER TABLE tasks
    ADD COLUMN stalls_in_a_row INTEGER NOT NULL DEFAULT 0;
