-- Transcript items (ADR-0079, change `transcript-items`): the transcript is stored as one row
-- per user message, agent message, thought, tool call (updates merged), plan, notice, turn
-- marker and activity, instead of one row per runtime event. `transcript_events` and
-- `transcript_messages` are folded into the new table and dropped.
--
-- Old replicas still ingest while this migration runs. Without the lock below one of them could
-- commit and acknowledge events after the fold read the table and before the drop, and they
-- would be lost for good. With it, old writers wait and then fail after the drop; the runtime
-- gets no acknowledgement and replays the events to a new replica.
LOCK TABLE transcript_events, transcript_messages IN ACCESS EXCLUSIVE MODE;

CREATE SEQUENCE transcript_item_revisions;

CREATE TABLE transcript_items (
    id             BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    task_id        UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    run_id         UUID NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    -- A new value from `transcript_item_revisions` on every insert and update: the cursor of the
    -- live transcript (ADR-0042).
    revision       BIGINT NOT NULL,
    -- The revision of the insert: a page that reconnects with revision R appends the items with
    -- `created_revision > R` and morphs the other changed ones.
    created_revision BIGINT NOT NULL DEFAULT 0,
    kind         TEXT NOT NULL CHECK (kind IN ('user_message', 'agent_message', 'thought',
                       'tool_call', 'plan', 'notice', 'turn_started', 'turn_ended',
                       'forge_activity', 'factory_activity')),
    state          TEXT NOT NULL CHECK (state IN ('streaming', 'complete', 'interrupted')),
    turn_id        TEXT NOT NULL DEFAULT '',
    -- Runtime items: `seq` of the first and of the last event folded in. Control-plane items: null.
    first_seq      BIGINT,
    last_seq       BIGINT,
    -- Control-plane items (ADR-0046, ADR-0057): `push:<id>`, `artifact:<call_id>`, ...
    source_key     TEXT,
    schema_version INTEGER NOT NULL,
    occurred_at    TIMESTAMPTZ NOT NULL,
    updated_at     TIMESTAMPTZ NOT NULL,
    -- Canonical JSON of `transcript.v1.Item`.
    payload        JSONB COMPRESSION lz4 NOT NULL,
    -- Searchable text: the visible text of a user message, the text of an agent message.
    text           TEXT,
    -- At most the first 32,768 characters are indexed: PostgreSQL rejects a `tsvector` over 1 MB.
    search         tsvector GENERATED ALWAYS AS (to_tsvector('english', left(coalesce(text, ''), 32768))) STORED,
    CONSTRAINT transcript_items_origin CHECK (num_nonnulls(first_seq, source_key) = 1),
    CONSTRAINT transcript_items_run_seq UNIQUE (run_id, first_seq),
    CONSTRAINT transcript_items_run_source UNIQUE (run_id, source_key)
);

CREATE INDEX transcript_items_task_revision_idx ON transcript_items (task_id, revision);
CREATE INDEX transcript_items_task_id_idx ON transcript_items (task_id, id);
CREATE INDEX transcript_items_search_idx ON transcript_items USING GIN (search);
-- The lookup of a tool call by its update.
CREATE INDEX transcript_items_tool_call_idx
    ON transcript_items (run_id, turn_id, (payload #>> '{toolCall,toolCallId}'))
    WHERE kind = 'tool_call';

-- Fold of the stored events: per run in `seq` order (control-plane events by `id`). Chunks join
-- while kind and `message_id` stay the same between consecutive events of the run; consecutive
-- text blocks of one message merge; a tool call and its updates merge field by field (a set
-- field replaces, `content` and `locations` replace as a whole); the last plan of a turn wins.
-- Every migrated item is `complete`, except the open message and the tool calls without a final
-- status: `interrupted` in a run that has ended, `streaming` in one that has not.
INSERT INTO transcript_items
    (task_id, run_id, revision, created_revision, kind, state, turn_id, first_seq, last_seq,
     source_key, schema_version, occurred_at, updated_at, payload, text)
SELECT task_id, run_id, row_number() OVER (ORDER BY first_event_id),
       row_number() OVER (ORDER BY first_event_id), kind, state, turn_id,
       first_seq, last_seq, source_key, schema_version, occurred_at, updated_at, payload, text
FROM (
    WITH ev AS (
        SELECT e.id, e.task_id, e.run_id, e.seq, e.source_key, e.schema_version, e.occurred_at,
               e.kind, e.payload,
               COALESCE(e.payload ->> 'turnId', '') AS turn_id,
               (r.state IN ('succeeded', 'failed', 'cancelled')) AS run_ended
        FROM transcript_events e
        JOIN runs r ON r.id = e.run_id
    ),
    rt AS (
        SELECT ev.*,
               COALESCE(CASE kind
                   WHEN 'agent_message_chunk' THEN payload #>> '{agentMessageChunk,messageId}'
                   WHEN 'agent_thought_chunk' THEN payload #>> '{agentThoughtChunk,messageId}'
               END, '') AS message_id,
               max(seq) OVER (PARTITION BY run_id) AS run_last_seq
        FROM ev
        WHERE seq IS NOT NULL
    ),
    -- Turn ends that interrupt what is open (stop reason cancelled or error, design D7).
    cuts AS (
        SELECT run_id, seq
        FROM rt
        WHERE kind = 'turn_ended'
          AND payload #>> '{turnEnded,stopReason}'
              IN ('STOP_REASON_CANCELLED', 'STOP_REASON_ERROR')
    ),
    marked AS (
        SELECT rt.*,
               (kind IN ('agent_message_chunk', 'agent_thought_chunk')
                AND kind = lag(kind) OVER w
                AND message_id = lag(message_id) OVER w) AS continues
        FROM rt
        WINDOW w AS (PARTITION BY run_id ORDER BY seq)
    ),
    grouped AS (
        SELECT marked.*,
               sum((NOT COALESCE(continues, false))::int) OVER (PARTITION BY run_id ORDER BY seq)
                   AS grp
        FROM marked
    ),
    -- Messages and thoughts: one item per group of chunks.
    chunk_blocks AS (
        SELECT run_id, grp, seq,
               COALESCE(payload #> '{agentMessageChunk,content}',
                        payload #> '{agentThoughtChunk,content}') AS block
        FROM grouped
        WHERE kind IN ('agent_message_chunk', 'agent_thought_chunk')
    ),
    chunk_text_runs AS (
        SELECT run_id, grp, seq, block,
               (block ? 'text') AS is_text,
               COALESCE(lag(block ? 'text') OVER (PARTITION BY run_id, grp ORDER BY seq), false)
                   AS prev_is_text
        FROM chunk_blocks
        WHERE block IS NOT NULL
    ),
    chunk_islands AS (
        SELECT chunk_text_runs.*,
               sum(CASE WHEN is_text AND prev_is_text THEN 0 ELSE 1 END)
                   OVER (PARTITION BY run_id, grp ORDER BY seq) AS island
        FROM chunk_text_runs
    ),
    chunk_content AS (
        SELECT run_id, grp,
               jsonb_agg(
                   CASE WHEN is_text THEN joined ELSE block END ORDER BY first_block_seq
               ) AS content
        FROM (
            SELECT run_id, grp, island, is_text, min(seq) AS first_block_seq,
                   jsonb_build_object('text', jsonb_build_object(
                       'text', COALESCE(string_agg(block #>> '{text,text}', '' ORDER BY seq), ''))
                   ) AS joined,
                   (array_agg(block ORDER BY seq))[1] AS block
            FROM chunk_islands
            GROUP BY run_id, grp, island, is_text
        ) islands
        GROUP BY run_id, grp
    ),
    chunk_raw AS (
        SELECT min(g.id) AS first_event_id,
               (array_agg(g.task_id))[1] AS task_id,
               g.run_id,
               CASE (array_agg(g.kind))[1]
                   WHEN 'agent_message_chunk' THEN 'agent_message' ELSE 'thought'
               END AS kind,
               (array_agg(g.run_last_seq))[1] AS run_last_seq,
               (array_agg(g.run_ended))[1] AS run_ended,
               (array_agg(g.turn_id ORDER BY g.seq))[1] AS turn_id,
               min(g.seq) AS first_seq,
               max(g.seq) AS last_seq,
               NULL::text AS source_key,
               (array_agg(g.schema_version ORDER BY g.seq))[1] AS schema_version,
               min(g.occurred_at) AS occurred_at,
               max(g.occurred_at) AS updated_at,
               jsonb_build_object(
                   CASE (array_agg(g.kind))[1]
                       WHEN 'agent_message_chunk' THEN 'agentMessage' ELSE 'thought'
                   END,
                   jsonb_build_object(
                       'messageId', (array_agg(g.message_id))[1],
                       'content', COALESCE(c.content, '[]'::jsonb))
               ) AS payload,
               CASE WHEN (array_agg(g.kind))[1] = 'agent_message_chunk'
                    THEN NULLIF(string_agg(
                        COALESCE(g.payload #>> '{agentMessageChunk,content,text,text}', ''),
                        '' ORDER BY g.seq), '')
               END AS text
        FROM grouped g
        LEFT JOIN chunk_content c ON c.run_id = g.run_id AND c.grp = g.grp
        WHERE g.kind IN ('agent_message_chunk', 'agent_thought_chunk')
        GROUP BY g.run_id, g.grp, c.content
    ),
    -- A message or thought stays open until the next event of the run: that event completes it,
    -- or interrupts it if it is a turn end that interrupts.
    chunk_items AS (
        SELECT first_event_id, task_id, run_id, kind,
               CASE
                   WHEN last_seq <> run_last_seq THEN
                       CASE WHEN EXISTS (
                           SELECT 1 FROM cuts c
                           WHERE c.run_id = r.run_id
                             AND c.seq = (SELECT min(n.seq) FROM rt n
                                          WHERE n.run_id = r.run_id AND n.seq > r.last_seq)
                       ) THEN 'interrupted' ELSE 'complete' END
                   WHEN run_ended THEN 'interrupted'
                   ELSE 'streaming'
               END AS state,
               turn_id, first_seq, last_seq, source_key, schema_version, occurred_at, updated_at,
               payload, text
        FROM chunk_raw r
    ),
    -- Tool calls: a call and its updates.
    tc AS (
        SELECT rt.*,
               COALESCE(payload #>> '{toolCall,toolCallId}',
                        payload #>> '{toolCallUpdate,toolCallId}', '') AS tool_call_id,
               CASE kind WHEN 'tool_call' THEN payload -> 'toolCall'
                         ELSE payload -> 'toolCallUpdate' END AS body
        FROM rt
        WHERE kind IN ('tool_call', 'tool_call_update')
    ),
    tc_fields AS (
        SELECT tc.run_id, tc.turn_id, tc.tool_call_id, tc.seq, kv.key,
               CASE WHEN tc.kind = 'tool_call_update' AND kv.key IN ('content', 'locations')
                    THEN COALESCE(kv.value -> 'items', 'null'::jsonb)
                    ELSE kv.value
               END AS value
        FROM tc
        CROSS JOIN LATERAL jsonb_each(tc.body) kv
    ),
    tc_merged AS (
        SELECT run_id, turn_id, tool_call_id,
               jsonb_strip_nulls(jsonb_object_agg(key, value ORDER BY seq)) AS body
        FROM tc_fields
        GROUP BY run_id, turn_id, tool_call_id
    ),
    tc_items AS (
        SELECT min(tc.id) AS first_event_id,
               (array_agg(tc.task_id))[1] AS task_id,
               tc.run_id,
               'tool_call' AS kind,
               CASE
                   WHEN m.body ->> 'status'
                        IN ('TOOL_CALL_STATUS_COMPLETED', 'TOOL_CALL_STATUS_FAILED') THEN 'complete'
                   WHEN (array_agg(tc.run_ended))[1] THEN 'interrupted'
                   WHEN EXISTS (
                       SELECT 1 FROM cuts c WHERE c.run_id = tc.run_id AND c.seq > min(tc.seq)
                   ) THEN 'interrupted'
                   ELSE 'streaming'
               END AS state,
               tc.turn_id,
               min(tc.seq) AS first_seq,
               max(tc.seq) AS last_seq,
               NULL::text AS source_key,
               (array_agg(tc.schema_version ORDER BY tc.seq))[1] AS schema_version,
               min(tc.occurred_at) AS occurred_at,
               max(tc.occurred_at) AS updated_at,
               jsonb_build_object('toolCall', m.body) AS payload,
               NULL::text AS text
        FROM tc
        JOIN tc_merged m
          ON m.run_id = tc.run_id AND m.turn_id = tc.turn_id AND m.tool_call_id = tc.tool_call_id
        GROUP BY tc.run_id, tc.turn_id, tc.tool_call_id, m.body
    ),
    -- One plan per turn: the last one, at the place of the first.
    plan_items AS (
        SELECT min(id) AS first_event_id,
               (array_agg(task_id))[1] AS task_id,
               run_id,
               'plan' AS kind,
               'complete' AS state,
               turn_id,
               min(seq) AS first_seq,
               max(seq) AS last_seq,
               NULL::text AS source_key,
               (array_agg(schema_version ORDER BY seq))[1] AS schema_version,
               min(occurred_at) AS occurred_at,
               max(occurred_at) AS updated_at,
               jsonb_build_object('plan', (array_agg(payload -> 'plan' ORDER BY seq DESC))[1])
                   AS payload,
               NULL::text AS text
        FROM rt
        WHERE kind = 'plan'
        GROUP BY run_id, turn_id
    ),
    -- Items of one event.
    single_items AS (
        SELECT id AS first_event_id, task_id, run_id, kind, 'complete' AS state, turn_id,
               seq AS first_seq, seq AS last_seq, NULL::text AS source_key, schema_version,
               occurred_at, occurred_at AS updated_at,
               jsonb_build_object(
                   CASE kind
                       WHEN 'user_message' THEN 'userMessage'
                       WHEN 'notice' THEN 'notice'
                       WHEN 'turn_started' THEN 'turnStarted'
                       WHEN 'turn_ended' THEN 'turnEnded'
                   END,
                   -- Turn ends stored before the gateway measured usage carry `usage` and
                   -- `usageSource`, fields that no longer exist.
                   COALESCE(payload -> CASE kind
                       WHEN 'user_message' THEN 'userMessage'
                       WHEN 'notice' THEN 'notice'
                       WHEN 'turn_started' THEN 'turnStarted'
                       WHEN 'turn_ended' THEN 'turnEnded'
                   END, '{}'::jsonb) - 'usage' - 'usageSource') AS payload,
               CASE WHEN kind = 'user_message' THEN NULLIF((
                   SELECT string_agg(b.block #>> '{text,text}', E'\n' ORDER BY b.ord)
                   FROM jsonb_array_elements(payload #> '{userMessage,content}')
                        WITH ORDINALITY AS b(block, ord)
                   WHERE COALESCE((b.block ->> 'hidden')::boolean, false) = false), '')
               END AS text
        FROM rt
        WHERE kind IN ('user_message', 'notice', 'turn_started', 'turn_ended')
    ),
    control_items AS (
        SELECT id AS first_event_id, task_id, run_id, kind, 'complete' AS state, turn_id,
               NULL::bigint AS first_seq, NULL::bigint AS last_seq, source_key, schema_version,
               occurred_at, occurred_at AS updated_at,
               jsonb_build_object(
                   CASE kind WHEN 'forge_activity' THEN 'forgeActivity' ELSE 'factoryActivity' END,
                   COALESCE(payload -> CASE kind
                       WHEN 'forge_activity' THEN 'forgeActivity' ELSE 'factoryActivity' END,
                       '{}'::jsonb)) AS payload,
               NULL::text AS text
        FROM ev
        WHERE seq IS NULL AND kind IN ('forge_activity', 'factory_activity')
    )
    SELECT * FROM chunk_items
    UNION ALL SELECT * FROM tc_items
    UNION ALL SELECT * FROM plan_items
    UNION ALL SELECT * FROM single_items
    UNION ALL SELECT * FROM control_items
    ORDER BY first_event_id
) folded;

-- Revisions of new items continue after the migrated ones.
SELECT setval('transcript_item_revisions', max(revision)) FROM transcript_items
HAVING count(*) > 0;

-- The last activity of a chat: its creation, its latest transcript item or its latest message.
-- A SQL function body is not a tracked dependency: redefine it before the old table is dropped.
CREATE OR REPLACE FUNCTION task_last_activity(task_id UUID, created_at TIMESTAMPTZ) RETURNS TIMESTAMPTZ
    LANGUAGE sql STABLE AS $$
    SELECT GREATEST(created_at,
                    (SELECT max(i.updated_at) FROM transcript_items i WHERE i.task_id = $1),
                    (SELECT max(m.queued_at) FROM task_messages m WHERE m.task_id = $1))
$$;

DROP TABLE transcript_messages;
DROP TABLE transcript_events;
