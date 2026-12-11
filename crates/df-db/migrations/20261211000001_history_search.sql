-- Full-text index over the text of a project's tasks and transcripts (iter6-agent-memory D9,
-- `specs/history-search/spec.md`). The text search configuration is `english` (Q7).
--
-- At most the first 32,768 characters of a text are indexed: PostgreSQL rejects a `tsvector` over
-- 1 MB, and an oversized text must never fail the transaction that stores it or this migration.
-- 32,768 characters are at most 128 KiB of UTF-8, which stays far below that limit. The stored
-- text stays complete.

ALTER TABLE tasks
    ADD COLUMN search tsvector GENERATED ALWAYS AS (
        to_tsvector('english', left(coalesce(title, '') || ' ' || coalesce(description, ''), 32768))
    ) STORED;

CREATE INDEX tasks_search_idx ON tasks USING GIN (search);

-- One row per whole message of a transcript: the visible text of a user message, or the chunks of
-- one agent message (same run and `message_id`) joined in order.
CREATE TABLE transcript_messages (
    id          BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    task_id     UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    run_id      UUID NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL CONSTRAINT transcript_messages_kind_check CHECK (kind IN ('user', 'agent')),
    -- The prompt id of a user message, the runtime's `message_id` of an agent message.
    message_key TEXT NOT NULL,
    -- The author as stored on the event (`Principal` JSON); null for agent text.
    author      JSONB,
    occurred_at TIMESTAMPTZ NOT NULL,
    text        TEXT NOT NULL,
    search      tsvector GENERATED ALWAYS AS (to_tsvector('english', left(text, 32768))) STORED,
    CONSTRAINT transcript_messages_key_unique UNIQUE (run_id, kind, message_key)
);

CREATE INDEX transcript_messages_search_idx ON transcript_messages USING GIN (search);
CREATE INDEX transcript_messages_task_idx ON transcript_messages (task_id);

-- Backfill of the transcripts stored before this migration, under the same rules: user messages
-- from their visible text blocks (hidden blocks, such as wake-up messages, give no row), agent
-- messages from their chunks in `seq` order.
INSERT INTO transcript_messages (task_id, run_id, kind, message_key, author, occurred_at, text)
SELECT e.task_id,
       e.run_id,
       'user',
       COALESCE(NULLIF(e.payload #>> '{userMessage,promptId}', ''), 'seq-' || e.seq::text),
       e.payload #> '{userMessage,author}',
       e.occurred_at,
       visible.text
FROM transcript_events e
CROSS JOIN LATERAL (
    SELECT string_agg(b.block #>> '{text,text}', E'\n' ORDER BY b.ord) AS text
    FROM jsonb_array_elements(e.payload #> '{userMessage,content}') WITH ORDINALITY AS b(block, ord)
    WHERE COALESCE((b.block ->> 'hidden')::boolean, false) = false
) visible
WHERE e.kind = 'user_message' AND visible.text IS NOT NULL AND visible.text <> ''
ORDER BY e.id
ON CONFLICT (run_id, kind, message_key) DO NOTHING;

INSERT INTO transcript_messages (task_id, run_id, kind, message_key, author, occurred_at, text)
SELECT task_id, run_id, 'agent', message_key, NULL, min(occurred_at), string_agg(chunk, '' ORDER BY seq)
FROM (
    SELECT task_id,
           run_id,
           seq,
           occurred_at,
           COALESCE(payload #>> '{agentMessageChunk,messageId}', '') AS message_key,
           COALESCE(payload #>> '{agentMessageChunk,content,text,text}', '') AS chunk
    FROM transcript_events
    WHERE kind = 'agent_message_chunk'
) chunks
GROUP BY task_id, run_id, message_key
HAVING bool_or(chunk <> '');
