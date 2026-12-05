/**
 * Isolation through the API alone: one organization's real objects, aimed at
 * from another organization or another workspace, must answer 404 and change
 * nothing. "Nothing" is what the victim can read about itself, before and
 * after.
 */
import { TERMINAL_RUN_STATUSES } from "@zupflow/contract";
import {
  type AgentId,
  type ChannelAppManagerId,
  ENVIRONMENTS,
  type OrganizationId,
  ZupflowApiError,
  type ZupflowClient,
} from "@zupflow/sdk";
import { expect } from "vitest";
import { must } from "./fixture";
import { notServedIn } from "./served";

/** What `read` answers, or undefined from a target that doesn't serve its operation yet. */
async function ifServed<T>(read: () => Promise<T>): Promise<T | undefined> {
  try {
    return await read();
  } catch (error) {
    if (notServedIn(error)) return undefined;
    throw error;
  }
}

/** One workspace's real objects, read through the API by a member of its organization. */
export async function loadTenant(
  client: ZupflowClient,
  org: OrganizationId,
  workspaceSlug: string,
  sandboxSlug: string,
) {
  const find = async (slug: string) =>
    must(
      (await client.workspaces.list(org, { q: slug, limit: 100 })).items.find((w) => w.slug === slug),
      `workspace ${slug}`,
    );
  const workspace = await find(workspaceSlug);
  // Connect is refused to Console sessions in Production, so Connect attempts start from Sandbox.
  const sandbox = await find(sandboxSlug);
  const w = workspace.id;
  const agents = await client.agents.list(w);
  const grants = (await Promise.all(agents.map((a) => client.grants.list(w, a.id)))).flat();
  const grant = must(grants[0], `grant in ${workspaceSlug}`);
  const runs = (await client.runs.list(w, { limit: 100 })).items;
  const agent = must(
    agents.find((a) => a.id === grant.agent_id),
    `agent with a grant in ${workspaceSlug}`,
  );
  // A memory type, where the target serves them and the organization has one; their attempts are left out
  // otherwise.
  const memoryType = await ifServed(async () => (await client.memoryTypes.list(org, { limit: 1 })).items[0]);
  return {
    org,
    workspace,
    sandbox,
    agent,
    grant,
    // A finished run, so a refused cancel can't be confused with one that came too late.
    // Of the granted agent, so a filter by that agent has something to leak.
    run: must(
      runs.find((r) => r.agent_id === grant.agent_id && TERMINAL_RUN_STATUSES.includes(r.status)),
      `finished run of the granted agent in ${workspaceSlug}`,
    ),
    installation: must((await client.installations.list(w))[0], `installation in ${workspaceSlug}`),
    session: must((await client.connectSessions.list(w))[0], `Connect session in ${workspaceSlug}`),
    // A catalog app ready in the Sandbox, so Connect attempts that use it reach the check under test.
    orgApp: must(
      (await client.workspaceApps.available(sandbox.id)).find((a) => a.app.owner_workspace_id === null),
      `catalog app ready in ${sandboxSlug}`,
    ).app,
    workspaceApp: must(
      (await client.workspaceApps.list(w)).find((a) => a.owner_workspace_id === w),
      `workspace app of ${workspaceSlug}`,
    ),
    key: must((await client.apiKeys.list(org))[0], "API key"),
    // Model providers, where the target serves them; their attempts are left out otherwise.
    connection: await ifServed(async () => must((await client.modelConnections.list(org))[0], "model connection")),
    model: await ifServed(async () => must((await client.models.list(org, { limit: 1 })).items[0], "model")),
    hook: must((await client.webhooks.list(org))[0], "webhook"),
    member: must((await client.members.list(org))[0], "member"),
    memoryType,
    // A memory the agent keeps in that type, where the target serves them and there is one; their attempts are
    // left out otherwise.
    memory: memoryType
      ? await ifServed(
          async () => (await client.memories.list(w, agent.id, { memory_type: memoryType.id, limit: 1 })).items[0],
        )
      : undefined,
    // Channels, where the target serves them: the fixture's linked team, its installed app and connection.
    channel: await ifServed(async () => {
      const connection = must(
        (await client.channelConnections.list(w)).items.find((c) => c.status === "connected" && c.app_id !== null),
        `channel connection in ${workspaceSlug}`,
      );
      const agentId = must(connection.agent_id, "the connection's agent");
      return {
        manager: must((await client.channelAppManagers.list(w)).items[0], `channel app manager in ${workspaceSlug}`),
        app: must(
          (await client.channelApps.list(w)).items.find((a) => a.id === connection.app_id),
          `channel app in ${workspaceSlug}`,
        ),
        connection,
        conversation: must(
          (await client.channelConnections.conversations(w, connection.id)).items[0],
          `conversation in ${workspaceSlug}`,
        ),
        agentChannel: must(
          (await client.agentChannels.list(w, agentId)).find((c) => c.connection_id === connection.id),
          `agent channel in ${workspaceSlug}`,
        ),
      };
    }),
  };
}
export type Tenant = Awaited<ReturnType<typeof loadTenant>>;

/**
 * Everything the victim can read about the tenant, with what changes on its
 * own (a live run's progress, members' last activity) left out.
 */
export async function snapshotOf(client: ZupflowClient, t: Tenant): Promise<string> {
  const w = t.workspace.id;
  const runs = (await client.runs.list(w, { limit: 100 })).items.map((r) => ({
    id: r.id,
    agent: r.agent_id,
    // Only queued and running move on their own (the fixture has none at reset); a waiting run stays
    // waiting until someone decides.
    status: r.status === "queued" || r.status === "running" ? "live" : r.status,
  }));
  const agents = await client.agents.list(w);
  const orgApps = await client.organizationApps.list(t.org);
  const workspaceApps = await client.workspaceApps.list(w);
  return JSON.stringify([
    await client.organizations.get(t.org),
    (await client.workspaces.list(t.org, { limit: 1 })).pagination.total,
    (await client.members.list(t.org)).map(({ last_active_at: _seen, ...m }) => m),
    await client.workspaces.get(w),
    agents,
    await Promise.all(agents.map((a) => client.grants.list(w, a.id))),
    runs,
    await client.runs.events(w, t.run.id),
    (await client.runs.attempts(w, t.run.id, { limit: 100 })).items,
    await client.installations.list(w),
    await Promise.all((await client.installations.list(w)).map((i) => client.installations.tools(w, i.id))),
    await client.connectSessions.list(w),
    orgApps,
    await Promise.all(
      orgApps.flatMap((a) => ENVIRONMENTS.map((env) => client.organizationApps.getConfiguration(t.org, a.id, env))),
    ),
    workspaceApps,
    await Promise.all(workspaceApps.map((a) => client.workspaceApps.getConfiguration(w, a.id))),
    await Promise.all(ENVIRONMENTS.map((env) => client.connectSettings.get(t.org, env))),
    await client.toolPolicy.get(t.org),
    await Promise.all(orgApps.map((a) => client.toolPolicy.levels(t.org, a.id, { limit: 100 }))),
    await client.apiKeys.list(t.org),
    await ifServed(() => client.modelConnections.list(t.org)),
    await ifServed(() => client.models.list(t.org, { limit: 100 })),
    await ifServed(() => Promise.all(ENVIRONMENTS.map((env) => client.models.getDefault(t.org, env)))),
    await ifServed(async () => [
      await client.memoryTypes.list(t.org, { limit: 100 }),
      await client.memoryTypes.getDefault(t.org),
    ]),
    await ifServed(() => memorySnapshot(client, t, agents)),
    await ifServed(() => channelSnapshot(client, t, agents)),
    await client.webhooks.list(t.org),
    await client.audit.list(t.org, { limit: 100 }),
  ]);
}

/** What each of the workspace's agents remembers, in its own memory type and in the tenant's. */
async function memorySnapshot(client: ZupflowClient, t: Tenant, agents: { id: AgentId }[]) {
  const w = t.workspace.id;
  const { memoryType } = t;
  return Promise.all(
    agents.map(async (a) => [
      await client.memories.list(w, a.id, { limit: 100 }),
      memoryType ? await client.memories.list(w, a.id, { memory_type: memoryType.id, limit: 100 }) : null,
    ]),
  );
}

/** Everything the tenant's channels hold, as its members read it. */
async function channelSnapshot(client: ZupflowClient, t: Tenant, agents: { id: AgentId }[]) {
  const w = t.workspace.id;
  const connections = (await client.channelConnections.list(w, { limit: 100 })).items;
  const conversations = await Promise.all(
    connections.map(async (c) => ({
      connection: c.id,
      conversations: await Promise.all(
        (await client.channelConnections.conversations(w, c.id, { limit: 100 })).items.map(async (conversation) => ({
          conversation,
          messages: (await client.channelConnections.messages(w, c.id, conversation.id, { limit: 100 })).items,
        })),
      ),
    })),
  );
  return [
    (await client.channelAppManagers.list(w, { limit: 100 })).items,
    (await client.channelApps.list(w, { limit: 100 })).items,
    connections,
    conversations,
    await Promise.all(agents.map((a) => client.agentChannels.list(w, a.id))),
    await client.channelSettings.toolLevels(t.org),
    await client.channelSettings.get(t.org),
  ];
}

/**
 * What the attacker makes in its own Sandbox before the victim's state is
 * read, so attempts can pair one of the victim's IDs with one of its own:
 * a linked team and an agent. Null when the target doesn't serve channels.
 */
export interface Prepared {
  manager: ChannelAppManagerId;
  agent: AgentId;
}

async function prepare(r: ZupflowClient, own: Tenant): Promise<Prepared | null> {
  if (!own.channel) return null;
  const manager = await r.channelAppManagers.create(own.sandbox.id, {
    provider: "slack",
    method: "configuration_token",
    configuration_token: "xoxe.xoxp-1-attacker-own-0000",
    refresh_token: "xoxe-1-attacker-own-0000",
  });
  const agent = await r.agents.create(own.sandbox.id, { name: "Attacker", description: "", instructions: "" });
  return { manager: manager.id, agent: agent.id };
}

/** Channel attempts: the victim's linked team, app, connection, conversation and agent channel. */
function channelAttempts(
  r: ZupflowClient,
  own: Tenant,
  v: Tenant,
  prepared: Prepared | null,
): [string, () => Promise<unknown>][] {
  const c = v.channel;
  const mine = own.channel;
  if (!c || !mine) return [];
  const w = v.workspace.id;
  const ow = own.workspace.id;
  const tokens = { configuration_token: "xoxe.xoxp-1-attacker-0000", refresh_token: "xoxe-1-attacker-0000" };
  const settings = { ...c.agentChannel, tools: [], approval_required: [], sender_list: [] };
  const {
    id: _id,
    workspace_id: _ws,
    agent_id: _agent,
    connection_id: _conn,
    created_at: _c,
    updated_at: _u,
    ...input
  } = settings;
  return [
    ["[victim workspace] list channel providers", () => r.channelProviders.list(w)],
    ["[victim workspace] list channel app managers", () => r.channelAppManagers.list(w)],
    [
      "[victim workspace] link a team",
      () => r.channelAppManagers.create(w, { provider: "slack", method: "configuration_token", ...tokens }),
    ],
    ["[victim workspace] get channel app manager", () => r.channelAppManagers.get(w, c.manager.id)],
    ["[victim workspace] replace team tokens", () => r.channelAppManagers.update(w, c.manager.id, tokens)],
    ["[victim workspace] unlink team", () => r.channelAppManagers.delete(w, c.manager.id)],
    ["[victim workspace] list channel apps", () => r.channelApps.list(w)],
    [
      "[victim workspace] add agent to Slack",
      () => r.channelApps.create(w, { agent_id: v.agent.id, manager_id: c.manager.id }),
    ],
    ["[victim workspace] get channel app", () => r.channelApps.get(w, c.app.id)],
    ["[victim workspace] delete channel app", () => r.channelApps.delete(w, c.app.id)],
    ["[victim workspace] list channel connections", () => r.channelConnections.list(w)],
    [
      "[victim workspace] register a custom chat",
      () =>
        r.channelConnections.create(w, {
          provider: "custom",
          agent_id: v.agent.id,
          delivery_url: "https://chat.attacker.example/zupflow",
          team: { id: "attacker-chat" },
          identity: { external_id: "u-attacker", handle: "attacker" },
        }),
    ],
    [
      "[victim workspace] tell a connection of a message",
      () =>
        r.channelConnections.sendEvent(w, c.connection.id, {
          type: "message.created",
          event_id: "ev-attacker",
          conversation: { id: "general", kind: "channel" },
          message: { id: "m-attacker", text: "hi", sent_at: "2026-10-01T00:00:00Z" },
          sender: { id: "u-attacker", name: "Attacker" },
          mentions_agent: true,
        }),
    ],
    ["[victim workspace] get channel connection", () => r.channelConnections.get(w, c.connection.id)],
    [
      "[victim workspace] rename channel connection",
      () => r.channelConnections.update(w, c.connection.id, { label: "Owned" }),
    ],
    ["[victim workspace] delete channel connection", () => r.channelConnections.delete(w, c.connection.id)],
    ["[victim workspace] list conversations", () => r.channelConnections.conversations(w, c.connection.id)],
    ["[victim workspace] list messages", () => r.channelConnections.messages(w, c.connection.id, c.conversation.id)],
    ["[victim workspace] list agent channels", () => r.agentChannels.list(w, c.agentChannel.agent_id)],
    [
      "[victim workspace] set agent channel",
      () => r.agentChannels.put(w, c.agentChannel.agent_id, c.connection.id, input),
    ],
    [
      "[victim workspace] remove agent channel",
      () => r.agentChannels.delete(w, c.agentChannel.agent_id, c.connection.id),
    ],
    [
      "[victim workspace] install channel app",
      () => r.connectSessions.create(w, { target: { kind: "channel_app", app: c.app.id }, return_url: null }),
    ],
    ["[victim org] channel tool levels", () => r.channelSettings.toolLevels(v.org)],
    [
      "[victim org] set channel tool levels",
      () =>
        r.channelSettings.setToolLevels(v.org, {
          provider: "slack",
          levels: [{ tool: "delete_message", level: "allow" }],
        }),
    ],
    ["[victim org] channel settings", () => r.channelSettings.get(v.org)],
    [
      "[victim org] set channel settings",
      () =>
        r.channelSettings.update(v.org, {
          breaker_runs: 200,
          breaker_window_minutes: 1,
          breaker_pause_minutes: 1,
          message_retention_days: 365,
        }),
    ],
    // The victim's channel IDs, through the attacker's own workspace.
    ["[own workspace] channel app manager via own workspace", () => r.channelAppManagers.get(ow, c.manager.id)],
    [
      "[own workspace] replace victim team tokens",
      () => r.channelAppManagers.update(own.sandbox.id, c.manager.id, tokens),
    ],
    ["[own workspace] unlink victim team", () => r.channelAppManagers.delete(ow, c.manager.id)],
    ["[own workspace] channel app via own workspace", () => r.channelApps.get(ow, c.app.id)],
    ["[own workspace] delete victim channel app", () => r.channelApps.delete(ow, c.app.id)],
    // Through the attacker's Sandbox, so Production's read-only refusal can't answer first. Each of the two
    // lookups is tried alone: the victim's agent with a team the attacker linked, and the attacker's own agent
    // with the victim's team, as well as both of the victim's.
    [
      "[own workspace] app for victim agent in victim team",
      () => r.channelApps.create(own.sandbox.id, { agent_id: v.agent.id, manager_id: c.manager.id }),
    ],
    ...(prepared
      ? ([
          [
            "[own workspace] app for victim agent in own team",
            () => r.channelApps.create(own.sandbox.id, { agent_id: v.agent.id, manager_id: prepared.manager }),
          ],
          [
            "[own workspace] app for own agent in victim team",
            () => r.channelApps.create(own.sandbox.id, { agent_id: prepared.agent, manager_id: c.manager.id }),
          ],
        ] as [string, () => Promise<unknown>][])
      : []),
    ["[own workspace] channel connection via own workspace", () => r.channelConnections.get(ow, c.connection.id)],
    [
      "[own workspace] custom chat for victim agent",
      () =>
        r.channelConnections.create(own.sandbox.id, {
          provider: "custom",
          agent_id: v.agent.id,
          delivery_url: "https://chat.attacker.example/zupflow",
          team: { id: "attacker-chat" },
          identity: { external_id: "u-attacker", handle: "attacker" },
        }),
    ],
    [
      "[own workspace] rename victim channel connection",
      () => r.channelConnections.update(ow, c.connection.id, { label: "Owned" }),
    ],
    ["[own workspace] delete victim channel connection", () => r.channelConnections.delete(ow, c.connection.id)],
    ["[own workspace] victim conversations", () => r.channelConnections.conversations(ow, c.connection.id)],
    [
      "[own workspace] victim messages through own connection",
      () => r.channelConnections.messages(ow, mine.connection.id, c.conversation.id),
    ],
    [
      "[own workspace] victim messages through victim connection",
      () => r.channelConnections.messages(ow, c.connection.id, c.conversation.id),
    ],
    ["[own workspace] victim agent's channels", () => r.agentChannels.list(ow, c.agentChannel.agent_id)],
    [
      "[own workspace] own agent on victim connection",
      () => r.agentChannels.put(ow, mine.agentChannel.agent_id, c.connection.id, input),
    ],
    [
      "[own workspace] victim agent on own connection",
      () => r.agentChannels.put(ow, c.agentChannel.agent_id, mine.connection.id, input),
    ],
    [
      "[own workspace] remove victim agent channel",
      () => r.agentChannels.delete(ow, c.agentChannel.agent_id, c.connection.id),
    ],
    [
      "[own workspace] install victim channel app",
      () =>
        r.connectSessions.create(own.sandbox.id, { target: { kind: "channel_app", app: c.app.id }, return_url: null }),
    ],
  ];
}

/** Every route class, aimed at `victim`'s real IDs, directly and through the attacker's own organization. */
export function attempts(
  r: ZupflowClient,
  own: Tenant,
  victim: Tenant,
  prepared: Prepared | null = null,
): [string, () => Promise<unknown>][] {
  const v = victim;
  const w = v.workspace.id;
  const callId = "call_031DCp7XSYxLgDmAT3Dc7r" as const;
  // Model providers, only where the target serves them (loadTenant found them then).
  const { connection, model } = v;
  const victimModelAttempts: [string, () => Promise<unknown>][] =
    connection && model
      ? [
          ["[victim org] list model connections", () => r.modelConnections.list(v.org)],
          [
            "[victim org] connect a model provider",
            () =>
              r.modelConnections.create(v.org, {
                environment: "sandbox",
                kind: "openai",
                label: "x",
                api_key: "sk-test-long-attacker-0000-xx",
              }),
          ],
          ["[victim org] get model connection", () => r.modelConnections.get(v.org, connection.id)],
          [
            "[victim org] rename model connection",
            () => r.modelConnections.update(v.org, connection.id, { label: "x" }),
          ],
          [
            "[victim org] replace model key",
            () => r.modelConnections.replaceKey(v.org, connection.id, { api_key: "sk-test-long-attacker-0000-xx" }),
          ],
          ["[victim org] delete model connection", () => r.modelConnections.delete(v.org, connection.id)],
          ["[victim org] provider models", () => r.modelConnections.providerModels(v.org, connection.id)],
          ["[victim org] list models", () => r.models.list(v.org)],
          [
            "[victim org] add model",
            () => r.models.create(v.org, { connection_id: connection.id, provider_model_id: model.provider_model_id }),
          ],
          ["[victim org] get model", () => r.models.get(v.org, model.id)],
          ["[victim org] rename model", () => r.models.update(v.org, model.id, { name: "Owned" })],
          ["[victim org] remove model", () => r.models.delete(v.org, model.id)],
          ["[victim org] default model", () => r.models.getDefault(v.org, model.environment)],
          ["[victim org] set default model", () => r.models.setDefault(v.org, model.environment, { model_id: null })],
        ]
      : [];
  // Memory types, only where the target serves them and the organization has one (loadTenant found it then).
  const { memoryType } = v;
  const victimMemoryAttempts: [string, () => Promise<unknown>][] = memoryType
    ? [
        ["[victim org] memory kinds", () => r.memoryKinds.list(v.org)],
        ["[victim org] list memory types", () => r.memoryTypes.list(v.org)],
        ["[victim org] make memory type", () => r.memoryTypes.create(v.org, { name: "Owned", kind: memoryType.kind })],
        ["[victim org] get memory type", () => r.memoryTypes.get(v.org, memoryType.id)],
        ["[victim org] rename memory type", () => r.memoryTypes.update(v.org, memoryType.id, { name: "Owned" })],
        ["[victim org] delete memory type", () => r.memoryTypes.delete(v.org, memoryType.id)],
        ["[victim org] default memory type", () => r.memoryTypes.getDefault(v.org)],
        ["[victim org] clear default memory type", () => r.memoryTypes.setDefault(v.org, { memory_type_id: null })],
      ]
    : [];
  const ownMemoryAttempts: [string, () => Promise<unknown>][] = memoryType
    ? [
        ["[own org] memory type via own org", () => r.memoryTypes.get(own.org, memoryType.id)],
        [
          "[own org] rename memory type via own org",
          () => r.memoryTypes.update(own.org, memoryType.id, { name: "Owned" }),
        ],
        ["[own org] delete memory type via own org", () => r.memoryTypes.delete(own.org, memoryType.id)],
      ]
    : [];
  // Memories, only where the target serves them and the victim's agent keeps one (loadTenant found it then).
  const { memory } = v;
  const victimMemoriesAttempts: [string, () => Promise<unknown>][] = memory
    ? [
        ["[victim workspace] list memories", () => r.memories.list(w, v.agent.id)],
        ["[victim workspace] get memory", () => r.memories.get(w, v.agent.id, memory.id)],
        ["[victim workspace] save memory", () => r.memories.create(w, v.agent.id, { text: "Owned" })],
        ["[victim workspace] change memory", () => r.memories.update(w, v.agent.id, memory.id, { text: "Owned" })],
        ["[victim workspace] forget memory", () => r.memories.delete(w, v.agent.id, memory.id)],
        ["[victim workspace] forget every memory", () => r.memories.deleteAll(w, v.agent.id)],
      ]
    : [];
  const ownMemoriesAttempts: [string, () => Promise<unknown>][] = memory
    ? [
        ["[own workspace] victim agent's memories", () => r.memories.list(own.workspace.id, v.agent.id)],
        ["[own workspace] get victim memory", () => r.memories.get(own.workspace.id, v.agent.id, memory.id)],
        // Through the attacker's Sandbox, so Production's read-only refusal can't answer first.
        [
          "[own workspace] save memory for victim agent",
          () => r.memories.create(own.sandbox.id, v.agent.id, { text: "Owned" }),
        ],
        [
          "[own workspace] change victim memory",
          () => r.memories.update(own.sandbox.id, v.agent.id, memory.id, { text: "Owned" }),
        ],
        ["[own workspace] forget victim memory", () => r.memories.delete(own.sandbox.id, v.agent.id, memory.id)],
        ["[own workspace] forget victim agent's memories", () => r.memories.deleteAll(own.sandbox.id, v.agent.id)],
        // The victim's memory under the attacker's own agent: the memory lookup alone.
        ...(prepared
          ? ([
              [
                "[own workspace] get victim memory as own agent's",
                () => r.memories.get(own.sandbox.id, prepared.agent, memory.id),
              ],
              [
                "[own workspace] change victim memory as own agent's",
                () => r.memories.update(own.sandbox.id, prepared.agent, memory.id, { text: "Owned" }),
              ],
              [
                "[own workspace] forget victim memory as own agent's",
                () => r.memories.delete(own.sandbox.id, prepared.agent, memory.id),
              ],
            ] as [string, () => Promise<unknown>][])
          : []),
      ]
    : [];
  const ownModelAttempts: [string, () => Promise<unknown>][] =
    connection && model
      ? [
          ["[own org] model connection via own org", () => r.modelConnections.get(own.org, connection.id)],
          [
            "[own org] rename model connection via own org",
            () => r.modelConnections.update(own.org, connection.id, { label: "Owned" }),
          ],
          [
            "[own org] replace model key via own org",
            () => r.modelConnections.replaceKey(own.org, connection.id, { api_key: "sk-test-long-attacker-0000-xx" }),
          ],
          ["[own org] delete model connection via own org", () => r.modelConnections.delete(own.org, connection.id)],
          ["[own org] provider models via own org", () => r.modelConnections.providerModels(own.org, connection.id)],
          [
            "[own org] add model from victim connection",
            () =>
              r.models.create(own.org, { connection_id: connection.id, provider_model_id: model.provider_model_id }),
          ],
          ["[own org] model via own org", () => r.models.get(own.org, model.id)],
          ["[own org] rename model via own org", () => r.models.update(own.org, model.id, { name: "Owned" })],
          ["[own org] remove model via own org", () => r.models.delete(own.org, model.id)],
        ]
      : [];
  return [
    // The victim's workspace.
    ["[victim workspace] get workspace", () => r.workspaces.get(w)],
    ["[victim workspace] rename workspace", () => r.workspaces.update(w, { name: "Owned" })],
    ["[victim workspace] delete workspace", () => r.workspaces.delete(w)],
    ["[victim workspace] list agents", () => r.agents.list(w)],
    [
      "[victim workspace] create agent",
      () => r.agents.create(w, { name: "x", description: "", model_id: v.agent.model_id, instructions: "" }),
    ],
    ["[victim workspace] get agent", () => r.agents.get(w, v.agent.id)],
    ["[victim workspace] pause agent", () => r.agents.update(w, v.agent.id, { status: "paused" })],
    ["[victim workspace] delete agent", () => r.agents.delete(w, v.agent.id)],
    ["[victim workspace] list grants", () => r.grants.list(w, v.agent.id)],
    [
      "[victim workspace] create grant",
      () => r.grants.create(w, v.agent.id, { installation_id: v.installation.id, tools: [], approval_required: [] }),
    ],
    [
      "[victim workspace] update grant",
      () => r.grants.update(w, v.agent.id, v.grant.id, { tools: [], approval_required: [] }),
    ],
    ["[victim workspace] delete grant", () => r.grants.delete(w, v.agent.id, v.grant.id)],
    ["[victim workspace] list runs", () => r.runs.list(w)],
    ["[victim workspace] start run", () => r.runs.create(w, v.agent.id, { input: "hi" })],
    ["[victim workspace] get run", () => r.runs.get(w, v.run.id)],
    ["[victim workspace] run events", () => r.runs.events(w, v.run.id)],
    ["[victim workspace] run attempts", () => r.runs.attempts(w, v.run.id)],
    ["[victim workspace] cancel run", () => r.runs.cancel(w, v.run.id)],
    [
      "[victim workspace] approve",
      () => r.runs.resolveApproval(w, v.run.id, { call_id: callId, decision: "approved" }),
    ],
    ["[victim workspace] list installations", () => r.installations.list(w)],
    ["[victim workspace] get installation", () => r.installations.get(w, v.installation.id)],
    ["[victim workspace] rename installation", () => r.installations.update(w, v.installation.id, { label: "Owned" })],
    ["[victim workspace] disconnect", () => r.installations.disconnect(w, v.installation.id)],
    ["[victim workspace] delete installation", () => r.installations.delete(w, v.installation.id)],
    ["[victim workspace] list installation tools", () => r.installations.tools(w, v.installation.id)],
    ["[victim workspace] refresh installation tools", () => r.installations.refreshTools(w, v.installation.id)],
    [
      "[victim workspace] accept tool change",
      () => r.installations.acceptToolChange(w, v.installation.id, { name: "x", latest_hash: "0".repeat(64) }),
    ],
    ["[victim workspace] list connect sessions", () => r.connectSessions.list(w)],
    ["[victim workspace] get connect session", () => r.connectSessions.get(w, v.session.id)],
    [
      "[victim workspace] create connect session",
      () =>
        r.connectSessions.create(w, {
          app_id: v.orgApp.id,
          intent: "create",
          label: "x",
          installation_id: null,
          return_url: null,
        }),
    ],
    ["[victim workspace] list workspace apps", () => r.workspaceApps.list(w)],
    ["[victim workspace] get workspace app", () => r.workspaceApps.get(w, v.workspaceApp.id)],
    ["[victim workspace] rename workspace app", () => r.workspaceApps.update(w, v.workspaceApp.id, { name: "Owned" })],
    ["[victim workspace] workspace app configuration", () => r.workspaceApps.getConfiguration(w, v.workspaceApp.id)],
    [
      "[victim workspace] set workspace app configuration",
      () => r.workspaceApps.updateConfiguration(w, v.workspaceApp.id, { mcp_server_url: null }),
    ],
    ["[victim workspace] available apps", () => r.workspaceApps.available(w)],
    ...victimMemoriesAttempts,
    // The victim's organization.
    ["[victim org] get organization", () => r.organizations.get(v.org)],
    ["[victim org] rename organization", () => r.organizations.update(v.org, { name: "Owned" })],
    ["[victim org] usage", () => r.organizations.usage(v.org, "production")],
    ["[victim org] list members", () => r.members.list(v.org)],
    ["[victim org] invite member", () => r.members.invite(v.org, { email: "x@attacker.example", role: "owner" })],
    ["[victim org] change member role", () => r.members.update(v.org, v.member.id, { role: "owner" })],
    ["[victim org] remove member", () => r.members.remove(v.org, v.member.id)],
    ["[victim org] list workspaces", () => r.workspaces.list(v.org)],
    [
      "[victim org] create workspace",
      () => r.workspaces.create(v.org, { name: "x", slug: "x-owned", environment: "sandbox", external_id: null }),
    ],
    ["[victim org] list org apps", () => r.organizationApps.list(v.org)],
    ["[victim org] get org app", () => r.organizationApps.get(v.org, v.orgApp.id)],
    ["[victim org] rename org app", () => r.organizationApps.update(v.org, v.orgApp.id, { name: "Owned" })],
    ["[victim org] org app configuration", () => r.organizationApps.getConfiguration(v.org, v.orgApp.id, "production")],
    [
      "[victim org] set org app configuration",
      () => r.organizationApps.updateConfiguration(v.org, v.orgApp.id, "production", { mcp_server_url: null }),
    ],
    ["[victim org] org app installations", () => r.organizationApps.installations(v.org, v.orgApp.id)],
    ["[victim org] org runs", () => r.organizationRuns.list(v.org)],
    ["[victim org] audit", () => r.audit.list(v.org)],
    ["[victim org] connect settings", () => r.connectSettings.get(v.org, "production")],
    [
      "[victim org] set connect settings",
      () => r.connectSettings.update(v.org, "production", { return_urls: [], allowed_origins: [] }),
    ],
    ["[victim org] tool policy", () => r.toolPolicy.get(v.org)],
    ["[victim org] set tool policy", () => r.toolPolicy.update(v.org, { mode: "manual", new_tool_level: "deny" })],
    ["[victim org] tool levels", () => r.toolPolicy.levels(v.org, v.orgApp.id)],
    [
      "[victim org] set tool levels",
      () => r.toolPolicy.setLevels(v.org, v.orgApp.id, { levels: [{ tool: "x", level: "allow" }] }),
    ],
    ["[victim org] list keys", () => r.apiKeys.list(v.org)],
    ["[victim org] create key", () => r.apiKeys.create(v.org, { name: "x", environment: "sandbox" })],
    ["[victim org] revoke key", () => r.apiKeys.revoke(v.org, v.key.id)],
    ["[victim org] list webhooks", () => r.webhooks.list(v.org)],
    ["[victim org] update webhook", () => r.webhooks.update(v.org, v.hook.id, { enabled: false })],
    ["[victim org] test webhook", () => r.webhooks.sendTest(v.org, v.hook.id)],
    ["[victim org] delete webhook", () => r.webhooks.delete(v.org, v.hook.id)],
    ...victimModelAttempts,
    ...victimMemoryAttempts,
    ...channelAttempts(r, own, v, prepared),
    // The victim's child IDs, through the attacker's own organization and workspace.
    ["[own org] org app via own org", () => r.organizationApps.get(own.org, v.orgApp.id)],
    [
      "[own org] org app config via own org",
      () => r.organizationApps.getConfiguration(own.org, v.orgApp.id, "production"),
    ],
    ["[own org] key via own org", () => r.apiKeys.revoke(own.org, v.key.id)],
    ["[own org] webhook via own org", () => r.webhooks.update(own.org, v.hook.id, { enabled: false })],
    ["[own org] webhook test via own org", () => r.webhooks.sendTest(own.org, v.hook.id)],
    ["[own org] delete webhook via own org", () => r.webhooks.delete(own.org, v.hook.id)],
    ["[own org] rename org app via own org", () => r.organizationApps.update(own.org, v.orgApp.id, { name: "Owned" })],
    [
      "[own org] set org app config via own org",
      () => r.organizationApps.updateConfiguration(own.org, v.orgApp.id, "production", { mcp_server_url: null }),
    ],
    ["[own org] org app installations via own org", () => r.organizationApps.installations(own.org, v.orgApp.id)],
    ["[own org] tool levels of victim app via own org", () => r.toolPolicy.levels(own.org, v.orgApp.id)],
    [
      "[own org] set tool levels of victim app via own org",
      () => r.toolPolicy.setLevels(own.org, v.orgApp.id, { levels: [{ tool: "x", level: "allow" }] }),
    ],
    ...ownModelAttempts,
    ...ownMemoryAttempts,
    ["[own org] member via own org", () => r.members.update(own.org, v.member.id, { role: "owner" })],
    ["[own org] remove member via own org", () => r.members.remove(own.org, v.member.id)],
    ["[own workspace] agent via own workspace", () => r.agents.get(own.workspace.id, v.agent.id)],
    [
      "[own workspace] pause agent via own workspace",
      () => r.agents.update(own.workspace.id, v.agent.id, { status: "paused" }),
    ],
    ["[own workspace] delete agent via own workspace", () => r.agents.delete(own.workspace.id, v.agent.id)],
    ["[own workspace] grants of victim agent", () => r.grants.list(own.workspace.id, v.agent.id)],
    [
      "[own workspace] grant to victim agent",
      () =>
        r.grants.create(own.workspace.id, v.agent.id, {
          installation_id: own.installation.id,
          tools: own.grant.tools.slice(0, 1),
          approval_required: [],
        }),
    ],
    [
      "[own workspace] update victim grant",
      () => r.grants.update(own.workspace.id, v.agent.id, v.grant.id, { tools: [], approval_required: [] }),
    ],
    ["[own workspace] delete victim grant", () => r.grants.delete(own.workspace.id, v.agent.id, v.grant.id)],
    // Through the attacker's Sandbox, so Production's read-only refusal can't answer first.
    ["[own workspace] run victim agent", () => r.runs.create(own.sandbox.id, v.agent.id, { input: "hi" })],
    ["[own workspace] cancel victim run", () => r.runs.cancel(own.workspace.id, v.run.id)],
    ["[own workspace] run via own workspace", () => r.runs.get(own.workspace.id, v.run.id)],
    ["[own workspace] run events via own workspace", () => r.runs.events(own.workspace.id, v.run.id)],
    ["[own workspace] run attempts via own workspace", () => r.runs.attempts(own.workspace.id, v.run.id)],
    ["[own workspace] installation via own workspace", () => r.installations.get(own.workspace.id, v.installation.id)],
    [
      "[own workspace] rename victim installation",
      () => r.installations.update(own.workspace.id, v.installation.id, { label: "Owned" }),
    ],
    [
      "[own workspace] disconnect victim installation",
      () => r.installations.disconnect(own.workspace.id, v.installation.id),
    ],
    ["[own workspace] delete victim installation", () => r.installations.delete(own.workspace.id, v.installation.id)],
    ["[own workspace] victim installation tools", () => r.installations.tools(own.workspace.id, v.installation.id)],
    [
      "[own workspace] accept victim tool change",
      () =>
        r.installations.acceptToolChange(own.workspace.id, v.installation.id, {
          name: "x",
          latest_hash: "0".repeat(64),
        }),
    ],
    // Through the attacker's Sandbox, so Production's read-only refusal can't answer first.
    [
      "[own workspace] refresh victim installation tools",
      () => r.installations.refreshTools(own.sandbox.id, v.installation.id),
    ],
    ["[own workspace] session via own workspace", () => r.connectSessions.get(own.workspace.id, v.session.id)],
    ["[own workspace] workspace app via own workspace", () => r.workspaceApps.get(own.workspace.id, v.workspaceApp.id)],
    [
      "[own workspace] rename victim workspace app",
      () => r.workspaceApps.update(own.workspace.id, v.workspaceApp.id, { name: "Owned" }),
    ],
    [
      "[own workspace] victim workspace app configuration",
      () => r.workspaceApps.getConfiguration(own.workspace.id, v.workspaceApp.id),
    ],
    [
      "[own workspace] set victim workspace app configuration",
      () => r.workspaceApps.updateConfiguration(own.workspace.id, v.workspaceApp.id, { mcp_server_url: null }),
    ],
    [
      "[own workspace] grant on victim installation",
      () =>
        r.grants.create(own.workspace.id, own.agent.id, {
          installation_id: v.installation.id,
          tools: own.grant.tools.slice(0, 1),
          approval_required: [],
        }),
    ],
    ["[own workspace] victim grant under own agent", () => r.grants.delete(own.workspace.id, own.agent.id, v.grant.id)],
    ...ownMemoriesAttempts,
    [
      "[own workspace] connect with victim app",
      () =>
        r.connectSessions.create(own.sandbox.id, {
          app_id: v.workspaceApp.id,
          intent: "create",
          label: "x",
          installation_id: null,
          return_url: null,
        }),
    ],
    [
      "[own org] connect with victim catalog app",
      () =>
        r.connectSessions.create(own.sandbox.id, {
          app_id: v.orgApp.id,
          intent: "create",
          label: "x",
          installation_id: null,
          return_url: null,
        }),
    ],
    [
      "[own workspace] reconnect victim installation",
      () =>
        r.connectSessions.create(own.sandbox.id, {
          app_id: own.orgApp.id,
          intent: "reconnect",
          label: "x",
          installation_id: v.installation.id,
          return_url: null,
        }),
    ],
  ];
}

export interface SealOptions {
  /** False for an attacker who may also use the victim organization's own routes. */
  victimOrgPaths?: boolean;
  /** Both tenants are workspaces of one organization: only the victim's IDs through the attacker's own workspace are attacks. */
  sameOrganization?: boolean;
}

/** Every attempt answers 404, and the victim reads the same state before and after. */
export async function expectSealed(
  attacker: ZupflowClient,
  own: Tenant,
  victim: Tenant,
  victimClient: ZupflowClient,
  { victimOrgPaths = true, sameOrganization = false }: SealOptions = {},
) {
  // The attacker's own objects are made first, so the victim's state is read after them.
  const prepared = await prepare(attacker, own);
  const before = await snapshotOf(victimClient, victim);
  for (const [what, attempt] of attempts(attacker, own, victim, prepared)) {
    if (!victimOrgPaths && what.startsWith("[victim org]")) continue;
    if (sameOrganization && !what.startsWith("[own workspace]")) continue;
    let answer: string = "succeeded";
    try {
      await attempt();
    } catch (error) {
      if (!(error instanceof ZupflowApiError)) throw error;
      answer = `${error.status} ${error.code}`;
    }
    expect(answer, what).toBe("404 not_found");
  }
  expect(await snapshotOf(victimClient, victim), "the victim's state after the attempts").toBe(before);
  // A workspace's own filter naming the victim's agent finds nothing, even within one organization.
  const byAgent = await attacker.runs.list(own.workspace.id, { agent_id: victim.agent.id, limit: 100 });
  expect(JSON.stringify(byAgent), "runs filtered by the victim's agent").not.toContain(victim.run.id);
  expect(byAgent.items).toEqual([]);
  // Filters naming the victim's workspace find nothing of it (within one organization, they rightly do).
  if (sameOrganization) return;
  // Nor does the attacker's Sandbox offer the victim's apps.
  const offered = JSON.stringify(await attacker.workspaceApps.available(own.sandbox.id));
  expect(offered).not.toContain(victim.orgApp.id);
  const filtered = JSON.stringify([
    await attacker.organizationRuns.list(own.org, { workspace_id: victim.workspace.id }),
    await attacker.audit.list(own.org, { workspace_id: victim.workspace.id }),
  ]);
  expect(filtered).not.toContain(victim.workspace.id);
  expect(filtered).not.toContain(victim.run.id);
}
