-- Every answer a provider returned is counted, whether or not it became a
-- turn of its run.
--
-- A model's answer can come back to a run that moved on while the request
-- was out: cancelled, finished, or taken over by another worker that asked
-- again. No turn is made of it, but the provider answered and counted it, so
-- its tokens are kept on its attempt (the `record_answer` transition) and in
-- the run's totals, and the timeline says so (`model.answered`).
--
-- - `run_model_attempts` held tokens only on an `answered` attempt. It is
--   rebuilt so that an attempt that isn't `answered` (its answer never
--   became a turn) may hold them too. An `unanswered` one never does: the
--   provider gave no answer.
-- - `run_transitions` takes the `record_answer` operation.
-- - `run_events` takes `model.answered`.
-- - Stored events that carry a run's usage read as the contract's
--   `RunUsage` does now: `run.completed` gains the two attempt counts, and
--   `run.failed` and `run.cancelled` gain their run's usage.
--
-- No table references the three rebuilt here, so dropping the old ones
-- cascades into nothing, and foreign keys stay on.

CREATE TABLE run_model_attempts_next (
    id UUID NOT NULL PRIMARY KEY CHECK (typeof(id) = 'blob' AND length(id) = 16),
    organization_id UUID NOT NULL,
    workspace_id UUID NOT NULL,
    run_id UUID NOT NULL,
    turn INTEGER NOT NULL CHECK (turn >= 0),
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    state TEXT NOT NULL CHECK (state IN ('prepared', 'answered', 'abandoned', 'unanswered')),
    request_digest TEXT NOT NULL CHECK (length(request_digest) = 71 AND request_digest GLOB 'sha256:*'),
    offer TEXT NOT NULL CHECK (json_valid(offer) AND json_type(offer) = 'array'),
    -- What the provider counted for the attempt's answer: all four, or none.
    -- An attempt answered before the cache counts were kept has the first
    -- two only.
    input_tokens INTEGER CHECK (input_tokens IS NULL OR input_tokens >= 0),
    output_tokens INTEGER CHECK (output_tokens IS NULL OR output_tokens >= 0),
    cache_read_input_tokens INTEGER CHECK (cache_read_input_tokens IS NULL OR cache_read_input_tokens >= 0),
    cache_write_input_tokens INTEGER CHECK (cache_write_input_tokens IS NULL OR cache_write_input_tokens >= 0),
    key_version INTEGER CHECK (key_version IS NULL OR key_version >= 1),
    timed_out INTEGER NOT NULL DEFAULT 0 CHECK (timed_out IN (0, 1) AND (timed_out = 0 OR state = 'unanswered')),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK ((input_tokens IS NULL) = (output_tokens IS NULL)),
    CHECK ((cache_read_input_tokens IS NULL) = (cache_write_input_tokens IS NULL)),
    CHECK (cache_read_input_tokens IS NULL
        OR (input_tokens IS NOT NULL AND cache_read_input_tokens + cache_write_input_tokens <= input_tokens)),
    -- An answer that became a turn always has its tokens; a request the
    -- provider didn't answer never does.
    CHECK (state != 'answered' OR input_tokens IS NOT NULL),
    CHECK (state != 'unanswered' OR input_tokens IS NULL),
    FOREIGN KEY (organization_id, workspace_id) REFERENCES workspaces (organization_id, id) ON DELETE CASCADE,
    FOREIGN KEY (organization_id, workspace_id, run_id)
        REFERENCES runs (organization_id, workspace_id, id) ON DELETE CASCADE,
    UNIQUE (organization_id, workspace_id, run_id, turn, attempt)
);

INSERT INTO run_model_attempts_next (
    id, organization_id, workspace_id, run_id, turn, attempt, state, request_digest, offer, input_tokens,
    output_tokens, cache_read_input_tokens, cache_write_input_tokens, key_version, timed_out, created_at, updated_at
)
SELECT
    id, organization_id, workspace_id, run_id, turn, attempt, state, request_digest, offer, input_tokens,
    output_tokens, cache_read_input_tokens, cache_write_input_tokens, key_version, timed_out, created_at, updated_at
FROM run_model_attempts;

DROP TABLE run_model_attempts;
ALTER TABLE run_model_attempts_next RENAME TO run_model_attempts;

-- At most one model attempt of a turn is prepared at a time.
CREATE UNIQUE INDEX run_model_attempts_one_prepared ON run_model_attempts (organization_id, workspace_id, run_id, turn)
    WHERE state = 'prepared';

CREATE TABLE run_transitions_next (
    id UUID NOT NULL PRIMARY KEY CHECK (typeof(id) = 'blob' AND length(id) = 16),
    organization_id UUID NOT NULL,
    workspace_id UUID NOT NULL,
    run_id UUID NOT NULL,
    transition_id BLOB NOT NULL CHECK (typeof(transition_id) = 'blob' AND length(transition_id) = 16),
    from_revision INTEGER NOT NULL CHECK (from_revision >= 0),
    to_revision INTEGER NOT NULL CHECK (to_revision = from_revision + 1),
    operation TEXT NOT NULL CHECK (operation IN (
        'admit', 'claim', 'prepare_model', 'commit_turn', 'record_answer', 'park', 'resolve_approval',
        'refuse_waiting', 'authorize_call', 'record_outcome', 'settle_unknown', 'cancel', 'yield', 'finish',
        'fail_abandoned'
    )),
    request_digest TEXT NOT NULL CHECK (length(request_digest) = 71 AND request_digest GLOB 'sha256:*'),
    status TEXT NOT NULL
        CHECK (status IN ('queued', 'running', 'waiting_for_approval', 'completed', 'failed', 'cancelled')),
    continuation TEXT NOT NULL CHECK (json_valid(continuation) AND json_type(continuation) = 'object'),
    lease_until INTEGER,
    first_sequence INTEGER NOT NULL CHECK (first_sequence >= 1),
    event_count INTEGER NOT NULL CHECK (event_count >= 0),
    committed_at INTEGER NOT NULL,
    FOREIGN KEY (organization_id, workspace_id) REFERENCES workspaces (organization_id, id) ON DELETE CASCADE,
    FOREIGN KEY (organization_id, workspace_id, run_id)
        REFERENCES runs (organization_id, workspace_id, id) ON DELETE CASCADE,
    UNIQUE (organization_id, workspace_id, run_id, transition_id),
    UNIQUE (organization_id, workspace_id, run_id, from_revision)
);

INSERT INTO run_transitions_next (
    id, organization_id, workspace_id, run_id, transition_id, from_revision, to_revision, operation,
    request_digest, status, continuation, lease_until, first_sequence, event_count, committed_at
)
SELECT
    id, organization_id, workspace_id, run_id, transition_id, from_revision, to_revision, operation,
    request_digest, status, continuation, lease_until, first_sequence, event_count, committed_at
FROM run_transitions;

DROP TABLE run_transitions;
ALTER TABLE run_transitions_next RENAME TO run_transitions;

CREATE TABLE run_events_next (
    id UUID NOT NULL PRIMARY KEY CHECK (typeof(id) = 'blob' AND length(id) = 16),
    organization_id UUID NOT NULL,
    workspace_id UUID NOT NULL,
    run_id UUID NOT NULL,
    sequence INTEGER NOT NULL CHECK (sequence >= 1),
    type TEXT NOT NULL CHECK (type IN (
        'run.queued', 'run.started', 'model.answered', 'message.assistant', 'channel_messages.received',
        'tool_call.started', 'tool_call.completed', 'tool_call.failed', 'approval.requested', 'approval.resolved',
        'run.stayed_silent', 'run.completed', 'run.failed', 'run.cancelled'
    )),
    data TEXT NOT NULL CHECK (json_valid(data) AND json_type(data) = 'object'),
    created_at INTEGER NOT NULL,
    FOREIGN KEY (organization_id, workspace_id) REFERENCES workspaces (organization_id, id) ON DELETE CASCADE,
    FOREIGN KEY (organization_id, workspace_id, run_id)
        REFERENCES runs (organization_id, workspace_id, id) ON DELETE CASCADE,
    UNIQUE (organization_id, workspace_id, run_id, sequence)
);

INSERT INTO run_events_next (id, organization_id, workspace_id, run_id, sequence, type, data, created_at)
SELECT id, organization_id, workspace_id, run_id, sequence, type, data, created_at FROM run_events;

DROP TABLE run_events;
ALTER TABLE run_events_next RENAME TO run_events;

-- A `run.completed` event's usage gains the two attempt counts, as its
-- run's attempts stand: every one of a completed run is settled.
UPDATE run_events
SET data = json_insert(
    data,
    '$.usage.model_attempts', (
        SELECT count(*) FROM run_model_attempts a
        WHERE a.organization_id = run_events.organization_id AND a.workspace_id = run_events.workspace_id
            AND a.run_id = run_events.run_id
    ),
    '$.usage.attempts_without_usage', (
        SELECT count(*) FROM run_model_attempts a
        WHERE a.organization_id = run_events.organization_id AND a.workspace_id = run_events.workspace_id
            AND a.run_id = run_events.run_id AND a.input_tokens IS NULL
            AND (a.state = 'abandoned' OR a.timed_out = 1)
    )
)
WHERE type = 'run.completed' AND json_type(data, '$.usage') = 'object';

-- A `run.failed` or `run.cancelled` event gains its run's usage, as the run
-- holds it.
UPDATE run_events
SET data = json_set(data, '$.usage', json((
    SELECT json_object(
        'input_tokens', r.input_tokens,
        'output_tokens', r.output_tokens,
        'cache_read_input_tokens', r.cache_read_input_tokens,
        'cache_write_input_tokens', r.cache_write_input_tokens,
        'tool_calls', r.tool_calls,
        'model_attempts', (
            SELECT count(*) FROM run_model_attempts a
            WHERE a.organization_id = r.organization_id AND a.workspace_id = r.workspace_id AND a.run_id = r.id
        ),
        'attempts_without_usage', (
            SELECT count(*) FROM run_model_attempts a
            WHERE a.organization_id = r.organization_id AND a.workspace_id = r.workspace_id AND a.run_id = r.id
                AND a.input_tokens IS NULL AND (a.state = 'abandoned' OR a.timed_out = 1)
        )
    )
    FROM runs r
    WHERE r.organization_id = run_events.organization_id AND r.workspace_id = run_events.workspace_id
        AND r.id = run_events.run_id
)))
WHERE type IN ('run.failed', 'run.cancelled') AND json_type(data, '$.usage') IS NULL;

-- Run bodies saved for idempotent retries gain the two counts too, as none,
-- so what was saved before reads as the contract's `RunUsage`.
UPDATE idempotency_keys
SET body = CAST(json_insert(
    CAST(body AS TEXT), '$.data.usage.model_attempts', 0, '$.data.usage.attempts_without_usage', 0
) AS BLOB)
WHERE CASE WHEN json_valid(CAST(body AS TEXT))
    THEN json_type(CAST(body AS TEXT), '$.data.usage.tool_calls') IS NOT NULL
    ELSE 0 END;

UPDATE user_idempotency_keys
SET body = CAST(json_insert(
    CAST(body AS TEXT), '$.data.usage.model_attempts', 0, '$.data.usage.attempts_without_usage', 0
) AS BLOB)
WHERE CASE WHEN json_valid(CAST(body AS TEXT))
    THEN json_type(CAST(body AS TEXT), '$.data.usage.tool_calls') IS NOT NULL
    ELSE 0 END;
