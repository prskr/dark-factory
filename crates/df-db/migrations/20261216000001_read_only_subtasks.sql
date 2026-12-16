-- Read-only subtasks (read-only-subtasks design D1): a task of kind `task` may have a read-only
-- workspace. It then has a base task and holds no branch. Every chat stays read-only.

ALTER TABLE tasks DROP CONSTRAINT tasks_read_only_workspace_check;
ALTER TABLE tasks
    ADD CONSTRAINT tasks_chat_is_read_only CHECK (kind <> 'chat' OR read_only_workspace),
    ADD CONSTRAINT tasks_read_only_has_base_task
        CHECK (kind = 'chat' OR NOT read_only_workspace OR base_task_id IS NOT NULL),
    ADD CONSTRAINT tasks_read_only_holds_no_branch CHECK (NOT read_only_workspace OR branch = '');
