/**
 * Every endpoint of the Zupflow API: method, path, who may call it, what it
 * takes and what it answers. The OpenAPI document is generated from this
 * table, and the mock's contract tests check each response against it.
 */
import { z } from "zod";
import { idSchema } from "./ids";
import * as s from "./schemas";

export type Method = "get" | "post" | "put" | "patch" | "delete";

/**
 * Who may call a route: a Console member's session, an organization's API
 * key, hosted Connect, authorized by a session's reference alone, anyone
 * (`public`: no credential, and an answer that holds only public values), or
 * a channel provider delivering events (`provider`: authorized by its
 * signature over the request, checked with the receiving app's signing
 * secret before anything is read).
 */
export type Caller = "console" | "api_key" | "connect" | "public" | "provider";

export interface Route {
  operationId: string;
  method: Method;
  /** OpenAPI form: `/v1/workspaces/{ws}`. */
  path: string;
  summary: string;
  callers: readonly Caller[];
  params: Record<string, z.ZodType>;
  query?: z.ZodObject;
  body?: z.ZodType;
  /**
   * `data` is the response's `data`; `list` wraps it in an array; `paginated` adds `meta.pagination`.
   * `unwrapped` answers `data` as the whole body, in the caller's format, with no envelope: only for
   * a provider's callbacks.
   */
  response: {
    status: 200 | 201 | 202 | 204;
    data?: z.ZodType;
    list?: boolean;
    paginated?: boolean;
    unwrapped?: true;
  };
  /**
   * The response shows a secret once. Idempotency records that its key
   * completed but never saves the body, so a retry answers
   * `409 idempotency_key_completed` instead of showing the secret again.
   */
  showsSecretOnce?: true;
  /**
   * The response holds what people wrote (a memory's text), which is never
   * kept anywhere but where it's saved. Idempotency keeps only the ID of the
   * memory it saved, never the body, so a retry answers that memory as a read
   * shows it now, or `409 idempotency_key_completed` once it's forgotten, or
   * when its kind can't list memories.
   */
  answerNeverKept?: true;
}

const org = { org: idSchema("organization") };
const ws = { ws: idSchema("workspace") };
/** Hosted Connect's bearer secret: the random token at the end of a session's `url`, never its ID. */
const reference = z
  .string()
  .describe("The session's reference: the random token at the end of its `url`. Possession authorizes the page.");
const both: Caller[] = ["console", "api_key"];
const consoleOnly: Caller[] = ["console"];
const connect: Caller[] = ["connect"];
const anyone: Caller[] = ["public"];
const provider: Caller[] = ["provider"];

const ok = (data: z.ZodType, extra: Partial<Route["response"]> = {}) => ({ status: 200 as const, data, ...extra });
const created = (data: z.ZodType) => ({ status: 201 as const, data });
/** Accepted: a job finishes the work; read the object to follow it. */
const accepted = (data: z.ZodType) => ({ status: 202 as const, data });
const noContent = { status: 204 as const };

export const routes: readonly Route[] = [
  // Identity
  {
    operationId: "getSignInSettings",
    method: "get",
    path: "/v1/sign-in-settings",
    summary: "How the Console signs in: `local`, or `oidc` with the issuer and client ID",
    callers: anyone,
    params: {},
    response: ok(s.SignInSettings),
  },
  {
    operationId: "getViewer",
    method: "get",
    path: "/v1/me",
    summary: "The signed-in member and their organizations",
    callers: consoleOnly,
    params: {},
    response: ok(s.Viewer),
  },
  {
    operationId: "listInvitations",
    method: "get",
    path: "/v1/me/invitations",
    summary:
      "The signed-in person's own invitations, pending and expired, newest first: at most `INVITATION_LIST_LIMIT` (50), leaving out any expired more than `EXPIRED_INVITATION_SHOWN_DAYS` (30) days ago. `403 email_unverified` when the sign-in doesn't vouch for the user's address now (backend only: the mock doesn't simulate verification)",
    callers: consoleOnly,
    params: {},
    response: ok(s.Invitation, { list: true }),
  },
  {
    operationId: "acceptInvitation",
    method: "post",
    path: "/v1/me/invitations/{invitation}/accept",
    summary:
      "Join the invitation's organization with the invited role. Someone else's invitation, or one withdrawn (by an admin, or because its grantor can't grant it any more) or declined, is `404`; an accepted one `409 invitation_accepted`; an expired one `422 invitation_expired`; `403 email_unverified` as for the list (backend only)",
    callers: consoleOnly,
    params: { invitation: idSchema("member") },
    response: ok(s.Organization),
  },
  {
    operationId: "declineInvitation",
    method: "post",
    path: "/v1/me/invitations/{invitation}/decline",
    summary:
      "Decline an invitation, expired or not: it's withdrawn. Someone else's, or one already gone, is `404`; an accepted one `409 invitation_accepted`; `403 email_unverified` as for the list (backend only)",
    callers: consoleOnly,
    params: { invitation: idSchema("member") },
    response: noContent,
  },

  // Organizations
  {
    operationId: "createOrganization",
    method: "post",
    path: "/v1/organizations",
    summary: "Create an organization; the caller becomes its owner",
    callers: consoleOnly,
    params: {},
    body: s.CreateOrganizationInput,
    response: created(s.Organization),
  },
  {
    operationId: "getOrganization",
    method: "get",
    path: "/v1/organizations/{org}",
    summary: "An organization",
    callers: consoleOnly,
    params: org,
    response: ok(s.Organization),
  },
  {
    operationId: "updateOrganization",
    method: "patch",
    path: "/v1/organizations/{org}",
    summary: "Rename an organization",
    callers: consoleOnly,
    params: org,
    body: s.UpdateOrganizationInput,
    response: ok(s.Organization),
  },
  {
    operationId: "getUsage",
    method: "get",
    path: "/v1/organizations/{org}/usage",
    summary: "Runs, failures, tool calls and tokens per UTC day",
    callers: both,
    params: org,
    query: z.object({
      environment: s.Environment,
      days: z
        .number()
        .int()
        .optional()
        .describe("1 to 90 (default 14); values outside are clamped, and a non-integer means the default."),
    }),
    response: ok(s.UsageReport),
  },
  {
    operationId: "listMembers",
    method: "get",
    path: "/v1/organizations/{org}/members",
    summary: "Members and invitations",
    callers: consoleOnly,
    params: org,
    response: ok(s.Member, { list: true }),
  },
  {
    operationId: "inviteMember",
    method: "post",
    path: "/v1/organizations/{org}/members",
    summary:
      "Invite a member: an owner or admin, and an owner to invite an owner. Inviting an address whose invitation expired renews it, with this role and grantor",
    callers: consoleOnly,
    params: org,
    body: s.InviteMemberInput,
    response: created(s.Member),
  },
  {
    operationId: "updateMember",
    method: "patch",
    path: "/v1/organizations/{org}/members/{member}",
    summary:
      "Change a member's role. On an invitation, the owner changing it becomes its grantor; a member demoted loses the invitations they granted above what they can grant now",
    callers: consoleOnly,
    params: { ...org, member: idSchema("member") },
    body: s.UpdateMemberInput,
    response: ok(s.Member),
  },
  {
    operationId: "removeMember",
    method: "delete",
    path: "/v1/organizations/{org}/members/{member}",
    summary:
      "Remove a member or withdraw an invitation. Removing a member withdraws the invitations they granted; so does a demotion, for the roles they can't grant any more",
    callers: consoleOnly,
    params: { ...org, member: idSchema("member") },
    query: s.RemoveMemberQuery,
    response: noContent,
  },
  {
    operationId: "listOrganizationRuns",
    method: "get",
    path: "/v1/organizations/{org}/runs",
    summary: "Runs across the organization's workspaces, newest first",
    callers: both,
    params: org,
    query: s.OrganizationRunListQuery,
    response: ok(s.OrganizationRun, { list: true, paginated: true }),
  },
  {
    operationId: "listAuditEvents",
    method: "get",
    path: "/v1/organizations/{org}/audit-events",
    summary: "The audit log",
    callers: consoleOnly,
    params: org,
    query: s.AuditListQuery,
    response: ok(s.AuditEvent, { list: true, paginated: true }),
  },

  // Workspaces
  {
    operationId: "listWorkspaces",
    method: "get",
    path: "/v1/organizations/{org}/workspaces",
    summary: "Workspaces, searched and paged on the server",
    callers: both,
    params: org,
    query: s.WorkspaceListQuery,
    response: ok(s.Workspace, { list: true, paginated: true }),
  },
  {
    operationId: "createWorkspace",
    method: "post",
    path: "/v1/organizations/{org}/workspaces",
    summary: "Create a workspace in one environment",
    callers: both,
    params: org,
    body: s.CreateWorkspaceInput,
    response: created(s.Workspace),
  },
  {
    operationId: "getWorkspace",
    method: "get",
    path: "/v1/workspaces/{ws}",
    summary: "A workspace",
    callers: both,
    params: ws,
    response: ok(s.Workspace),
  },
  {
    operationId: "updateWorkspace",
    method: "patch",
    path: "/v1/workspaces/{ws}",
    summary: "Rename a workspace or change its External ID",
    callers: both,
    params: ws,
    body: s.UpdateWorkspaceInput,
    response: ok(s.Workspace),
  },
  {
    operationId: "deleteWorkspace",
    method: "delete",
    path: "/v1/workspaces/{ws}",
    summary: "Delete a workspace and everything in it",
    callers: both,
    params: ws,
    response: noContent,
  },

  // Organization apps
  {
    operationId: "listOrganizationApps",
    method: "get",
    path: "/v1/organizations/{org}/apps",
    summary: "The organization's app catalog",
    callers: both,
    params: org,
    response: ok(s.AppDefinition, { list: true }),
  },
  {
    operationId: "createOrganizationApp",
    method: "post",
    path: "/v1/organizations/{org}/apps",
    summary: "Add an app to the catalog",
    callers: both,
    params: org,
    body: s.CreateAppInput,
    response: created(s.AppDefinition),
  },
  {
    operationId: "getOrganizationApp",
    method: "get",
    path: "/v1/organizations/{org}/apps/{app}",
    summary: "A catalog app",
    callers: both,
    params: { ...org, app: idSchema("app") },
    response: ok(s.AppDefinition),
  },
  {
    operationId: "updateOrganizationApp",
    method: "patch",
    path: "/v1/organizations/{org}/apps/{app}",
    summary: "Rename or describe a catalog app, or set how it authenticates",
    callers: both,
    params: { ...org, app: idSchema("app") },
    body: s.UpdateAppInput,
    response: ok(s.AppDefinition),
  },
  {
    operationId: "getOrganizationAppConfiguration",
    method: "get",
    path: "/v1/organizations/{org}/apps/{app}/environments/{env}/configuration",
    summary: "A catalog app's client configuration in one environment",
    callers: both,
    params: { ...org, app: idSchema("app"), env: s.Environment },
    response: ok(s.ClientConfiguration),
  },
  {
    operationId: "updateOrganizationAppConfiguration",
    method: "put",
    path: "/v1/organizations/{org}/apps/{app}/environments/{env}/configuration",
    summary: "Set a catalog app's client configuration in one environment",
    callers: both,
    params: { ...org, app: idSchema("app"), env: s.Environment },
    body: s.UpdateConfigurationInput,
    response: ok(s.ClientConfiguration),
  },
  {
    operationId: "listOrganizationAppInstallations",
    method: "get",
    path: "/v1/organizations/{org}/apps/{app}/installations",
    summary: "Installations of a catalog app across workspaces",
    callers: both,
    params: { ...org, app: idSchema("app") },
    query: z.object({
      environment: s.Environment.optional(),
      cursor: z.string().optional(),
      limit: z
        .number()
        .int()
        .optional()
        .describe("Page size, 1 to 100 (default 25); values outside are clamped, and a non-integer means the default."),
    }),
    response: ok(s.AppInstallationRef, { list: true, paginated: true }),
  },

  // Tool permissions
  {
    operationId: "getToolPolicy",
    method: "get",
    path: "/v1/organizations/{org}/tool-policy",
    summary: "The organization's tool policy",
    callers: both,
    params: org,
    response: ok(s.ToolPolicy),
  },
  {
    operationId: "updateToolPolicy",
    method: "put",
    path: "/v1/organizations/{org}/tool-policy",
    summary: "Set the organization's tool policy; owners and admins",
    callers: consoleOnly,
    params: org,
    body: s.UpdateToolPolicyInput,
    response: ok(s.ToolPolicy),
  },
  {
    operationId: "listAppToolLevels",
    method: "get",
    path: "/v1/organizations/{org}/apps/{app}/tool-levels",
    summary: "The organization's levels for a catalog app's tools, a page at a time by name",
    callers: both,
    params: { ...org, app: idSchema("app") },
    query: s.PageQuery,
    response: ok(s.AppToolLevel, { list: true, paginated: true }),
  },
  {
    operationId: "updateAppToolLevels",
    method: "patch",
    path: "/v1/organizations/{org}/apps/{app}/tool-levels",
    summary: "Set levels for a catalog app's tools, by name; owners and admins",
    callers: consoleOnly,
    params: { ...org, app: idSchema("app") },
    body: s.UpdateAppToolLevelsInput,
    response: ok(s.AppToolLevel, { list: true }),
  },

  // Workspace apps
  {
    operationId: "listWorkspaceApps",
    method: "get",
    path: "/v1/workspaces/{ws}/apps",
    summary: "The workspace's own apps",
    callers: both,
    params: ws,
    response: ok(s.AppDefinition, { list: true }),
  },
  {
    operationId: "createWorkspaceApp",
    method: "post",
    path: "/v1/workspaces/{ws}/apps",
    summary: "Add an app only this workspace can use",
    callers: both,
    params: ws,
    body: s.CreateAppInput,
    response: created(s.AppDefinition),
  },
  {
    operationId: "getWorkspaceApp",
    method: "get",
    path: "/v1/workspaces/{ws}/apps/{app}",
    summary: "A workspace app",
    callers: both,
    params: { ...ws, app: idSchema("app") },
    response: ok(s.AppDefinition),
  },
  {
    operationId: "updateWorkspaceApp",
    method: "patch",
    path: "/v1/workspaces/{ws}/apps/{app}",
    summary: "Rename or describe a workspace app, or set how it authenticates",
    callers: both,
    params: { ...ws, app: idSchema("app") },
    body: s.UpdateAppInput,
    response: ok(s.AppDefinition),
  },
  {
    operationId: "getWorkspaceAppConfiguration",
    method: "get",
    path: "/v1/workspaces/{ws}/apps/{app}/configuration",
    summary: "A workspace app's client configuration",
    callers: both,
    params: { ...ws, app: idSchema("app") },
    response: ok(s.ClientConfiguration),
  },
  {
    operationId: "updateWorkspaceAppConfiguration",
    method: "put",
    path: "/v1/workspaces/{ws}/apps/{app}/configuration",
    summary: "Set a workspace app's client configuration",
    callers: both,
    params: { ...ws, app: idSchema("app") },
    body: s.UpdateConfigurationInput,
    response: ok(s.ClientConfiguration),
  },
  {
    operationId: "listAvailableApps",
    method: "get",
    path: "/v1/workspaces/{ws}/available-apps",
    summary: "Apps ready to install in this workspace",
    callers: both,
    params: ws,
    response: ok(s.AvailableApp, { list: true }),
  },

  // Installations
  {
    operationId: "listInstallations",
    method: "get",
    path: "/v1/workspaces/{ws}/installations",
    summary: "Connected accounts in a workspace",
    callers: both,
    params: ws,
    response: ok(s.Installation, { list: true }),
  },
  {
    operationId: "getInstallation",
    method: "get",
    path: "/v1/workspaces/{ws}/installations/{inst}",
    summary: "An installation",
    callers: both,
    params: { ...ws, inst: idSchema("installation") },
    response: ok(s.Installation),
  },
  {
    operationId: "updateInstallation",
    method: "patch",
    path: "/v1/workspaces/{ws}/installations/{inst}",
    summary: "Rename an installation",
    callers: both,
    params: { ...ws, inst: idSchema("installation") },
    body: s.UpdateInstallationInput,
    response: ok(s.Installation),
  },
  {
    operationId: "disconnectInstallation",
    method: "post",
    path: "/v1/workspaces/{ws}/installations/{inst}/disconnect",
    summary: "Stop using an installation; its grants are kept",
    callers: both,
    params: { ...ws, inst: idSchema("installation") },
    response: ok(s.Installation),
  },
  {
    operationId: "listInstallationTools",
    method: "get",
    path: "/v1/workspaces/{ws}/installations/{inst}/tools",
    summary: "Tools an installation's app listed, a page at a time by name",
    callers: both,
    params: { ...ws, inst: idSchema("installation") },
    query: s.PageQuery,
    response: ok(s.InstallationTool, { list: true, paginated: true }),
  },
  {
    operationId: "refreshInstallationTools",
    method: "post",
    path: "/v1/workspaces/{ws}/installations/{inst}/refresh-tools",
    summary: "List a connected installation's tools again",
    callers: both,
    params: { ...ws, inst: idSchema("installation") },
    response: ok(s.Installation),
  },
  {
    operationId: "acceptToolChange",
    method: "post",
    path: "/v1/workspaces/{ws}/installations/{inst}/accept-tool-change",
    summary: "Accept a changed tool's latest definition; owners and admins",
    callers: both,
    params: { ...ws, inst: idSchema("installation") },
    body: s.AcceptToolChangeInput,
    response: ok(s.InstallationTool),
  },
  {
    operationId: "deleteInstallation",
    method: "delete",
    path: "/v1/workspaces/{ws}/installations/{inst}",
    summary: "Delete an installation, its credential and its grants",
    callers: both,
    params: { ...ws, inst: idSchema("installation") },
    response: noContent,
  },

  // Connect sessions
  {
    operationId: "listConnectSessions",
    method: "get",
    path: "/v1/workspaces/{ws}/connect-sessions",
    summary: "A workspace's Connect sessions",
    callers: both,
    params: ws,
    response: ok(s.ConnectSession, { list: true }),
  },
  {
    operationId: "createConnectSession",
    method: "post",
    path: "/v1/workspaces/{ws}/connect-sessions",
    summary: "Start Connect; the response's url is the hosted page, shown once",
    callers: both,
    params: ws,
    body: s.CreateConnectSessionInput,
    response: created(s.CreatedConnectSession),
    showsSecretOnce: true,
  },
  {
    operationId: "getConnectSession",
    method: "get",
    path: "/v1/workspaces/{ws}/connect-sessions/{session}",
    summary: "A Connect session, for polling its outcome",
    callers: both,
    params: { ...ws, session: idSchema("connect_session") },
    response: ok(s.ConnectSession),
  },

  // Hosted Connect
  {
    operationId: "getHostedConnect",
    method: "get",
    path: "/v1/connect/sessions/{reference}",
    summary: "The hosted Connect page's session, by reference",
    callers: connect,
    params: { reference },
    response: ok(s.ConnectSession),
  },
  {
    operationId: "submitConnectCredentials",
    method: "post",
    path: "/v1/connect/sessions/{reference}/credentials",
    summary: "Submit a token app's credentials",
    callers: connect,
    params: { reference },
    body: s.SubmitConnectCredentialsInput,
    response: ok(s.ConnectResult),
  },
  {
    operationId: "authorizeConnect",
    method: "post",
    path: "/v1/connect/sessions/{reference}/authorize",
    summary: "Start an OAuth app's consent",
    callers: connect,
    params: { reference },
    response: ok(s.AuthorizeConnectResult),
    // The authorization URL carries the reference, and on the backend the session-bound OAuth state.
    showsSecretOnce: true,
  },
  {
    operationId: "cancelConnect",
    method: "post",
    path: "/v1/connect/sessions/{reference}/cancel",
    summary: "Cancel a Connect session",
    callers: connect,
    params: { reference },
    response: ok(s.ConnectSession),
  },

  // Agents and grants
  {
    operationId: "listAgents",
    method: "get",
    path: "/v1/workspaces/{ws}/agents",
    summary: "A workspace's agents",
    callers: both,
    params: ws,
    response: ok(s.Agent, { list: true }),
  },
  {
    operationId: "createAgent",
    method: "post",
    path: "/v1/workspaces/{ws}/agents",
    summary: "Create an agent",
    callers: both,
    params: ws,
    body: s.CreateAgentInput,
    response: created(s.Agent),
  },
  {
    operationId: "getAgent",
    method: "get",
    path: "/v1/workspaces/{ws}/agents/{agent}",
    summary: "An agent",
    callers: both,
    params: { ...ws, agent: idSchema("agent") },
    response: ok(s.Agent),
  },
  {
    operationId: "updateAgent",
    method: "patch",
    path: "/v1/workspaces/{ws}/agents/{agent}",
    summary: "Change an agent, or pause it",
    callers: both,
    params: { ...ws, agent: idSchema("agent") },
    body: s.UpdateAgentInput,
    response: ok(s.Agent),
  },
  {
    operationId: "deleteAgent",
    method: "delete",
    path: "/v1/workspaces/{ws}/agents/{agent}",
    summary: "Delete an agent, its grants and its memories",
    callers: both,
    params: { ...ws, agent: idSchema("agent") },
    response: noContent,
  },
  {
    operationId: "listGrants",
    method: "get",
    path: "/v1/workspaces/{ws}/agents/{agent}/grants",
    summary: "An agent's grants",
    callers: both,
    params: { ...ws, agent: idSchema("agent") },
    response: ok(s.AgentGrant, { list: true }),
  },
  {
    operationId: "createGrant",
    method: "post",
    path: "/v1/workspaces/{ws}/agents/{agent}/grants",
    summary: "Grant an agent tools of one installation",
    callers: both,
    params: { ...ws, agent: idSchema("agent") },
    body: s.CreateGrantInput,
    response: created(s.AgentGrant),
  },
  {
    operationId: "updateGrant",
    method: "patch",
    path: "/v1/workspaces/{ws}/agents/{agent}/grants/{grant}",
    summary: "Change a grant's tools and approvals",
    callers: both,
    params: { ...ws, agent: idSchema("agent"), grant: idSchema("grant") },
    body: s.UpdateGrantInput,
    response: ok(s.AgentGrant),
  },
  {
    operationId: "deleteGrant",
    method: "delete",
    path: "/v1/workspaces/{ws}/agents/{agent}/grants/{grant}",
    summary: "Revoke a grant",
    callers: both,
    params: { ...ws, agent: idSchema("agent"), grant: idSchema("grant") },
    response: noContent,
  },

  // Runs
  {
    operationId: "startRun",
    method: "post",
    path: "/v1/workspaces/{ws}/agents/{agent}/runs",
    summary: "Start a run on the agent's model, or its environment's default. With neither, `422 model_not_configured`",
    callers: both,
    params: { ...ws, agent: idSchema("agent") },
    body: s.CreateRunInput,
    response: created(s.Run),
  },
  {
    operationId: "listRuns",
    method: "get",
    path: "/v1/workspaces/{ws}/runs",
    summary: "A workspace's runs, newest first",
    callers: both,
    params: ws,
    query: s.RunListQuery,
    response: ok(s.Run, { list: true, paginated: true }),
  },
  {
    operationId: "getRun",
    method: "get",
    path: "/v1/workspaces/{ws}/runs/{run}",
    summary: "A run",
    callers: both,
    params: { ...ws, run: idSchema("run") },
    response: ok(s.Run),
  },
  {
    operationId: "listRunEvents",
    method: "get",
    path: "/v1/workspaces/{ws}/runs/{run}/events",
    summary: "A run's timeline, in order",
    callers: both,
    params: { ...ws, run: idSchema("run") },
    query: z.object({ after: z.number().int().optional() }),
    response: ok(s.RunEvent, { list: true }),
  },
  {
    operationId: "listRunAttempts",
    method: "get",
    path: "/v1/workspaces/{ws}/runs/{run}/attempts",
    summary:
      "The requests a run sent its model, oldest first by turn and attempt, each with what the provider counted for its answer. Their usage sums to the run's. A malformed cursor, or one from another run, is `400 validation_failed`",
    callers: both,
    params: { ...ws, run: idSchema("run") },
    query: s.PageQuery,
    response: ok(s.ModelAttempt, { list: true, paginated: true }),
  },
  {
    operationId: "cancelRun",
    method: "post",
    path: "/v1/workspaces/{ws}/runs/{run}/cancel",
    summary: "Cancel a run",
    callers: both,
    params: { ...ws, run: idSchema("run") },
    response: ok(s.Run),
  },
  {
    operationId: "resolveApproval",
    method: "post",
    path: "/v1/workspaces/{ws}/runs/{run}/approvals",
    summary: "Record a decision your product made; API keys only",
    callers: ["api_key"],
    params: { ...ws, run: idSchema("run") },
    body: s.ResolveApprovalInput,
    response: ok(s.Run),
  },

  // Model providers (decisions 0049, 0050). Organization-scoped and bound to
  // one environment each: an API key reads and changes only its own
  // environment's (another environment's is `404`; creating in one is
  // `422 environment_mismatch`). Every member reads; owners, admins and API
  // keys change them.
  {
    operationId: "listModelConnections",
    method: "get",
    path: "/v1/organizations/{org}/model-connections",
    summary: "The organization's model provider connections, oldest first",
    callers: both,
    params: org,
    query: s.ModelConnectionListQuery,
    response: ok(s.ModelConnection, { list: true }),
  },
  {
    operationId: "createModelConnection",
    method: "post",
    path: "/v1/organizations/{org}/model-connections",
    summary:
      "Connect a model provider in one environment with an API key, checked with the provider first (`422 invalid_api_key`; `501 model_providers_not_configured` when the deployment reaches no model providers)",
    callers: both,
    params: org,
    body: s.CreateModelConnectionInput,
    response: created(s.ModelConnection),
  },
  {
    operationId: "getModelConnection",
    method: "get",
    path: "/v1/organizations/{org}/model-connections/{connection}",
    summary: "A model provider connection",
    callers: both,
    params: { ...org, connection: idSchema("model_connection") },
    response: ok(s.ModelConnection),
  },
  {
    operationId: "updateModelConnection",
    method: "patch",
    path: "/v1/organizations/{org}/model-connections/{connection}",
    summary: "Rename a model provider connection",
    callers: both,
    params: { ...org, connection: idSchema("model_connection") },
    body: s.UpdateModelConnectionInput,
    response: ok(s.ModelConnection),
  },
  {
    operationId: "replaceModelConnectionKey",
    method: "put",
    path: "/v1/organizations/{org}/model-connections/{connection}/api-key",
    summary:
      "Replace a connection's API key with a new version, checked with the provider first (`422 invalid_api_key`, keeping the old one; `501 model_providers_not_configured` when the deployment reaches no model providers). `409 key_changed` when another request replaced the key meanwhile: nothing changes, and the connection shows the newer key",
    callers: both,
    params: { ...org, connection: idSchema("model_connection") },
    body: s.ReplaceModelConnectionKeyInput,
    response: ok(s.ModelConnection),
  },
  {
    operationId: "deleteModelConnection",
    method: "delete",
    path: "/v1/organizations/{org}/model-connections/{connection}",
    summary:
      "Delete a connection, its key and its models. Refused while one of its models is the environment's default or an agent's (`409 model_in_use`, naming them)",
    callers: both,
    params: { ...org, connection: idSchema("model_connection") },
    response: noContent,
  },
  {
    operationId: "listProviderModels",
    method: "get",
    path: "/v1/organizations/{org}/model-connections/{connection}/provider-models",
    summary:
      "Search the models the connection's provider lists for its key, a page at a time. `422 invalid_api_key` when the provider refuses the key; `501 model_providers_not_configured` when the deployment reaches no model providers",
    callers: both,
    params: { ...org, connection: idSchema("model_connection") },
    query: s.ProviderModelListQuery,
    response: ok(s.ProviderModel, { list: true, paginated: true }),
  },
  {
    operationId: "listModels",
    method: "get",
    path: "/v1/organizations/{org}/models",
    summary: "Models the organization added, by name, searched and paged on the server",
    callers: both,
    params: org,
    query: s.ModelListQuery,
    response: ok(s.Model, { list: true, paginated: true }),
  },
  {
    operationId: "createModel",
    method: "post",
    path: "/v1/organizations/{org}/models",
    summary: "Add a model from a connection, in the connection's environment",
    callers: both,
    params: org,
    body: s.CreateModelInput,
    response: created(s.Model),
  },
  {
    operationId: "getModel",
    method: "get",
    path: "/v1/organizations/{org}/models/{model}",
    summary: "A model",
    callers: both,
    params: { ...org, model: idSchema("model") },
    response: ok(s.Model),
  },
  {
    operationId: "updateModel",
    method: "patch",
    path: "/v1/organizations/{org}/models/{model}",
    summary: "Rename a model",
    callers: both,
    params: { ...org, model: idSchema("model") },
    body: s.UpdateModelInput,
    response: ok(s.Model),
  },
  {
    operationId: "deleteModel",
    method: "delete",
    path: "/v1/organizations/{org}/models/{model}",
    summary:
      "Remove a model. Refused while it is the environment's default or an agent's (`409 model_in_use`, naming them)",
    callers: both,
    params: { ...org, model: idSchema("model") },
    response: noContent,
  },
  {
    operationId: "getDefaultModel",
    method: "get",
    path: "/v1/organizations/{org}/default-models/{env}",
    summary: "The model agents in one environment run on unless they override it",
    callers: both,
    params: { ...org, env: s.Environment },
    response: ok(s.DefaultModel),
  },
  {
    operationId: "updateDefaultModel",
    method: "put",
    path: "/v1/organizations/{org}/default-models/{env}",
    summary: "Choose an environment's default model, or none",
    callers: both,
    params: { ...org, env: s.Environment },
    body: s.UpdateDefaultModelInput,
    response: ok(s.DefaultModel),
  },

  // Memory: the kinds a server serves, the organization's memory types and
  // its default type. Organization-wide, one set for both environments. Every
  // member and API key reads them; owners and admins change them, from the
  // Console only.
  {
    operationId: "listMemoryKinds",
    method: "get",
    path: "/v1/organizations/{org}/memory-kinds",
    summary: "The memory kinds this server serves, by key",
    callers: both,
    params: org,
    response: ok(s.MemoryKind, { list: true }),
  },
  {
    operationId: "listMemoryTypes",
    method: "get",
    path: "/v1/organizations/{org}/memory-types",
    summary: "The organization's memory types, by name, paged on the server",
    callers: both,
    params: org,
    query: s.PageQuery,
    response: ok(s.MemoryType, { list: true, paginated: true }),
  },
  {
    operationId: "createMemoryType",
    method: "post",
    path: "/v1/organizations/{org}/memory-types",
    summary:
      "Create a memory type, a kind set up for the organization: owners and admins, from the Console. `422 unknown_memory_kind` (`fields.kind`) for a kind this server doesn't serve, `422 invalid_memory_settings` (`fields.settings.<key>`) for settings it refuses, `409 memory_type_name_taken`",
    callers: consoleOnly,
    params: org,
    body: s.CreateMemoryTypeInput,
    response: created(s.MemoryType),
  },
  {
    operationId: "getMemoryType",
    method: "get",
    path: "/v1/organizations/{org}/memory-types/{memory_type}",
    summary: "A memory type",
    callers: both,
    params: { ...org, memory_type: idSchema("memory_type") },
    response: ok(s.MemoryType),
  },
  {
    operationId: "updateMemoryType",
    method: "patch",
    path: "/v1/organizations/{org}/memory-types/{memory_type}",
    summary:
      "Rename a memory type, or change its settings or writes: owners and admins, from the Console. Refused as for creating",
    callers: consoleOnly,
    params: { ...org, memory_type: idSchema("memory_type") },
    body: s.UpdateMemoryTypeInput,
    response: ok(s.MemoryType),
  },
  {
    operationId: "deleteMemoryType",
    method: "delete",
    path: "/v1/organizations/{org}/memory-types/{memory_type}",
    summary:
      "Delete a memory type: owners and admins, from the Console. Refused while it is the organization's default or an agent's (`409 memory_type_in_use`, naming them). Its memories, in every workspace, are forgotten with it, without a `memory.forgotten` for each. A channel session kept on it keeps none of what it recalled: a run under way keeps the recall it started with, a run that then starts with the messages that waited for it recalls nothing, and the next message to find the session idle starts its next run under a new `session_id`, with the agent's memory as it is then",
    callers: consoleOnly,
    params: { ...org, memory_type: idSchema("memory_type") },
    response: noContent,
  },
  {
    operationId: "getDefaultMemoryType",
    method: "get",
    path: "/v1/organizations/{org}/default-memory-type",
    summary: "The memory type agents on the default use",
    callers: both,
    params: org,
    response: ok(s.DefaultMemoryType),
  },
  {
    operationId: "updateDefaultMemoryType",
    method: "put",
    path: "/v1/organizations/{org}/default-memory-type",
    summary: "Choose the organization's default memory type, or none: owners and admins, from the Console",
    callers: consoleOnly,
    params: org,
    body: s.UpdateDefaultMemoryTypeInput,
    response: ok(s.DefaultMemoryType),
  },

  // What an agent remembers in one workspace. Every member and API key reads
  // it; owners, admins and developers change it from the Console, in Sandbox
  // only (`403 console_read_only_in_production`), and API keys from the
  // customer's product. Another agent's, workspace's or organization's memory
  // is `404`. A memory's type's kind says what people can do with it
  // (`MemoryKind.manage`): what it can't is `422 memory_kind_unsupported`.
  // Listing or saving in a type of a kind this server doesn't serve is
  // `422 memory_kind_not_served`; by its ID, such a memory is `404`, as a
  // server finds a memory through the kinds it serves.
  {
    operationId: "listMemories",
    method: "get",
    path: "/v1/workspaces/{ws}/agents/{agent}/memories",
    summary:
      "An agent's memories in one memory type, newest first, paged on the server: every one it keeps there, those saved in a direct conversation too. `422 unknown_memory_type` (`fields.memory_type`) for a type that isn't the organization's; a cursor the list didn't issue is `400 validation_failed` (`fields.cursor`)",
    callers: both,
    params: { ...ws, agent: idSchema("agent") },
    query: s.MemoryListQuery,
    response: ok(s.Memory, { list: true, paginated: true }),
  },
  {
    operationId: "createMemory",
    method: "post",
    path: "/v1/workspaces/{ws}/agents/{agent}/memories",
    summary:
      "Save a memory for the agent: owners, admins and developers, from the Console in Sandbox only, and API keys. Its origin is the caller. `422 memory_off` when the body names no type and the agent has none; `422 unknown_memory_type` (`fields.memory_type_id`), also for a type deleted while it saves, `422 invalid_memory_text` (`fields.text`), `422 memory_full` at the type's `max_notes`. With no type named, the agent's own type deleted while it saves is found once more, and the memory saved in the type the agent has then; deleted again, it's `422 unknown_memory_type` without `fields`. Sends `memory.saved`; audited as `memory.saved`. Its answer holds the memory's text, so an idempotency key keeps only the memory's ID: a retry answers the memory as it is now, and `409 idempotency_key_completed` once it's forgotten, or when its kind's `manage` doesn't let people list memories",
    callers: both,
    params: { ...ws, agent: idSchema("agent") },
    body: s.CreateMemoryInput,
    response: created(s.Memory),
    answerNeverKept: true,
  },
  {
    operationId: "getMemory",
    method: "get",
    path: "/v1/workspaces/{ws}/agents/{agent}/memories/{memory}",
    summary:
      "A memory of the agent, in whichever of its types keeps it: what a webhook names, as it is now. Forgotten, it's `404`",
    callers: both,
    params: { ...ws, agent: idSchema("agent"), memory: idSchema("memory") },
    response: ok(s.Memory),
  },
  {
    operationId: "updateMemory",
    method: "patch",
    path: "/v1/workspaces/{ws}/agents/{agent}/memories/{memory}",
    summary:
      "Change a memory's text: owners, admins and developers, from the Console in Sandbox only, and API keys. The memory is found first (`404`), then its kind's `manage` checked, then the text kept as for saving (`422 invalid_memory_text`, `fields.text`). Its origin becomes the caller; sends `memory.updated`, audited as `memory.updated`. Every channel session of the agent in the workspace, on the memory's type, that may recall it (for a memory saved in a direct conversation, that conversation's only) reads its recall anew at its next run, so none recalls the old text again; a run under way keeps the recall it started with. The text it holds already changes nothing: not its `updated_at` or origin, and nothing is sent, audited or read anew",
    callers: both,
    params: { ...ws, agent: idSchema("agent"), memory: idSchema("memory") },
    body: s.UpdateMemoryInput,
    response: ok(s.Memory),
  },
  {
    operationId: "deleteMemory",
    method: "delete",
    path: "/v1/workspaces/{ws}/agents/{agent}/memories/{memory}",
    summary:
      "Forget a memory: owners, admins and developers, from the Console in Sandbox only, and API keys. The memory is found first (`404`), then its kind's `manage` checked. Sends `memory.forgotten`; audited as `memory.forgotten`. Every channel session of the agent in the workspace, on the memory's type, that may recall it (for a memory saved in a direct conversation, that conversation's only) reads its recall anew at its next run, so none recalls the memory again; a run under way keeps the recall it started with",
    callers: both,
    params: { ...ws, agent: idSchema("agent"), memory: idSchema("memory") },
    response: noContent,
  },
  {
    operationId: "deleteMemories",
    method: "delete",
    path: "/v1/workspaces/{ws}/agents/{agent}/memories",
    summary:
      "Forget everything the agent keeps in the workspace, in every memory type of a kind this server serves, whatever the kind's `manage` says: an erasure, for owners, admins and developers, from the Console in Sandbox only, and API keys. Each type's memories go a hundred at a time, oldest first: each hundred sends a `memory.forgotten` for each memory and is audited once, as `agent.memory_forgotten` naming the type and how many. An erasure that fails partway has still forgotten the hundreds before; asking again forgets the rest. As each hundred goes, every channel session of the agent in the workspace, on that type, that may recall one of them (for memories saved in a direct conversation, that conversation's only) reads its recall anew at its next run; a run under way keeps the recall it started with",
    callers: both,
    params: { ...ws, agent: idSchema("agent") },
    response: noContent,
  },

  // Developer settings
  {
    operationId: "getConnectSettings",
    method: "get",
    path: "/v1/organizations/{org}/connect-settings/{env}",
    summary: "Connect's return URLs and origins in one environment",
    callers: both,
    params: { ...org, env: s.Environment },
    response: ok(s.ConnectSettings),
  },
  {
    operationId: "updateConnectSettings",
    method: "put",
    path: "/v1/organizations/{org}/connect-settings/{env}",
    summary: "Set Connect's return URLs and origins in one environment",
    callers: both,
    params: { ...org, env: s.Environment },
    body: s.UpdateConnectSettingsInput,
    response: ok(s.ConnectSettings),
  },
  {
    operationId: "listApiKeys",
    method: "get",
    path: "/v1/organizations/{org}/api-keys",
    summary: "API keys",
    callers: consoleOnly,
    params: org,
    response: ok(s.ApiKey, { list: true }),
  },
  {
    operationId: "createApiKey",
    method: "post",
    path: "/v1/organizations/{org}/api-keys",
    summary: "Create an API key; the secret is shown once",
    callers: consoleOnly,
    params: org,
    body: s.CreateApiKeyInput,
    response: created(s.CreatedApiKey),
    showsSecretOnce: true,
  },
  {
    operationId: "revokeApiKey",
    method: "post",
    path: "/v1/organizations/{org}/api-keys/{key}/revoke",
    summary: "Revoke an API key",
    callers: consoleOnly,
    params: { ...org, key: idSchema("api_key") },
    response: ok(s.ApiKey),
  },
  {
    operationId: "listWebhooks",
    method: "get",
    path: "/v1/organizations/{org}/webhooks",
    summary: "Webhook endpoints",
    callers: both,
    params: org,
    response: ok(s.WebhookEndpoint, { list: true }),
  },
  {
    operationId: "createWebhook",
    method: "post",
    path: "/v1/organizations/{org}/webhooks",
    summary: "Add a webhook endpoint; the signing secret is shown once",
    callers: both,
    params: org,
    body: s.CreateWebhookEndpointInput,
    response: created(s.CreatedWebhookEndpoint),
    showsSecretOnce: true,
  },
  {
    operationId: "updateWebhook",
    method: "patch",
    path: "/v1/organizations/{org}/webhooks/{hook}",
    summary: "Change a webhook endpoint",
    callers: both,
    params: { ...org, hook: idSchema("webhook_endpoint") },
    body: s.UpdateWebhookEndpointInput,
    response: ok(s.WebhookEndpoint),
  },
  {
    operationId: "rollWebhookSecret",
    method: "post",
    path: "/v1/organizations/{org}/webhooks/{hook}/roll-secret",
    summary:
      "Roll an endpoint's signing secret, returning the new secret once. Owners, admins and an API key for the endpoint's environment may roll, including disabled endpoints and Production. The previous secret remains valid for 24 hours; deliveries carry signatures for both secrets over the same timestamp and body until then. previous_signing_secret_expires_at is null at or after the deadline. A second roll during overlap is `409 rotation_in_progress`, even with a fresh idempotency key. Replaying a successful key is `409 idempotency_key_completed` and never returns the secret again. A missing or foreign endpoint is `404`. Records webhook.secret_rolled against the existing webhook endpoint, with no workspace and the endpoint's environment.",
    callers: both,
    params: { ...org, hook: idSchema("webhook_endpoint") },
    response: ok(s.CreatedWebhookEndpoint),
    showsSecretOnce: true,
  },
  {
    operationId: "deleteWebhook",
    method: "delete",
    path: "/v1/organizations/{org}/webhooks/{hook}",
    summary: "Delete a webhook endpoint",
    callers: both,
    params: { ...org, hook: idSchema("webhook_endpoint") },
    response: noContent,
  },
  {
    operationId: "listWebhookDeliveries",
    method: "get",
    path: "/v1/organizations/{org}/webhooks/{hook}/deliveries",
    summary:
      "An endpoint's deliveries, newest first by creation time and ID. Every member may read; an API key reads only its environment. Unknown state/event_type or a missing, foreign or other-environment workspace filter matches nothing. A malformed cursor, or one from another endpoint or set of filters, is `400 validation_failed`.",
    callers: both,
    params: { ...org, hook: idSchema("webhook_endpoint") },
    query: s.WebhookDeliveryListQuery,
    response: ok(s.WebhookDeliverySummary, { list: true, paginated: true }),
  },
  {
    operationId: "getWebhookDelivery",
    method: "get",
    path: "/v1/organizations/{org}/webhooks/{hook}/deliveries/{delivery}",
    summary:
      "A delivery and its lean event. A missing, foreign or wrong-endpoint delivery is `404`. Older deliveries may have incomplete attempt history; response bodies, request headers and signatures are never returned.",
    callers: both,
    params: { ...org, hook: idSchema("webhook_endpoint"), delivery: idSchema("webhook_delivery") },
    response: ok(s.WebhookDeliveryDetail),
  },
  {
    operationId: "listWebhookDeliveryAttempts",
    method: "get",
    path: "/v1/organizations/{org}/webhooks/{hook}/deliveries/{delivery}/attempts",
    summary:
      "A delivery's recorded attempts, oldest first by number. A malformed cursor or one from another delivery is `400 validation_failed`. Historical summary-only attempts are not fabricated.",
    callers: both,
    params: { ...org, hook: idSchema("webhook_endpoint"), delivery: idSchema("webhook_delivery") },
    query: s.PageQuery,
    response: ok(s.WebhookDeliveryAttempt, { list: true, paginated: true }),
  },
  {
    operationId: "resendWebhookDelivery",
    method: "post",
    path: "/v1/organizations/{org}/webhooks/{hook}/deliveries/{delivery}/resend",
    summary:
      "Queue a new pending delivery of the original event, preserving its ID and body and leaving the source history unchanged. Owners, admins and an API key for the endpoint's environment may resend, including in Production. The new delivery starts with zero attempts and the normal retry budget. A pending source (including an in-flight send) is `409 delivery_pending`, a disabled endpoint `409 webhook_disabled`, and one no longer subscribed `409 webhook_not_subscribed`; webhook.test is exempt from subscriptions. A missing, foreign or wrong-endpoint delivery is `404`. Normal POST idempotency applies. Records webhook.delivery_resent against the new webhook_delivery, attributed to the event's workspace and environment.",
    callers: both,
    params: { ...org, hook: idSchema("webhook_endpoint"), delivery: idSchema("webhook_delivery") },
    response: created(s.WebhookDeliverySummary),
  },
  {
    operationId: "testWebhook",
    method: "post",
    path: "/v1/organizations/{org}/webhooks/{hook}/test",
    summary: "Send a test delivery",
    callers: both,
    params: { ...org, hook: idSchema("webhook_endpoint") },
    response: ok(s.WebhookDelivery),
  },
  // Channels. Workspace-scoped, except tool levels and settings (the
  // organization's). An API key reads and changes only its own environment's
  // workspaces (another's is `404`).
  {
    operationId: "listChannelProviders",
    method: "get",
    path: "/v1/workspaces/{ws}/channel-providers",
    summary:
      "The channel providers this deployment reaches, so the workspace can link teams there. Linking a team of a provider that isn't listed answers `501 channel_providers_not_configured`",
    callers: both,
    params: ws,
    response: ok(s.AvailableChannelProvider, { list: true }),
  },
  {
    operationId: "listChannelAppManagers",
    method: "get",
    path: "/v1/workspaces/{ws}/channel-app-managers",
    summary: "The workspace's linked teams, newest first",
    callers: both,
    params: ws,
    query: s.PageQuery,
    response: ok(s.ChannelAppManager, { list: true, paginated: true }),
  },
  {
    operationId: "createChannelAppManager",
    method: "post",
    path: "/v1/workspaces/{ws}/channel-app-managers",
    summary:
      "Link a team with a configuration token, so Zupflow can create apps for the workspace's agents there. Developers and API keys; the Console can't in Production (`403 console_read_only_in_production`). A token the provider refuses is `422 invalid_configuration_token`; a provider whose apps Zupflow doesn't make (`custom`) is `422 provider_not_managed`; a provider this deployment doesn't reach (see `listChannelProviders`) is `501 channel_providers_not_configured`",
    callers: both,
    params: ws,
    body: s.CreateChannelAppManagerInput,
    response: created(s.ChannelAppManager),
  },
  {
    operationId: "getChannelAppManager",
    method: "get",
    path: "/v1/workspaces/{ws}/channel-app-managers/{manager}",
    summary: "A linked team",
    callers: both,
    params: { ...ws, manager: idSchema("channel_app_manager") },
    response: ok(s.ChannelAppManager),
  },
  {
    operationId: "updateChannelAppManager",
    method: "patch",
    path: "/v1/workspaces/{ws}/channel-app-managers/{manager}",
    summary:
      "Replace a linked team's tokens; it's `active` again. Developers and API keys; the Console can't in Production",
    callers: both,
    params: { ...ws, manager: idSchema("channel_app_manager") },
    body: s.UpdateChannelAppManagerInput,
    response: ok(s.ChannelAppManager),
  },
  {
    operationId: "deleteChannelAppManager",
    method: "delete",
    path: "/v1/workspaces/{ws}/channel-app-managers/{manager}",
    summary:
      "Unlink a team and forget its tokens. Refused while it has apps that aren't deleted, or deleted apps not yet removed at the provider (its tokens remove them; pasting new ones retries): `409 in_use`",
    callers: both,
    params: { ...ws, manager: idSchema("channel_app_manager") },
    response: noContent,
  },
  {
    operationId: "listChannelApps",
    method: "get",
    path: "/v1/workspaces/{ws}/channel-apps",
    summary: "The workspace's generated apps, newest first; deleted ones aren't listed",
    callers: both,
    params: ws,
    query: s.ChannelAppListQuery,
    response: ok(s.ChannelApp, { list: true, paginated: true }),
  },
  {
    operationId: "createChannelApp",
    method: "post",
    path: "/v1/workspaces/{ws}/channel-apps",
    summary:
      "Make an agent's own app in a linked team. Answers `202` with the app `creating`; a job makes it with the provider. Developers and API keys; the Console can't in Production",
    callers: both,
    params: ws,
    body: s.CreateChannelAppInput,
    response: accepted(s.ChannelApp),
  },
  {
    operationId: "getChannelApp",
    method: "get",
    path: "/v1/workspaces/{ws}/channel-apps/{app}",
    summary: "A generated app; a deleted one is `404`",
    callers: both,
    params: { ...ws, app: idSchema("channel_app") },
    response: ok(s.ChannelApp),
  },
  {
    operationId: "deleteChannelApp",
    method: "delete",
    path: "/v1/workspaces/{ws}/channel-apps/{app}",
    summary:
      "Remove an agent's app: its token is revoked and the provider's app deleted, its connection disconnected and the agent's channel on it removed",
    callers: both,
    params: { ...ws, app: idSchema("channel_app") },
    response: noContent,
  },
  {
    operationId: "listChannelConnections",
    method: "get",
    path: "/v1/workspaces/{ws}/channel-connections",
    summary: "The workspace's channel connections, newest first",
    callers: both,
    params: ws,
    query: s.ChannelConnectionListQuery,
    response: ok(s.ChannelConnection, { list: true, paginated: true }),
  },
  {
    operationId: "createChannelConnection",
    method: "post",
    path: "/v1/workspaces/{ws}/channel-connections",
    summary:
      "Register your own chat as a `custom` connection for one agent: connected at once, with the agent's channel at its defaults, and its signing secret shown once. Developers and API keys; the Console can't in Production (`403 console_read_only_in_production`). `422 insecure_url` for a delivery URL that isn't `https://`; `409 channel_connection_exists` while the agent has a live `custom` connection to that team",
    callers: both,
    params: ws,
    body: s.CreateChannelConnectionInput,
    response: created(s.CreatedChannelConnection),
    showsSecretOnce: true,
  },
  {
    operationId: "getChannelConnection",
    method: "get",
    path: "/v1/workspaces/{ws}/channel-connections/{channel_connection}",
    summary: "A channel connection",
    callers: both,
    params: { ...ws, channel_connection: idSchema("channel_connection") },
    response: ok(s.ChannelConnection),
  },
  {
    operationId: "updateChannelConnection",
    method: "patch",
    path: "/v1/workspaces/{ws}/channel-connections/{channel_connection}",
    summary: "Rename a channel connection, or set its handler",
    callers: both,
    params: { ...ws, channel_connection: idSchema("channel_connection") },
    body: s.UpdateChannelConnectionInput,
    response: ok(s.ChannelConnection),
  },
  {
    operationId: "deleteChannelConnection",
    method: "delete",
    path: "/v1/workspaces/{ws}/channel-connections/{channel_connection}",
    summary:
      "Disconnect: the token is revoked, and the connection, its conversations, messages and agent channel removed. Its app waits for a new install. A provider this deployment doesn't reach can't revoke the token: `501 channel_providers_not_configured`, and nothing is removed",
    callers: both,
    params: { ...ws, channel_connection: idSchema("channel_connection") },
    response: noContent,
  },
  {
    operationId: "listChannelConversations",
    method: "get",
    path: "/v1/workspaces/{ws}/channel-connections/{channel_connection}/conversations",
    summary: "The conversations a connection has seen messages in, most recent first; `q` searches names",
    callers: both,
    params: { ...ws, channel_connection: idSchema("channel_connection") },
    query: s.ChannelConversationListQuery,
    response: ok(s.ChannelConversation, { list: true, paginated: true }),
  },
  {
    operationId: "listChannelMessages",
    method: "get",
    path: "/v1/workspaces/{ws}/channel-connections/{channel_connection}/conversations/{conversation}/messages",
    summary: "A conversation's messages, newest first; `thread` keeps one thread's",
    callers: both,
    params: {
      ...ws,
      channel_connection: idSchema("channel_connection"),
      conversation: idSchema("channel_conversation"),
    },
    query: s.ChannelMessageListQuery,
    response: ok(s.ChannelMessage, { list: true, paginated: true }),
  },
  {
    operationId: "receiveChannelConnectionEvent",
    method: "post",
    path: "/v1/workspaces/{ws}/channel-connections/{channel_connection}/events",
    summary:
      "What your chat sends a `custom` connection: a message created, edited or deleted. Answers `202`; a new message the agent should answer starts or joins its run in the thread's session. A message is recorded once per conversation and message ID (`duplicate: true` after). API keys only (`403 api_key_required` for the Console); after the body is checked (`400`), a connection of another provider is `409 not_custom_connection`, a disconnected one `409 channel_connection_disconnected`. A body over 64 KiB is `413`",
    callers: ["api_key"],
    params: { ...ws, channel_connection: idSchema("channel_connection") },
    body: s.ChannelConnectionEvent,
    response: accepted(s.ChannelConnectionEventResult),
  },
  {
    operationId: "listAgentChannels",
    method: "get",
    path: "/v1/workspaces/{ws}/agents/{agent}/channels",
    summary: "An agent's channels: one per connection of its own apps",
    callers: both,
    params: { ...ws, agent: idSchema("agent") },
    response: ok(s.AgentChannel, { list: true }),
  },
  {
    operationId: "putAgentChannel",
    method: "put",
    path: "/v1/workspaces/{ws}/agents/{agent}/channels/{channel_connection}",
    summary: "Set an agent's channel on one of its own connections, creating it if it isn't there",
    callers: both,
    params: { ...ws, agent: idSchema("agent"), channel_connection: idSchema("channel_connection") },
    body: s.PutAgentChannelInput,
    response: ok(s.AgentChannel),
  },
  {
    operationId: "deleteAgentChannel",
    method: "delete",
    path: "/v1/workspaces/{ws}/agents/{agent}/channels/{channel_connection}",
    summary: "Stop an agent answering on a connection; the connection stays",
    callers: both,
    params: { ...ws, agent: idSchema("agent"), channel_connection: idSchema("channel_connection") },
    response: noContent,
  },
  {
    operationId: "listChannelToolLevels",
    method: "get",
    path: "/v1/organizations/{org}/channel-tool-levels",
    summary: "The organization's level for every channel tool, by provider",
    callers: both,
    params: org,
    response: ok(s.ChannelToolLevel, { list: true }),
  },
  {
    operationId: "updateChannelToolLevels",
    method: "put",
    path: "/v1/organizations/{org}/channel-tool-levels",
    summary: "Set channel tool levels: owners and admins, from the Console",
    callers: consoleOnly,
    params: org,
    body: s.UpdateChannelToolLevelsInput,
    response: ok(s.ChannelToolLevel, { list: true }),
  },
  {
    operationId: "getChannelSettings",
    method: "get",
    path: "/v1/organizations/{org}/channel-settings",
    summary: "The organization's conversation breaker and message retention",
    callers: both,
    params: org,
    response: ok(s.ChannelSettings),
  },
  {
    operationId: "updateChannelSettings",
    method: "put",
    path: "/v1/organizations/{org}/channel-settings",
    summary: "Set the conversation breaker and message retention: owners and admins, from the Console",
    callers: consoleOnly,
    params: org,
    body: s.UpdateChannelSettingsInput,
    response: ok(s.ChannelSettings),
  },
  {
    operationId: "receiveChannelEvent",
    method: "post",
    path: "/channels/inbound/{inbound_ref}",
    summary:
      "Where a provider delivers one app's events. Slack signs each request (`X-Slack-Signature`, `X-Slack-Request-Timestamp`) with the app's signing secret: an unknown reference, a bad signature or a timestamp more than five minutes off is `401`, before anything is stored. A delivery seen before (by its event ID) is answered again without effect. Not idempotency-keyed: the provider's event ID is the key",
    callers: provider,
    params: {
      inbound_ref: z
        .string()
        .describe("The app's inbound reference: 32 random characters, set when the app is made. Not an ID."),
    },
    body: s.ChannelInboundEvent,
    response: { status: 200, data: s.ChannelInboundAnswer, unwrapped: true },
  },
];

/** The route a request hits, by method and concrete path (`/v1/workspaces/ws_…`). */
export function matchRoute(method: string, pathname: string): Route | undefined {
  const m = method.toLowerCase();
  return routes.find((route) => {
    if (route.method !== m) return false;
    const pattern = new RegExp(`^${route.path.replace(/\{[^}]+\}/g, "[^/]+")}$`);
    return pattern.test(pathname);
  });
}

/** The schema a successful response's `data` must match, or `undefined` for 204. */
export function responseDataSchema(route: Route): z.ZodType | undefined {
  const { data, list } = route.response;
  if (!data) return undefined;
  return list ? z.array(data) : data;
}
