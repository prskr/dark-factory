## Context

- **Requests** (`crates/df-db/src/requests.rs`, migration `20261028000001_agent_requests.sql`):
  - `agent_requests` has no addressee; `decided_by` is already a `Principal` JSONB.
  - `raise_in` merges identical pending requests through a unique partial index on `(task_id, kind, approval_type, fingerprint)`. A question's fingerprint is its normalized text.
  - `decide` locks the request and rejects a non-pending one (`AlreadyDecided`). `record_decision` stores the decision, writes the audit entry and queues the `request.decided` message.
  - `decision_message` names the decider only for a human principal.
  - `list_pending` and `pending_count` cover every pending request of the instance.
  - `close_pending_for_task` closes requests on complete, mark done and cancel. Failures leave them pending.
- **Tools** (`crates/df-agent-channel/src/tools.rs`): `ask_question` calls `raise_question` with the run's agent principal; `blocking` only sets `await_input_after_turn`.
- **Web** (`crates/df-web/src/requests.rs`): the inbox, the navigation badge and the task cards (`task_cards`). Every route requires the `board-member` role.
- **From `iter3-task-dependencies`**:
  - `tasks.parent_id`;
  - the task transitions ([ADR-0055](../../../docs/adr/0055-task-transitions-through-one-transition-function.md)): the pure `df_core::task_transition::transition(&TaskSnapshot, TaskEvent) -> Transition { status, effects }` and the applier `df_db::apply_task_event`, which locks the task and executes the effects in the caller's transaction. A Completion, Done, failure or cancellation wakes the parent through the `NotifyParent` effect;
  - the child-ended message, which quotes agent output under a line naming its source.
- **From `iter3-chats`**: `CHAT_TOOLS` and the dispatch check for chat runs; archive and unarchive as the `Archived` and `Unarchived` task events.
- **From `question-kinds`** (implemented first): a question has a kind (`single_choice`, `multi_choice`, `text`) with options; answers are a `QuestionAnswer` checked by `QuestionSpec::check` inside `decide`; the decision message carries a JSON block; `blocking` defaults to true.
- **Final task statuses**: `completed` (Done), `cancelled` and `failed`. `in_review` is a Completion and isn't final.

## Goals / Non-Goals

**Goals:**
- One addressee column and one place that readdresses, reusing `decide` for both human and agent answers.

**Non-Goals:**
- A notice event written by the control plane into the asking task's transcript. The question card on the timeline shows the readdress (D3). Rejected: a new transcript event type for one note.
- Closing requests when a task fails: rejected for this change. It applies to all request kinds and is unchanged.

## Decisions

### D1: Schema

The migration adds two columns to `agent_requests`:

- `addressee_task_id UUID NULL REFERENCES tasks(id)`, indexed where `state = 'pending'`.
- `readdressed_at TIMESTAMPTZ NULL`.

`CHECK` constraints:
- `kind = 'approval'` implies `addressee_task_id IS NULL`;
- `readdressed_at IS NOT NULL` implies `addressee_task_id IS NOT NULL`.

The request is **addressed to humans** when `addressee_task_id IS NULL OR readdressed_at IS NOT NULL`.

Readdressing sets `readdressed_at` and keeps `addressee_task_id`, so the card can name the parent that ended.

Alternative: set `addressee_task_id` to `NULL` on readdress (decided in the grilling). Rejected: the card would lose the parent, and a second column would be needed for it anyway.

Merging is unchanged. The unique index and the fingerprint ignore the addressee, so a duplicate returns the existing request with its addressee. The tool result names that addressee.

### D2: Raising

`raise_question` gains `to: Addressee { Parent, Human }`. In the transaction:

1. **Resolve the addressee:**
   - `Human` → `NULL`.
   - `Parent` → load the asking task's `parent_id`. No parent returns `RequestError::NoParent`, which the tool maps to an error result.
   - Lock the parent row (`FOR SHARE`). If it is `completed`, `cancelled` or `failed`, or is a chat with `archived_at IS NOT NULL`, store `NULL`, and the result says the parent has ended.
2. **Insert or merge** with `raise_in`, as today.
3. **Queue the message:** only for a new row addressed to a parent, queue the `question.asked` message on the parent with `queue_message_tx`.

The `FOR SHARE` lock conflicts with the row lock that `apply_task_event` takes on the parent for its own Done, failure, cancellation or archiving, as in the release race of `iter3-task-dependencies` (D3). Either the question commits first and is readdressed by the event, or the event commits first and the question sees the final status. No question is left addressed to an ended parent.

The tool default for `to` is resolved in the handler: `parent` when the run's task has a `parent_id`, otherwise `human`.

### D3: Readdressing

`df_db::requests::readdress_to_humans_tx(tx, parent_id)` runs this update and publishes `RequestChanged` after commit for each returned row:

```sql
UPDATE agent_requests SET readdressed_at = now()
WHERE addressee_task_id = $1 AND state = 'pending' AND readdressed_at IS NULL
RETURNING id, task_id
```

It writes the audit entry `request.readdress` with the system principal for each row.

It is the executor of a new effect `ReaddressQuestions`. `transition` emits it in two cases:

- **The task becomes final**: any transition whose resulting status is `completed`, `cancelled` or `failed`, and whose previous status wasn't. This covers mark done, a merged PR, cancel (each task of a subtree too), a failed run and exhausted resumes. Not a Completion (`in_review`).
- **`Archived`**, after its checks. A pending question addressed to the chat doesn't block archiving; the `Archived` arm only checks the chat's own requests.

`Unarchived` emits no `ReaddressQuestions`.

Because the effect hangs on the resulting status and not on the caller, a new path that ends a task readdresses questions without another call site.

### D4: The `question.asked` message

The author is `System { reason: "question.asked" }`, with one visible text block in the format of the child-ended message:

```
DF-21 "Implement login" asks you a question (request 3f2a…). It is waiting for your answer.
Kind: single_choice, Other allowed. Options (id: label):
- yes: Yes, keep it
- no: No, remove it
Answer with answer_question (selected: option ids, other: your own text).

Question from the agent of DF-21:
> Keep the old API?
```

The kind line follows `question-kinds`: `single_choice` or `multi_choice` with one option per line as `- id: label` (labels on one line, as `question-kinds` requires) and, for multiple choice, the hint of `QuestionSpec::limit_hint` ("Choose 1 to 3"); `text` reads "Kind: text. Answer with answer_question (text: Markdown)." With `blocking: false` the second sentence reads "It continues meanwhile." The quoted text, labels and descriptions are untrusted, as is any agent output.

### D5: Answering

- **`answer_question` handler:**
  1. Loads the request.
  2. Returns `NotAddressed` early unless `addressee_task_id` equals the run's task and `readdressed_at IS NULL` (a fast path for a clear error; the binding check is step 4).
  3. Builds a `QuestionAnswer` (`question-kinds` D2) by the stored kind: from `selected` and `other` for a choice question (`other` present means Other was chosen; `_other` is not used in the tool), from `text` for a text question. Empty fields of the other kind (`null`, `[]`, `""`) are ignored, as for `ask_question` (`question-kinds` Q8); a non-empty one is rejected with "This answer does not fit the question.".
  4. Calls `decide` with the run's agent principal, `roles = []`, `Decision::Answer(answer)` and `addressee: Some(run's task id)`. After `decide` locks the request row (`FOR UPDATE`), it checks `state = 'pending'` and, when `addressee` is given, `addressee_task_id = addressee AND readdressed_at IS NULL`; otherwise it returns `NotAddressed` and stores nothing. Then it runs `QuestionSpec::check`, as for a human. Readdressing updates the same row (D3), so it either commits before the lock (the check fails) or waits for the decision (the question is no longer pending and the update skips it). A readdressed question can't be answered by the parent that ended. Human callers pass `addressee: None`.
  5. Maps the errors:
     - `AlreadyDecided`: the result names the decider, or the close reason, from the stored row.
     - `InvalidAnswer`: the result names the field and the message of `check` ("Choose one option.").
     - `NotFound`, `NotAddressed`: say so.
- **`decide`** stays the single path, called with the agent principal. The addressee check runs under its row lock for agent callers only, since the web routes already allow any board member to answer any question (Q4).
- **`decision_message`** names every principal: humans by display name, agents as `<task key> (<persona name>)`. The persona name is the principal's `display_name`; the task key is looked up by `task_id`.
- **Audit:** `request.answer` with the agent principal as actor.

### D6: Chats

`answer_question` is added to `CHAT_TOOLS`. `ask_question` is there already (`question-kinds` D9); a chat has no parent task, so its `to` defaults to `human` and `to: parent` is an error.

`answer_question` goes into `contract/mcp/factory-tools.v2.json` (tool set v2 allows additions), next to `ask_question`'s new `to` property (`enum: ["parent","human"]`, optional). Its input: `request_id` (required), `selected` (array of option ids, at most 10), `other` (string, at most 1,000 characters) and `text` (string, at most 4,000 characters), all optional in the schema; which ones apply depends on the question's kind and is checked by `QuestionSpec::check`.

### D7: Web

- **Inbox and badge:** `list_pending` and `pending_count` filter on "addressed to humans" (D1). `list_pending` also returns the key of the ended parent for readdressed rows; the inbox card shows "Asked humans, parent DF-20 ended".
- **Task cards** (`task_cards`):
  - The question card's meta line shows "Asked DF-20 (ceo)" for a question to a parent, "Asked humans" for one to humans, and "Asked humans, parent DF-20 ended" for a readdressed one (`design-boards.md`).
  - The answer actions stay for every pending question.
  - The decider renders agents as task key and persona.
- **Links:** the parent's key links to its task page, or to the chat page for a chat (helper from `iter3-chats`).

### D8: Fake agent and e2e

- **Fake ACP agent:** script steps for `ask_question` with `to` and for `answer_question`. The answer's `request_id` comes from the `question.asked` message, matched by a pattern.
- **e2e `parent_questions`:**
  1. A chat creates a subtask. The subtask asks its parent a blocking question and ends its turn.
  2. The chat run wakes and answers.
  3. The subtask resumes, and its transcript contains the answer.
  4. Second case: the subtask asks its parent, and the board member archives the chat. The inbox lists the question with "parent ended", and the board member answers from the subtask page.

## Risks / Trade-offs

- [The parent never answers] → The question stays pending on the child's page, where a board member can answer it. A blocked child ends its run after the keep-alive window as today. No reminder; add one if parents forget questions in practice.
- [Prompt injection through question text into the parent] → Quoted and attributed like the child-ended summary. The parent can only act on its own task and children.
- [A parent and a human answer at the same time] → `decide` locks the row and the second caller gets "already answered".
- [Stale `question.asked` message after a readdress, on unarchive or on a later run] → `answer_question` reports the state.
- [A blocking question holds a run slot while the parent's run starts] → The keep-alive window bounds it, so there is no deadlock with `runs.maxConcurrent`. Chats use their own slots.

## Migration Plan

- One forward migration adding the columns, the checks and the index. Existing requests keep `NULL`, which means addressed to humans, so the inbox is unchanged. `.sqlx/` is regenerated.
- The contract change is additive. Rollback means reverting the release. Questions addressed to a parent would then show in the inbox again, since the old code ignores the column.
