//! [`SqliteAgentStore`]: agents in `agents`, their grants in `agent_grants`.
//! Every statement repeats `organization_id` and `workspace_id` beside the
//! agent's, grant's or installation's ID.
//!
//! A grant is written in an immediate transaction that first reads, in the
//! same scope, the agent, the installation and the installation's registry
//! (`installation_tools`) and the organization's levels (`tool_policies`,
//! `app_tool_levels`), so neither a listing recorded meanwhile nor a level
//! tightened meanwhile can slip into a grant. An agent's memory is applied
//! in the immediate transaction that writes the agent, to the agent as it
//! reads it there, and a type it names is read in its organization first, so
//! a change made meanwhile is never written over and a type deleted
//! meanwhile can't be named. Deleting an agent or an installation deletes
//! its grants through the cascading keys, in that one statement.

use std::collections::HashMap;

use async_trait::async_trait;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, Sqlite, Transaction};
use zupflow_core::agents::{
    Agent, AgentChanges, AgentError, AgentStatus, AgentStore, Grant, GrantTools, NewAgent, approval_outside,
    levels_refusal,
};
use zupflow_core::audit::Audit;
use zupflow_core::ids::{AgentId, AppId, GrantId, InstallationId, MemoryTypeId, ModelId, OrganizationId, WorkspaceId};
use zupflow_core::memory::{AgentMemory, Forget};
use zupflow_core::policy::{AppToolLevel, GrantLevels, NewToolLevel, PolicySettings, ToolLevel};
use zupflow_core::runs::{LimitField, OnLimit, RunLimits};
use zupflow_core::time::Timestamp;

use crate::Database;

pub struct SqliteAgentStore {
    database: Database,
}

impl SqliteAgentStore {
    pub fn new(database: Database) -> Self {
        Self { database }
    }

    async fn immediate(&self, operation: &'static str) -> Result<Transaction<'static, Sqlite>, AgentError> {
        self.database
            .pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(failed(operation))
    }
}

fn failed(operation: &'static str) -> impl FnOnce(sqlx::Error) -> AgentError {
    move |error| {
        tracing::error!(event = "agents.database_error", operation, %error);
        AgentError::Unavailable
    }
}

fn read(error: impl std::fmt::Display) -> AgentError {
    tracing::error!(event = "agents.unreadable_row", %error);
    AgentError::Unavailable
}

/// An agent's columns and its grant count, from `agents a`, with the scope
/// bound as `?1` (organization) and `?2` (workspace). A macro, so queries
/// stay static strings.
macro_rules! agent_select {
    () => {
        "SELECT a.id, a.organization_id, a.workspace_id, a.name, a.description, a.model_id, a.memory, \
         a.memory_type_id, a.max_turns, a.max_output_tokens, a.max_uncached_input_tokens, \
         a.max_cache_read_input_tokens, a.on_limit, a.instructions, a.status, a.created_at, a.updated_at, \
         (SELECT count(*) FROM agent_grants g \
          WHERE g.organization_id = ?1 AND g.workspace_id = ?2 AND g.agent_id = a.id) AS grant_count \
         FROM agents a WHERE a.organization_id = ?1 AND a.workspace_id = ?2"
    };
}

const LIST_AGENTS: &str = concat!(agent_select!(), " ORDER BY lower(a.name), a.name, a.id");
const FIND_AGENT: &str = concat!(agent_select!(), " AND a.id = ?3");
/// A model of the organization in the workspace's environment: the
/// organization, then the workspace, then the model.
const MODEL_OF_WORKSPACE: &str = "SELECT 1 FROM models m JOIN workspaces w \
                                  ON w.organization_id = m.organization_id AND w.environment = m.environment \
                                  WHERE m.organization_id = ?1 AND w.organization_id = ?1 AND w.id = ?2 AND m.id = ?3";
const AGENT_EXISTS: &str = "SELECT 1 FROM agents WHERE organization_id = ? AND workspace_id = ? AND id = ?";
/// A memory type of the organization: the organization, then the type.
const MEMORY_TYPE_OF_ORGANIZATION: &str = "SELECT 1 FROM memory_types WHERE organization_id = ? AND id = ?";
const INSTALLATION_EXISTS: &str =
    "SELECT 1 FROM installations WHERE organization_id = ? AND workspace_id = ? AND id = ?";
/// The installation's registry: each tool's name and whether it's gone.
const REGISTRY: &str = "SELECT name, gone_at IS NOT NULL AS gone FROM installation_tools \
                        WHERE organization_id = ? AND workspace_id = ? AND installation_id = ?";

/// The installation's catalog app; NULL for a workspace app's.
const CATALOG_APP: &str =
    "SELECT catalog_app_id FROM installations WHERE organization_id = ? AND workspace_id = ? AND id = ?";
/// The organization's level for new tools, when it saved a policy.
const NEW_TOOL_LEVEL: &str = "SELECT new_tool_level FROM tool_policies WHERE organization_id = ?";
/// The app's levels for the tools named: the organization, the app, then the names as a JSON array.
const LEVELS: &str = "SELECT name, level, confirmed FROM app_tool_levels \
                      WHERE organization_id = ? AND app_id = ? AND name IN (SELECT value FROM json_each(?))";

macro_rules! grant_columns {
    () => {
        "id, organization_id, workspace_id, agent_id, installation_id, tools, approval_required, created_at, \
         updated_at"
    };
}

const LIST_GRANTS: &str = concat!(
    "SELECT ",
    grant_columns!(),
    " FROM agent_grants WHERE organization_id = ? AND workspace_id = ? AND agent_id = ? ORDER BY created_at, id"
);
const FIND_GRANT: &str = concat!(
    "SELECT ",
    grant_columns!(),
    " FROM agent_grants WHERE organization_id = ? AND workspace_id = ? AND agent_id = ? AND id = ?"
);
const GRANT_EXISTS: &str = "SELECT 1 FROM agent_grants \
                            WHERE organization_id = ? AND workspace_id = ? AND agent_id = ? AND installation_id = ?";
const INSERT_GRANT: &str = concat!(
    "INSERT INTO agent_grants (id, organization_id, workspace_id, agent_id, installation_id, tools, \
     approval_required, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING ",
    grant_columns!()
);
const UPDATE_GRANT: &str = concat!(
    "UPDATE agent_grants SET tools = ?, approval_required = ?, updated_at = ? \
     WHERE organization_id = ? AND workspace_id = ? AND agent_id = ? AND id = ? RETURNING ",
    grant_columns!()
);

/// The limits a row holds (an agent's, or a run's), from its columns
/// `max_turns`, `max_output_tokens`, `max_uncached_input_tokens`,
/// `max_cache_read_input_tokens` and `on_limit`: `None` where a column is
/// NULL.
pub(crate) fn limits_from(row: &SqliteRow) -> Result<RunLimits, &'static str> {
    let mut limits = RunLimits::default();
    for field in LimitField::ALL {
        let value = row
            .try_get::<Option<i64>, _>(field.as_str())
            .map_err(|_| "a limit that can't be read")?
            .map(|value| u64::try_from(value).map_err(|_| "a negative limit"))
            .transpose()?;
        limits.set(field, value);
    }
    limits.on_limit = row
        .try_get::<Option<String>, _>("on_limit")
        .map_err(|_| "a limit that can't be read")?
        .map(|value| OnLimit::parse(&value).ok_or("what a run does at a limit"))
        .transpose()?;
    Ok(limits)
}

/// One of a row's limits as its column holds it.
pub(crate) fn limit_column(limits: &RunLimits, field: LimitField) -> Option<i64> {
    limits.get(field).map(|value| i64::try_from(value).unwrap_or(i64::MAX))
}

fn agent_from(row: &SqliteRow) -> Result<Agent, AgentError> {
    let status: String = row.try_get("status").map_err(read)?;
    let grant_count: i64 = row.try_get("grant_count").map_err(read)?;
    let memory: String = row.try_get("memory").map_err(read)?;
    let memory_type_id = row
        .try_get::<Option<uuid::Uuid>, _>("memory_type_id")
        .map_err(read)?
        .map(MemoryTypeId::from_uuid);
    Ok(Agent {
        id: AgentId::from_uuid(row.try_get("id").map_err(read)?),
        organization_id: OrganizationId::from_uuid(row.try_get("organization_id").map_err(read)?),
        workspace_id: WorkspaceId::from_uuid(row.try_get("workspace_id").map_err(read)?),
        name: row.try_get("name").map_err(read)?,
        description: row.try_get("description").map_err(read)?,
        model_id: row
            .try_get::<Option<uuid::Uuid>, _>("model_id")
            .map_err(read)?
            .map(ModelId::from_uuid),
        memory: AgentMemory::from_stored(&memory, memory_type_id).ok_or_else(|| read("an unknown agent memory"))?,
        limits: limits_from(row).map_err(read)?,
        instructions: row.try_get("instructions").map_err(read)?,
        status: AgentStatus::parse(&status).ok_or_else(|| read("an unknown agent status"))?,
        grant_count: u64::try_from(grant_count).map_err(read)?,
        created_at: Timestamp::from_millis(row.try_get("created_at").map_err(read)?),
        updated_at: Timestamp::from_millis(row.try_get("updated_at").map_err(read)?),
    })
}

fn grant_from(row: &SqliteRow) -> Result<Grant, AgentError> {
    let names = |column: &str| -> Result<Vec<String>, AgentError> {
        let json: String = row.try_get(column).map_err(read)?;
        serde_json::from_str(&json).map_err(read)
    };
    Ok(Grant {
        id: GrantId::from_uuid(row.try_get("id").map_err(read)?),
        organization_id: OrganizationId::from_uuid(row.try_get("organization_id").map_err(read)?),
        workspace_id: WorkspaceId::from_uuid(row.try_get("workspace_id").map_err(read)?),
        agent_id: AgentId::from_uuid(row.try_get("agent_id").map_err(read)?),
        installation_id: InstallationId::from_uuid(row.try_get("installation_id").map_err(read)?),
        tools: names("tools")?,
        approval_required: names("approval_required")?,
        created_at: Timestamp::from_millis(row.try_get("created_at").map_err(read)?),
        updated_at: Timestamp::from_millis(row.try_get("updated_at").map_err(read)?),
    })
}

/// Holds an agent's model to its organization and its workspace's
/// environment, inside the caller's transaction.
async fn check_model(
    transaction: &mut Transaction<'static, Sqlite>,
    organization_id: OrganizationId,
    workspace_id: WorkspaceId,
    model_id: Option<ModelId>,
) -> Result<(), AgentError> {
    let Some(model_id) = model_id else { return Ok(()) };
    let found: Option<i64> = sqlx::query_scalar(MODEL_OF_WORKSPACE)
        .bind(organization_id.uuid())
        .bind(workspace_id.uuid())
        .bind(model_id.uuid())
        .fetch_optional(&mut **transaction)
        .await
        .map_err(failed("check_model"))?;
    if found.is_some() {
        Ok(())
    } else {
        Err(AgentError::UnknownModel)
    }
}

/// Holds an agent's memory type to its organization, inside the caller's
/// transaction.
async fn check_memory(
    transaction: &mut Transaction<'static, Sqlite>,
    organization_id: OrganizationId,
    memory: AgentMemory,
) -> Result<(), AgentError> {
    let Some(memory_type_id) = memory.memory_type_id() else {
        return Ok(());
    };
    let found: Option<i64> = sqlx::query_scalar(MEMORY_TYPE_OF_ORGANIZATION)
        .bind(organization_id.uuid())
        .bind(memory_type_id.uuid())
        .fetch_optional(&mut **transaction)
        .await
        .map_err(failed("check_memory"))?;
    if found.is_some() {
        Ok(())
    } else {
        Err(AgentError::UnknownMemoryType)
    }
}

async fn agent_exists(
    transaction: &mut Transaction<'static, Sqlite>,
    organization_id: OrganizationId,
    workspace_id: WorkspaceId,
    agent_id: AgentId,
) -> Result<bool, AgentError> {
    let found = sqlx::query(AGENT_EXISTS)
        .bind(organization_id.uuid())
        .bind(workspace_id.uuid())
        .bind(agent_id.uuid())
        .fetch_optional(&mut **transaction)
        .await
        .map_err(failed("agent_exists"))?;
    Ok(found.is_some())
}

/// Holds `tools` to the installation's registry, inside the caller's
/// transaction: each tool must be there and not gone, checked in the order
/// given; then every approval must be granted; then the grant must hold
/// inside the organization's levels in force, read here too.
async fn check_tools(
    transaction: &mut Transaction<'static, Sqlite>,
    organization_id: OrganizationId,
    workspace_id: WorkspaceId,
    installation_id: InstallationId,
    tools: &GrantTools,
) -> Result<(), AgentError> {
    let rows = sqlx::query(REGISTRY)
        .bind(organization_id.uuid())
        .bind(workspace_id.uuid())
        .bind(installation_id.uuid())
        .fetch_all(&mut **transaction)
        .await
        .map_err(failed("check_tools"))?;
    let mut registry: HashMap<String, bool> = HashMap::with_capacity(rows.len());
    for row in &rows {
        registry.insert(row.try_get("name").map_err(read)?, row.try_get("gone").map_err(read)?);
    }
    for name in &tools.tools {
        match registry.get(name) {
            None => return Err(AgentError::UnknownTool(name.clone())),
            Some(true) => return Err(AgentError::ToolGone(name.clone())),
            Some(false) => {}
        }
    }
    if let Some(name) = approval_outside(tools) {
        return Err(AgentError::ApprovalOutsideGrant(name.to_owned()));
    }
    let levels = levels_in_force(transaction, organization_id, workspace_id, installation_id, tools).await?;
    match levels_refusal(tools, &levels) {
        Some(refusal) => Err(refusal),
        None => Ok(()),
    }
}

/// The organization's levels in force for the grant's tools, inside the
/// caller's transaction: those of the installation's catalog app, under the
/// policy's level for new tools; none for a workspace app's installation.
async fn levels_in_force(
    transaction: &mut Transaction<'static, Sqlite>,
    organization_id: OrganizationId,
    workspace_id: WorkspaceId,
    installation_id: InstallationId,
    tools: &GrantTools,
) -> Result<GrantLevels, AgentError> {
    let app: Option<uuid::Uuid> = sqlx::query_scalar(CATALOG_APP)
        .bind(organization_id.uuid())
        .bind(workspace_id.uuid())
        .bind(installation_id.uuid())
        .fetch_one(&mut **transaction)
        .await
        .map_err(failed("levels_in_force"))?;
    let Some(app) = app else {
        return Ok(GrantLevels::none());
    };
    let new_tool_level: Option<String> = sqlx::query_scalar(NEW_TOOL_LEVEL)
        .bind(organization_id.uuid())
        .fetch_optional(&mut **transaction)
        .await
        .map_err(failed("levels_in_force"))?;
    let new_tool_level = match new_tool_level {
        None => PolicySettings::default().new_tool_level,
        Some(level) => NewToolLevel::parse(&level).ok_or_else(|| read("an unknown level for new tools"))?,
    };
    let rows = sqlx::query(LEVELS)
        .bind(organization_id.uuid())
        .bind(app)
        .bind(names_json(&tools.tools)?)
        .fetch_all(&mut **transaction)
        .await
        .map_err(failed("levels_in_force"))?;
    let mut levels = Vec::with_capacity(rows.len());
    for row in &rows {
        let level: String = row.try_get("level").map_err(read)?;
        levels.push(AppToolLevel {
            app_id: AppId::from_uuid(app),
            tool: row.try_get("name").map_err(read)?,
            level: ToolLevel::parse(&level).ok_or_else(|| read("an unknown tool level"))?,
            confirmed: row.try_get("confirmed").map_err(read)?,
            destructive: false,
            updated_at: Timestamp::from_millis(0),
            updated_by: None,
        });
    }
    Ok(GrantLevels::in_force(&tools.tools, &levels, new_tool_level))
}

fn names_json(names: &[String]) -> Result<String, AgentError> {
    serde_json::to_string(names).map_err(read)
}

#[async_trait]
impl AgentStore for SqliteAgentStore {
    async fn list_agents(
        &self,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<Agent>, AgentError> {
        let rows = sqlx::query(LIST_AGENTS)
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .fetch_all(self.database.pool())
            .await
            .map_err(failed("list_agents"))?;
        rows.iter().map(agent_from).collect()
    }

    async fn find_agent(
        &self,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
        agent_id: AgentId,
    ) -> Result<Option<Agent>, AgentError> {
        let row = sqlx::query(FIND_AGENT)
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .bind(agent_id.uuid())
            .fetch_optional(self.database.pool())
            .await
            .map_err(failed("find_agent"))?;
        row.as_ref().map(agent_from).transpose()
    }

    async fn create_agent(
        &self,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
        agent_id: AgentId,
        agent: &NewAgent,
        audit: &Audit<'_, Agent>,
    ) -> Result<Agent, AgentError> {
        let now = Timestamp::now().millis();
        let mut transaction = self.immediate("create_agent").await?;
        check_model(&mut transaction, organization_id, workspace_id, agent.model_id).await?;
        let memory = agent.memory.applied_to(AgentMemory::Default)?;
        check_memory(&mut transaction, organization_id, memory).await?;
        sqlx::query(
            "INSERT INTO agents (id, organization_id, workspace_id, name, description, model_id, memory, \
             memory_type_id, max_turns, max_output_tokens, max_uncached_input_tokens, \
             max_cache_read_input_tokens, on_limit, instructions, status, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'active', ?, ?)",
        )
        .bind(agent_id.uuid())
        .bind(organization_id.uuid())
        .bind(workspace_id.uuid())
        .bind(&agent.name)
        .bind(&agent.description)
        .bind(agent.model_id.map(|id| id.uuid()))
        .bind(memory.as_str())
        .bind(memory.memory_type_id().map(|id| id.uuid()))
        .bind(limit_column(&agent.limits, LimitField::MaxTurns))
        .bind(limit_column(&agent.limits, LimitField::MaxOutputTokens))
        .bind(limit_column(&agent.limits, LimitField::MaxUncachedInputTokens))
        .bind(limit_column(&agent.limits, LimitField::MaxCacheReadInputTokens))
        .bind(agent.limits.on_limit.map(OnLimit::as_str))
        .bind(&agent.instructions)
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await
        .map_err(failed("create_agent"))?;
        let row = sqlx::query(FIND_AGENT)
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .bind(agent_id.uuid())
            .fetch_one(&mut *transaction)
            .await
            .map_err(failed("create_agent"))?;
        let created = agent_from(&row)?;
        crate::audit::record_in_workspace(&mut transaction, organization_id, workspace_id, &audit(&created))
            .await
            .map_err(failed("audit"))?;
        transaction.commit().await.map_err(failed("create_agent"))?;
        Ok(created)
    }

    async fn update_agent(
        &self,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
        agent_id: AgentId,
        changes: &AgentChanges,
        audit: &Audit<'_, Agent>,
    ) -> Result<Agent, AgentError> {
        let mut transaction = self.immediate("update_agent").await?;
        // A missing agent is missing, whatever model the change names.
        let before = sqlx::query(FIND_AGENT)
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .bind(agent_id.uuid())
            .fetch_optional(&mut *transaction)
            .await
            .map_err(failed("update_agent"))?
            .as_ref()
            .map(agent_from)
            .transpose()?
            .ok_or(AgentError::AgentNotFound)?;
        if let Some(model_id) = changes.model_id {
            check_model(&mut transaction, organization_id, workspace_id, model_id).await?;
        }
        // Applied to the agent as this transaction reads it, so a change
        // made meanwhile is what it applies to.
        let memory = if changes.memory.is_sent() {
            let memory = changes.memory.applied_to(before.memory)?;
            check_memory(&mut transaction, organization_id, memory).await?;
            Some(memory)
        } else {
            None
        };
        let sent_limit = |field: LimitField| changes.limits.as_ref().and_then(|limits| limit_column(limits, field));
        let updated = sqlx::query(
            "UPDATE agents SET name = coalesce(?, name), description = coalesce(?, description), \
             model_id = CASE WHEN ? THEN ? ELSE model_id END, memory = coalesce(?, memory), \
             memory_type_id = CASE WHEN ? THEN ? ELSE memory_type_id END, \
             max_turns = CASE WHEN ? THEN ? ELSE max_turns END, \
             max_output_tokens = CASE WHEN ? THEN ? ELSE max_output_tokens END, \
             max_uncached_input_tokens = CASE WHEN ? THEN ? ELSE max_uncached_input_tokens END, \
             max_cache_read_input_tokens = CASE WHEN ? THEN ? ELSE max_cache_read_input_tokens END, \
             on_limit = CASE WHEN ? THEN ? ELSE on_limit END, \
             instructions = coalesce(?, instructions), \
             status = coalesce(?, status), updated_at = ? WHERE organization_id = ? AND workspace_id = ? AND id = ?",
        )
        .bind(changes.name.as_deref())
        .bind(changes.description.as_deref())
        .bind(changes.model_id.is_some())
        .bind(changes.model_id.flatten().map(|id| id.uuid()))
        .bind(memory.map(AgentMemory::as_str))
        .bind(memory.is_some())
        .bind(memory.and_then(AgentMemory::memory_type_id).map(|id| id.uuid()))
        // Sent, the limits are replaced whole.
        .bind(changes.limits.is_some())
        .bind(sent_limit(LimitField::MaxTurns))
        .bind(changes.limits.is_some())
        .bind(sent_limit(LimitField::MaxOutputTokens))
        .bind(changes.limits.is_some())
        .bind(sent_limit(LimitField::MaxUncachedInputTokens))
        .bind(changes.limits.is_some())
        .bind(sent_limit(LimitField::MaxCacheReadInputTokens))
        .bind(changes.limits.is_some())
        .bind(changes.limits.and_then(|limits| limits.on_limit).map(OnLimit::as_str))
        .bind(changes.instructions.as_deref())
        .bind(changes.status.map(AgentStatus::as_str))
        .bind(Timestamp::now().millis())
        .bind(organization_id.uuid())
        .bind(workspace_id.uuid())
        .bind(agent_id.uuid())
        .execute(&mut *transaction)
        .await
        .map_err(failed("update_agent"))?;
        if updated.rows_affected() == 0 {
            return Err(AgentError::AgentNotFound);
        }
        let row = sqlx::query(FIND_AGENT)
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .bind(agent_id.uuid())
            .fetch_one(&mut *transaction)
            .await
            .map_err(failed("update_agent"))?;
        let agent = agent_from(&row)?;
        // Its apps carry its name and description: sent to their provider
        // again by jobs that commit with the change.
        if agent.name != before.name || agent.description != before.description {
            crate::channels::queue_agent_app_syncs(
                &mut transaction,
                organization_id,
                workspace_id,
                agent_id,
                Timestamp::now(),
            )
            .await
            .map_err(|_| AgentError::Unavailable)?;
        }
        crate::audit::record_in_workspace(&mut transaction, organization_id, workspace_id, &audit(&agent))
            .await
            .map_err(failed("audit"))?;
        transaction.commit().await.map_err(failed("update_agent"))?;
        Ok(agent)
    }

    async fn delete_agent(
        &self,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
        agent_id: AgentId,
        audit: &Audit<'_, Agent>,
    ) -> Result<(), AgentError> {
        let mut transaction = self.immediate("delete_agent").await?;
        let row = sqlx::query(FIND_AGENT)
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .bind(agent_id.uuid())
            .fetch_optional(&mut *transaction)
            .await
            .map_err(failed("delete_agent"))?;
        let agent = agent_from(&row.ok_or(AgentError::AgentNotFound)?)?;
        // Its channel apps go with it, announced, in this transaction.
        crate::channels::remove_agent_apps(
            &mut transaction,
            organization_id,
            workspace_id,
            agent_id,
            Timestamp::now(),
        )
        .await
        .map_err(|_| AgentError::Unavailable)?;
        // Its grants and notes reference it with a cascading key: they go in
        // this one statement. Each memory kind is told to forget what it kept.
        sqlx::query("DELETE FROM agents WHERE organization_id = ? AND workspace_id = ? AND id = ?")
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .bind(agent_id.uuid())
            .execute(&mut *transaction)
            .await
            .map_err(failed("delete_agent"))?;
        let forget = Forget::Agent {
            organization_id,
            workspace_id,
            agent_id,
        };
        crate::memory_types::queue_forgetting(&mut transaction, &forget, None)
            .await
            .map_err(|_| AgentError::Unavailable)?;
        crate::audit::record_in_workspace(&mut transaction, organization_id, workspace_id, &audit(&agent))
            .await
            .map_err(failed("audit"))?;
        transaction.commit().await.map_err(failed("delete_agent"))?;
        Ok(())
    }

    async fn list_grants(
        &self,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
        agent_id: AgentId,
    ) -> Result<Vec<Grant>, AgentError> {
        // One read transaction, so the agent and its grants are of one moment.
        let mut transaction = self.database.pool().begin().await.map_err(failed("list_grants"))?;
        if !agent_exists(&mut transaction, organization_id, workspace_id, agent_id).await? {
            return Err(AgentError::AgentNotFound);
        }
        let rows = sqlx::query(LIST_GRANTS)
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .bind(agent_id.uuid())
            .fetch_all(&mut *transaction)
            .await
            .map_err(failed("list_grants"))?;
        transaction.commit().await.map_err(failed("list_grants"))?;
        rows.iter().map(grant_from).collect()
    }

    async fn create_grant(
        &self,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
        agent_id: AgentId,
        grant_id: GrantId,
        installation_id: InstallationId,
        tools: &GrantTools,
        audit: &Audit<'_, Grant>,
    ) -> Result<Grant, AgentError> {
        let mut transaction = self.immediate("create_grant").await?;
        if !agent_exists(&mut transaction, organization_id, workspace_id, agent_id).await? {
            return Err(AgentError::AgentNotFound);
        }
        let installation = sqlx::query(INSTALLATION_EXISTS)
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .bind(installation_id.uuid())
            .fetch_optional(&mut *transaction)
            .await
            .map_err(failed("create_grant"))?;
        if installation.is_none() {
            return Err(AgentError::InstallationNotFound);
        }
        check_tools(&mut transaction, organization_id, workspace_id, installation_id, tools).await?;
        let existing = sqlx::query(GRANT_EXISTS)
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .bind(agent_id.uuid())
            .bind(installation_id.uuid())
            .fetch_optional(&mut *transaction)
            .await
            .map_err(failed("create_grant"))?;
        if existing.is_some() {
            return Err(AgentError::GrantExists);
        }
        let now = Timestamp::now().millis();
        let row = sqlx::query(INSERT_GRANT)
            .bind(grant_id.uuid())
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .bind(agent_id.uuid())
            .bind(installation_id.uuid())
            .bind(names_json(&tools.tools)?)
            .bind(names_json(&tools.approval_required)?)
            .bind(now)
            .bind(now)
            .fetch_one(&mut *transaction)
            .await
            .map_err(failed("create_grant"))?;
        let grant = grant_from(&row)?;
        crate::audit::record_in_workspace(&mut transaction, organization_id, workspace_id, &audit(&grant))
            .await
            .map_err(failed("audit"))?;
        transaction.commit().await.map_err(failed("create_grant"))?;
        Ok(grant)
    }

    async fn update_grant(
        &self,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
        agent_id: AgentId,
        grant_id: GrantId,
        tools: &GrantTools,
        audit: &Audit<'_, Grant>,
    ) -> Result<Grant, AgentError> {
        let mut transaction = self.immediate("update_grant").await?;
        if !agent_exists(&mut transaction, organization_id, workspace_id, agent_id).await? {
            return Err(AgentError::AgentNotFound);
        }
        let row = sqlx::query(FIND_GRANT)
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .bind(agent_id.uuid())
            .bind(grant_id.uuid())
            .fetch_optional(&mut *transaction)
            .await
            .map_err(failed("update_grant"))?;
        let Some(row) = row else {
            return Err(AgentError::GrantNotFound);
        };
        let installation_id = grant_from(&row)?.installation_id;
        check_tools(&mut transaction, organization_id, workspace_id, installation_id, tools).await?;
        let row = sqlx::query(UPDATE_GRANT)
            .bind(names_json(&tools.tools)?)
            .bind(names_json(&tools.approval_required)?)
            .bind(Timestamp::now().millis())
            .bind(organization_id.uuid())
            .bind(workspace_id.uuid())
            .bind(agent_id.uuid())
            .bind(grant_id.uuid())
            .fetch_one(&mut *transaction)
            .await
            .map_err(failed("update_grant"))?;
        let grant = grant_from(&row)?;
        crate::audit::record_in_workspace(&mut transaction, organization_id, workspace_id, &audit(&grant))
            .await
            .map_err(failed("audit"))?;
        transaction.commit().await.map_err(failed("update_grant"))?;
        Ok(grant)
    }

    async fn delete_grant(
        &self,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
        agent_id: AgentId,
        grant_id: GrantId,
        audit: &Audit<'_, ()>,
    ) -> Result<(), AgentError> {
        let mut transaction = self.immediate("delete_grant").await?;
        if !agent_exists(&mut transaction, organization_id, workspace_id, agent_id).await? {
            return Err(AgentError::AgentNotFound);
        }
        let deleted = sqlx::query(
            "DELETE FROM agent_grants WHERE organization_id = ? AND workspace_id = ? AND agent_id = ? AND id = ?",
        )
        .bind(organization_id.uuid())
        .bind(workspace_id.uuid())
        .bind(agent_id.uuid())
        .bind(grant_id.uuid())
        .execute(&mut *transaction)
        .await
        .map_err(failed("delete_grant"))?;
        if deleted.rows_affected() == 0 {
            return Err(AgentError::GrantNotFound);
        }
        crate::audit::record_in_workspace(&mut transaction, organization_id, workspace_id, &audit(&()))
            .await
            .map_err(failed("audit"))?;
        transaction.commit().await.map_err(failed("delete_grant"))?;
        Ok(())
    }

    async fn count_grants_by_installation(
        &self,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<(InstallationId, u64)>, AgentError> {
        let rows = sqlx::query(
            "SELECT installation_id, count(*) AS grants FROM agent_grants \
             WHERE organization_id = ? AND workspace_id = ? GROUP BY installation_id",
        )
        .bind(organization_id.uuid())
        .bind(workspace_id.uuid())
        .fetch_all(self.database.pool())
        .await
        .map_err(failed("count_grants_by_installation"))?;
        rows.iter()
            .map(|row| {
                let grants: i64 = row.try_get("grants").map_err(read)?;
                Ok((
                    InstallationId::from_uuid(row.try_get("installation_id").map_err(read)?),
                    u64::try_from(grants).map_err(read)?,
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;

    use zupflow_conformance::agent_store::{Prepare, Stores, Tenant};
    use zupflow_core::agents::SentMemory;

    use super::*;
    use crate::schema::{Temporary, temporary};

    /// Makes the tenant's rows straight in the database: an organization, two
    /// workspaces, installations of one catalog app, and two `notes` memory
    /// types.
    fn prepare(database: Database) -> Prepare {
        Arc::new(move |tenant: Tenant| {
            let database = database.clone();
            Box::pin(async move {
                let pool = database.pool();
                let org = tenant.organization_id.uuid();
                let app = tenant.app.uuid();
                sqlx::query("INSERT INTO organizations (id, name, slug, created_at) VALUES (?, 'Test', ?, 0)")
                    .bind(org)
                    .bind(format!("org-{}", org.simple()))
                    .execute(pool)
                    .await
                    .unwrap();
                for (memory_type, name) in tenant.memory_types.iter().zip(["First", "Second"]) {
                    sqlx::query(
                        "INSERT INTO memory_types (id, organization_id, name, kind, settings, writes, created_at, \
                         updated_at) VALUES (?, ?, ?, 'notes', '{}', 'allow', 0, 0)",
                    )
                    .bind(memory_type.uuid())
                    .bind(org)
                    .bind(name)
                    .execute(pool)
                    .await
                    .unwrap();
                }
                sqlx::query(
                    "INSERT INTO apps (id, organization_id, kind, name, key, description, icon_glyph, icon_color, \
                     auth, tools, version, created_at, updated_at) \
                     VALUES (?, ?, 'mcp', 'Catalog', 'catalog', '', 'C', '#0E7490', '{\"type\":\"token\"}', '[]', 1, 0, 0)",
                )
                .bind(app)
                .bind(org)
                .execute(pool)
                .await
                .unwrap();
                for (workspace, installations) in [
                    (tenant.workspace, vec![tenant.installation, tenant.second_installation]),
                    (tenant.sibling, vec![tenant.sibling_installation]),
                ] {
                    sqlx::query(
                        "INSERT INTO workspaces (id, organization_id, environment, name, slug, created_at) \
                         VALUES (?, ?, 'sandbox', 'W', ?, 0)",
                    )
                    .bind(workspace.uuid())
                    .bind(org)
                    .bind(format!("w-{}", workspace.uuid().simple()))
                    .execute(pool)
                    .await
                    .unwrap();
                    for installation in installations {
                        let short_id = crate::installations::record_test_short_id(pool, org, workspace.uuid()).await;
                        sqlx::query(
                            "INSERT INTO installations (id, organization_id, workspace_id, catalog_app_id, short_id, \
                             label, status, configuration_version, granted_scopes, created_at, updated_at) \
                             VALUES (?, ?, ?, ?, ?, 'Main', 'disconnected', 0, '[]', 0, 0)",
                        )
                        .bind(installation.uuid())
                        .bind(org)
                        .bind(workspace.uuid())
                        .bind(app)
                        .bind(short_id)
                        .execute(pool)
                        .await
                        .unwrap();
                    }
                }
            })
        })
    }

    #[tokio::test]
    async fn conforms() {
        let Temporary {
            database,
            directory: _directory,
        } = temporary().await;
        zupflow_conformance::agent_store::run(
            Stores {
                agents: &SqliteAgentStore::new(database.clone()),
                policies: &crate::SqliteToolPolicyStore::new(database.clone()),
                registry: &crate::SqliteToolRegistry::new(database.clone()),
                installations: &crate::SqliteInstallationStore::new(database.clone()),
            },
            prepare(database),
        )
        .await;
    }

    /// Deleting a workspace takes its agents and grants, and nothing of a
    /// sibling's; the database refuses a grant naming another workspace's
    /// agent or installation even when the store is bypassed.
    #[tokio::test]
    async fn keeps_grants_inside_their_workspace_in_the_database_itself() {
        use zupflow_core::workspaces::WorkspaceStore;

        let Temporary {
            database,
            directory: _directory,
        } = temporary().await;
        let tenant = Tenant {
            organization_id: OrganizationId::generate(),
            app: AppId::generate(),
            workspace: WorkspaceId::generate(),
            installation: InstallationId::generate(),
            second_installation: InstallationId::generate(),
            sibling: WorkspaceId::generate(),
            sibling_installation: InstallationId::generate(),
            memory_types: [MemoryTypeId::generate(), MemoryTypeId::generate()],
        };
        prepare(database.clone())(tenant).await;
        let store = SqliteAgentStore::new(database.clone());
        let org = tenant.organization_id;
        let new = NewAgent {
            limits: zupflow_core::runs::RunLimits::default(),
            name: "A".to_owned(),
            description: String::new(),
            model_id: None,
            memory: SentMemory::default(),
            instructions: String::new(),
        };
        let here = store
            .create_agent(org, tenant.workspace, AgentId::generate(), &new, &|_| {
                zupflow_conformance::audit_store::by_suite_in(tenant.workspace)
            })
            .await
            .unwrap();
        let there = store
            .create_agent(org, tenant.sibling, AgentId::generate(), &new, &|_| {
                zupflow_conformance::audit_store::by_suite_in(tenant.sibling)
            })
            .await
            .unwrap();
        let insert = |agent: AgentId, installation: InstallationId| {
            let pool = database.pool().clone();
            async move {
                sqlx::query(
                    "INSERT INTO agent_grants (id, organization_id, workspace_id, agent_id, installation_id, tools, \
                     approval_required, created_at, updated_at) VALUES (?, ?, ?, ?, ?, '[\"t\"]', '[]', 0, 0)",
                )
                .bind(uuid::Uuid::now_v7())
                .bind(org.uuid())
                .bind(tenant.workspace.uuid())
                .bind(agent.uuid())
                .bind(installation.uuid())
                .execute(&pool)
                .await
            }
        };
        assert!(
            insert(there.id, tenant.installation).await.is_err(),
            "another workspace's agent"
        );
        assert!(
            insert(here.id, tenant.sibling_installation).await.is_err(),
            "another workspace's installation"
        );
        insert(here.id, tenant.installation).await.unwrap();
        assert!(
            insert(here.id, tenant.installation).await.is_err(),
            "one grant per agent and installation"
        );
        crate::SqliteWorkspaceStore::new(database.clone())
            .delete_workspace(org, tenant.workspace, &|_| {
                zupflow_conformance::audit_store::by_suite_in(tenant.workspace)
            })
            .await
            .unwrap();
        let left: Vec<(i64, i64)> =
            sqlx::query_as("SELECT (SELECT count(*) FROM agents), (SELECT count(*) FROM agent_grants)")
                .fetch_all(database.pool())
                .await
                .unwrap();
        assert_eq!(left, [(1, 0)], "only the sibling's agent is left");
        assert_eq!(
            store
                .find_agent(org, tenant.sibling, there.id)
                .await
                .unwrap()
                .map(|a| a.id),
            Some(there.id)
        );
    }
}
