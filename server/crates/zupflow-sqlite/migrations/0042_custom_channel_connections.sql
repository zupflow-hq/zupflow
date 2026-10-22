-- no-transaction
-- Custom chats: a second channel provider, `custom`, for a chat an
-- organization's own product runs. Its connections are registered through
-- the API for one agent, with no app: the agent is named on the connection
-- itself, and so is the delivery URL Zupflow posts the agent's messages to
-- (shown; the signing secret that goes with it is sealed with it in
-- `channel_connection_credentials`).
--
-- - `channel_connections` takes `custom`, with `agent_id` (named without a
--   reference, like an app's agent: a connection's history outlives its
--   agent, which deleting disconnects) and `delivery_url`. A Slack
--   connection has an app and neither; a custom one has both and no app.
--   One live custom connection per agent and team.
-- - `channel_tool_levels` takes `custom`: the organization levels its tools
--   apart from Slack's.
--
-- Changing checks means rebuilding the tables, and dropping a parent table
-- with foreign keys on would cascade into its children. So, as SQLite
-- documents for this, foreign keys are off while they're rebuilt in one
-- transaction, checked before it commits, and on again after.

PRAGMA foreign_keys = OFF;

BEGIN IMMEDIATE;

-- The organization's levels ----------------------------------------------------

CREATE TABLE channel_tool_levels_next (
    id UUID NOT NULL PRIMARY KEY CHECK (typeof(id) = 'blob' AND length(id) = 16),
    organization_id UUID NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    provider TEXT NOT NULL CHECK (provider IN ('slack', 'custom')),
    tool TEXT NOT NULL CHECK (length(tool) BETWEEN 1 AND 64),
    level TEXT NOT NULL CHECK (level IN ('allow', 'approve', 'deny')),
    updated_at INTEGER NOT NULL,
    updated_by_user_id UUID REFERENCES users (id) ON DELETE SET NULL,
    UNIQUE (organization_id, provider, tool)
);

INSERT INTO channel_tool_levels_next (id, organization_id, provider, tool, level, updated_at, updated_by_user_id)
SELECT id, organization_id, provider, tool, level, updated_at, updated_by_user_id FROM channel_tool_levels;

DROP TABLE channel_tool_levels;
ALTER TABLE channel_tool_levels_next RENAME TO channel_tool_levels;

-- Connections ------------------------------------------------------------------

CREATE TABLE channel_connections_next (
    id UUID NOT NULL PRIMARY KEY CHECK (typeof(id) = 'blob' AND length(id) = 16),
    organization_id UUID NOT NULL,
    workspace_id UUID NOT NULL,
    provider TEXT NOT NULL CHECK (provider IN ('slack', 'custom')),
    app_id UUID,
    -- A custom connection's agent, named without a reference.
    agent_id UUID CHECK (agent_id IS NULL OR (typeof(agent_id) = 'blob' AND length(agent_id) = 16)),
    -- Drawn from installation_short_ids, so a channel tool never shares a name with an app tool.
    short_id TEXT NOT NULL CHECK (length(short_id) = 6 AND short_id NOT GLOB '*[^a-z2-7]*'),
    label TEXT NOT NULL CHECK (length(label) BETWEEN 1 AND 40),
    handler TEXT NOT NULL CHECK (handler IN ('mention')),
    status TEXT NOT NULL CHECK (status IN ('connected', 'reconnect_required', 'disconnected')),
    team_id TEXT NOT NULL CHECK (length(team_id) BETWEEN 1 AND 100),
    team_name TEXT CHECK (length(team_name) BETWEEN 1 AND 300),
    enterprise_id TEXT CHECK (length(enterprise_id) BETWEEN 1 AND 100),
    identity_external_id TEXT NOT NULL CHECK (length(identity_external_id) BETWEEN 1 AND 100),
    handle TEXT NOT NULL CHECK (length(handle) BETWEEN 1 AND 100),
    granted_scopes TEXT NOT NULL CHECK (json_valid(granted_scopes) AND json_type(granted_scopes) = 'array'),
    credential_version INTEGER CHECK (credential_version >= 1),
    connected_at INTEGER,
    last_event_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    identity_bot_id TEXT CHECK (identity_bot_id IS NULL OR length(identity_bot_id) BETWEEN 1 AND 100),
    -- A custom connection's delivery URL, as registered.
    delivery_url TEXT CHECK (delivery_url IS NULL OR length(delivery_url) BETWEEN 1 AND 2000),
    CHECK (provider <> 'slack' OR (app_id IS NOT NULL AND agent_id IS NULL AND delivery_url IS NULL)),
    CHECK (provider <> 'custom' OR (app_id IS NULL AND agent_id IS NOT NULL AND delivery_url IS NOT NULL)),
    FOREIGN KEY (organization_id, workspace_id) REFERENCES workspaces (organization_id, id) ON DELETE CASCADE,
    FOREIGN KEY (organization_id, workspace_id, app_id) REFERENCES channel_apps (organization_id, workspace_id, id),
    FOREIGN KEY (organization_id, workspace_id, short_id)
        REFERENCES installation_short_ids (organization_id, workspace_id, short_id),
    UNIQUE (organization_id, workspace_id, id),
    UNIQUE (organization_id, workspace_id, short_id)
);

INSERT INTO channel_connections_next (id, organization_id, workspace_id, provider, app_id, agent_id, short_id, label,
    handler, status, team_id, team_name, enterprise_id, identity_external_id, handle, granted_scopes,
    credential_version, connected_at, last_event_at, created_at, updated_at, identity_bot_id, delivery_url)
SELECT id, organization_id, workspace_id, provider, app_id, NULL, short_id, label, handler, status, team_id,
       team_name, enterprise_id, identity_external_id, handle, granted_scopes, credential_version, connected_at,
       last_event_at, created_at, updated_at, identity_bot_id, NULL
FROM channel_connections;

DROP TABLE channel_connections;
ALTER TABLE channel_connections_next RENAME TO channel_connections;

-- An app is installed once at a time; a reinstall updates its live row.
CREATE UNIQUE INDEX channel_connections_one_live_per_app
    ON channel_connections (organization_id, workspace_id, app_id)
    WHERE status <> 'disconnected' AND app_id IS NOT NULL;
CREATE INDEX channel_connections_by_workspace ON channel_connections (organization_id, workspace_id, created_at, id);
-- One live custom connection per agent and team.
CREATE UNIQUE INDEX channel_connections_one_live_custom
    ON channel_connections (organization_id, workspace_id, agent_id, team_id)
    WHERE provider = 'custom' AND status <> 'disconnected';

-- Every reference still holds, or nothing commits: a row here fails its check.
CREATE TEMP TABLE migration_0042_check (violations INTEGER NOT NULL CHECK (violations = 0));
INSERT INTO migration_0042_check SELECT count(*) FROM pragma_foreign_key_check;
DROP TABLE migration_0042_check;

COMMIT;

PRAGMA foreign_keys = ON;
