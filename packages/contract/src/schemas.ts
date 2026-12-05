/**
 * The Zupflow API contract: every request and response, as one zod schema
 * each. TypeScript types are inferred from these, and `openapi.json` is
 * generated from them; the mock is checked against them at runtime and the
 * backend must serve them exactly.
 *
 * Every field is `snake_case`, every instant an ISO 8601 UTC string, every
 * Zupflow ID a prefixed opaque string (see `ids.ts`). A schema with an `id`
 * in its metadata becomes a named component in the OpenAPI document.
 */
import { z } from "zod";
import { AnyIdSchema, idSchema } from "./ids";
import { registry } from "./registry";

function named<T extends z.ZodType>(id: string, schema: T): T {
  registry.add(schema, { id });
  return schema;
}
/** An instant: ISO 8601 in UTC, ending in `Z`. */
const instant = named("Instant", z.iso.datetime());

// ---------------------------------------------------------------------------
// Envelope

export const Pagination = named(
  "Pagination",
  z.object({ next_cursor: z.string().nullable(), total: z.number().int().nullable() }),
);
export type Pagination = z.infer<typeof Pagination>;

export const Meta = named("Meta", z.object({ pagination: Pagination.nullable() }));
export type Meta = z.infer<typeof Meta>;

export const ApiErrorBody = named(
  "Error",
  z.object({
    /** Stable lowercase machine code. Branch on this, never on `message`. */
    code: z.string(),
    message: z.string(),
    /** Field-level validation failures, keyed by `snake_case` field name. */
    fields: z.record(z.string(), z.string()).nullable(),
  }),
);
export type ApiErrorBody = z.infer<typeof ApiErrorBody>;

/** Every response: exactly one of `data` and `error` is set. */
export interface Envelope<T> {
  data: T | null;
  meta: Meta | null;
  error: ApiErrorBody | null;
}

// ---------------------------------------------------------------------------
// Enums

export const ENVIRONMENTS = ["sandbox", "production"] as const;
export const Environment = named("Environment", z.enum(ENVIRONMENTS));
export type Environment = z.infer<typeof Environment>;

/** App kind. Only `"mcp"` is supported; future values are undefined. */
export const APP_KINDS = ["mcp"] as const;
export const AppKind = z.enum(APP_KINDS);
export type AppKind = z.infer<typeof AppKind>;

export const AppOwnerScope = z.enum(["organization", "workspace"]);
export type AppOwnerScope = z.infer<typeof AppOwnerScope>;
/**
 * `oauth2`: the organization registers its own OAuth client with the
 * provider. `mcp_oauth`: the MCP server's authorization server is discovered
 * and Zupflow registers a client with it. `token`: the user pastes a token.
 */
export const AuthType = z.enum(["oauth2", "mcp_oauth", "token"]);
export type AuthType = z.infer<typeof AuthType>;
export const ConfigurationStatus = z.enum(["unconfigured", "incomplete", "ready"]);
export type ConfigurationStatus = z.infer<typeof ConfigurationStatus>;
/** `viewer` is read-only: it sees what a developer sees and changes nothing. */
export const MemberRole = z.enum(["owner", "admin", "developer", "viewer"]);
export type MemberRole = z.infer<typeof MemberRole>;
export const MemberStatus = z.enum(["active", "invited"]);
export type MemberStatus = z.infer<typeof MemberStatus>;
export const ToolEffect = z.enum(["read", "write", "destructive"]);
export type ToolEffect = z.infer<typeof ToolEffect>;
export const InstallationStatus = z.enum(["connected", "reconnect_required", "disconnected"]);
export type InstallationStatus = z.infer<typeof InstallationStatus>;
export const AgentStatus = z.enum(["active", "paused"]);
export type AgentStatus = z.infer<typeof AgentStatus>;

export const RUN_STATUSES = ["queued", "running", "waiting_for_approval", "completed", "failed", "cancelled"] as const;
export const RunStatus = z.enum(RUN_STATUSES);
export type RunStatus = z.infer<typeof RunStatus>;
export const TERMINAL_RUN_STATUSES: readonly RunStatus[] = ["completed", "failed", "cancelled"];

export const ConnectIntent = z.enum(["create", "reconnect"]);
export type ConnectIntent = z.infer<typeof ConnectIntent>;
export const ConnectSessionStatus = z.enum(["pending", "completed", "expired", "cancelled", "failed"]);
export type ConnectSessionStatus = z.infer<typeof ConnectSessionStatus>;

/**
 * The communication channels an agent can be reached on. A registry, like
 * model providers: adding one is an entry here and a provider on the server.
 * `custom` is a chat your own product runs: it registers a connection for
 * one agent through the API, sends its messages to Zupflow and receives the
 * agent's at its own delivery URL.
 */
export const CHANNEL_PROVIDERS = ["slack", "custom"] as const;
export const ChannelProvider = named("ChannelProvider", z.enum(CHANNEL_PROVIDERS));
export type ChannelProvider = z.infer<typeof ChannelProvider>;
/** Each channel provider's name, as people know it. */
export const CHANNEL_PROVIDER_NAMES: Record<ChannelProvider, string> = { slack: "Slack", custom: "Custom chat" };
/**
 * The providers whose apps Zupflow makes and installs itself: only these are
 * linked as teams, given apps and named by channel Connect sessions. Any
 * other answers `422 provider_not_managed` there.
 */
export const MANAGED_CHANNEL_PROVIDERS = ["slack"] as const satisfies readonly ChannelProvider[];
export type ManagedChannelProvider = (typeof MANAGED_CHANNEL_PROVIDERS)[number];
/** Whether Zupflow makes and installs this provider's apps. */
export function isManagedChannelProvider(provider: ChannelProvider): provider is ManagedChannelProvider {
  return (MANAGED_CHANNEL_PROVIDERS as readonly ChannelProvider[]).includes(provider);
}

// ---------------------------------------------------------------------------
// Console sign-in (decision 0020)

/** `local`: no sign-in. Every Console request is the server's one built-in owner. */
export const LocalSignIn = named("LocalSignIn", z.object({ mode: z.literal("local") }));
export type LocalSignIn = z.infer<typeof LocalSignIn>;

/**
 * `oidc`: sign in at any OpenID Connect provider (authorization code with
 * PKCE) and send its ID token as the bearer; the API verifies it.
 */
export const OidcSignIn = named(
  "OidcSignIn",
  z.object({
    mode: z.literal("oidc"),
    /** The provider's issuer: the `iss` of its ID tokens, and where its discovery document lives. */
    issuer: z.url(),
    /** The Console's client ID at the provider: the audience of the ID tokens the API accepts. */
    client_id: z.string().min(1),
  }),
);
export type OidcSignIn = z.infer<typeof OidcSignIn>;

/** How the Console signs in to this API. Public values only: anyone may read them. */
export const SignInSettings = named("SignInSettings", z.discriminatedUnion("mode", [LocalSignIn, OidcSignIn]));
export type SignInSettings = z.infer<typeof SignInSettings>;

// ---------------------------------------------------------------------------
// Identity and organizations

export const User = named(
  "User",
  z.object({ id: idSchema("user"), name: z.string(), email: z.email(), avatar_url: z.url().nullable() }),
);
export type User = z.infer<typeof User>;

export const OrganizationSetup = named(
  "OrganizationSetup",
  z.object({
    has_app: z.boolean(),
    has_ready_configuration: z.boolean(),
    has_workspace: z.boolean(),
    has_api_key: z.boolean(),
    has_installation: z.boolean(),
    has_agent: z.boolean(),
    has_run: z.boolean(),
  }),
);
export type OrganizationSetup = z.infer<typeof OrganizationSetup>;

export const Organization = named(
  "Organization",
  z.object({
    id: idSchema("organization"),
    name: z.string(),
    slug: z.string(),
    /** The caller's role in this organization. */
    role: MemberRole,
    created_at: instant,
    setup: OrganizationSetup,
  }),
);
export type Organization = z.infer<typeof Organization>;

export const Viewer = named("Viewer", z.object({ user: User, organizations: z.array(Organization) }));
export type Viewer = z.infer<typeof Viewer>;

export const CreateOrganizationInput = z.object({ name: z.string(), slug: z.string() });
export type CreateOrganizationInput = z.infer<typeof CreateOrganizationInput>;
export const UpdateOrganizationInput = z.object({ name: z.string().optional(), slug: z.string().optional() });
export type UpdateOrganizationInput = z.infer<typeof UpdateOrganizationInput>;

export const Member = named(
  "Member",
  z.object({
    id: idSchema("member"),
    organization_id: idSchema("organization"),
    user: User,
    role: MemberRole,
    status: MemberStatus,
    invited_at: instant,
    /** When an invitation stops being accepted: `INVITATION_TTL_DAYS` after `invited_at`. Null once active. */
    expires_at: instant.nullable(),
    joined_at: instant.nullable(),
    last_active_at: instant.nullable(),
  }),
);
export type Member = z.infer<typeof Member>;

/**
 * How long an invitation can be accepted after it was sent. An expired one
 * can still be declined, and inviting the same address again renews it.
 */
export const INVITATION_TTL_DAYS = 7;
/** `GET /v1/me/invitations` lists at most this many, newest first. */
export const INVITATION_LIST_LIMIT = 50;
/** An invitation expired longer ago than this is left out of `GET /v1/me/invitations`. */
export const EXPIRED_INVITATION_SHOWN_DAYS = 30;

/** `expired`: past `expires_at`, so it can't be accepted any more. */
export const InvitationStatus = z.enum(["pending", "expired"]);
export type InvitationStatus = z.infer<typeof InvitationStatus>;

/**
 * An invitation to the signed-in person. Click to accept (decided 2026-10-10):
 * Nobody joins an organization without accepting; signing in with an invited
 * address joins nothing by itself. Only the person whose verified email was
 * invited ever sees it.
 *
 * An invitation grants only what its grantor (`invited_by`, or whoever last
 * changed its role) can still grant: an owner or admin, and an owner for an
 * owner invitation. Once the grantor is removed or demoted below that, it's
 * withdrawn, exactly as if an admin had cancelled it.
 */
export const Invitation = named(
  "Invitation",
  z.object({
    /** The membership it becomes once accepted. */
    id: idSchema("member"),
    organization: named(
      "InvitationOrganization",
      z.object({ id: idSchema("organization"), name: z.string(), slug: z.string() }),
    ),
    /** The role accepting grants. */
    role: MemberRole,
    /** Who sent it, or last changed its role: the grantor. */
    invited_by: named("Inviter", z.object({ name: z.string(), email: z.email() })),
    status: InvitationStatus,
    invited_at: instant,
    expires_at: instant,
  }),
);
export type Invitation = z.infer<typeof Invitation>;

export const InviteMemberInput = z.object({ email: z.string(), role: MemberRole });
export type InviteMemberInput = z.infer<typeof InviteMemberInput>;
export const UpdateMemberInput = z.object({ role: MemberRole });
export const RemoveMemberQuery = z.object({
  status: z
    .enum(["invited"])
    .optional()
    .describe(
      "`invited`: withdraw an invitation only. One accepted in the meantime is left alone, and answers `409 invitation_accepted`.",
    ),
});
export type RemoveMemberQuery = z.infer<typeof RemoveMemberQuery>;
export type UpdateMemberInput = z.infer<typeof UpdateMemberInput>;

// ---------------------------------------------------------------------------
// Workspaces

export const WorkspaceStats = named(
  "WorkspaceStats",
  z.object({ agents: z.number().int(), installations: z.number().int(), runs_last_24h: z.number().int() }),
);
export type WorkspaceStats = z.infer<typeof WorkspaceStats>;

const workspaceFields = {
  id: idSchema("workspace"),
  organization_id: idSchema("organization"),
  name: z.string(),
  slug: z.string(),
  /** Fixed at creation. Changing it requires a designed migration. */
  environment: Environment,
  /**
   * This customer's ID in your platform (your tenant or account ID), so your
   * backend can find the workspace. Searchable; never used for authorization.
   */
  external_id: z.string().nullable(),
  created_at: instant,
  stats: WorkspaceStats,
};
export const Workspace = named("Workspace", z.object(workspaceFields));
export type Workspace = z.infer<typeof Workspace>;

/** The workspace fields shown beside resources listed across workspaces. */
export const WorkspaceRef = named(
  "WorkspaceRef",
  z.object({
    id: workspaceFields.id,
    name: workspaceFields.name,
    slug: workspaceFields.slug,
    environment: workspaceFields.environment,
  }),
);
export type WorkspaceRef = z.infer<typeof WorkspaceRef>;

export const WorkspaceListQuery = z.object({
  environment: Environment.optional(),
  /** Matches name, slug or `external_id`. */
  q: z.string().optional(),
  /** `name` (default) or `activity`: most runs in the last 24 hours first. */
  sort: z.enum(["name", "activity"]).optional(),
  cursor: z.string().optional(),
  limit: z
    .number()
    .int()
    .optional()
    .describe("Page size, 1 to 100 (default 25); values outside are clamped, and a non-integer means the default."),
});
export type WorkspaceListQuery = z.infer<typeof WorkspaceListQuery>;

export const CreateWorkspaceInput = z.object({
  name: z.string(),
  slug: z.string(),
  environment: Environment,
  external_id: z.string().nullable(),
});
export type CreateWorkspaceInput = z.infer<typeof CreateWorkspaceInput>;
export const UpdateWorkspaceInput = z.object({
  name: z.string().optional(),
  external_id: z.string().nullable().optional(),
});
export type UpdateWorkspaceInput = z.infer<typeof UpdateWorkspaceInput>;

// ---------------------------------------------------------------------------
// Apps

export const AppIcon = named(
  "AppIcon",
  z.object({
    /** One or two characters drawn on the tile. */
    glyph: z.string(),
    /** Hex color of the tile. */
    color: z.string(),
  }),
);
export type AppIcon = z.infer<typeof AppIcon>;

export const OAuthScope = z.object({ name: z.string(), description: z.string() });
export type OAuthScope = z.infer<typeof OAuthScope>;

export const OAuthAuthTemplate = named(
  "OAuthAuthTemplate",
  z.object({
    type: z.literal("oauth2"),
    /** `null` when not set. */
    authorize_url: z.url().nullable(),
    /** `null` when not set. */
    token_url: z.url().nullable(),
    /**
     * Trusted authorization-server issuer, preserved exactly. When set, every
     * callback must send the same `iss` (RFC 9207), including error responses.
     * Omitted or null accepts legacy responses without `iss` only. Public
     * HTTPS, with no credentials, query, fragment or whitespace.
     */
    issuer: z.url().nullable().optional(),
    /** Scopes offered to environment configurations. */
    available_scopes: z.array(OAuthScope),
    pkce: z.boolean(),
    /** Read-only endpoint that identifies the connected account. */
    identity_url: z.url().nullable(),
  }),
);
export type OAuthAuthTemplate = z.infer<typeof OAuthAuthTemplate>;

/**
 * Sign-in through the MCP server: its authorization server and endpoints are
 * discovered when a user signs in, and a client is registered with it once
 * per organization, app and environment (a workspace app's, per workspace).
 * Nothing to configure but the server's URL.
 */
export const McpOAuthAuthTemplate = named(
  "McpOAuthAuthTemplate",
  z.object({
    type: z.literal("mcp_oauth"),
    /** Scopes asked for at sign-in. Empty asks for the server's default. */
    scopes: z.array(OAuthScope),
    /**
     * Read-only endpoint that identifies the connected account. It must share
     * the MCP server's origin (scheme, host and port), so the token stays with
     * the server it was issued for: a template naming another is refused
     * (`422 identity_off_server`), and so is a sign-in after a configuration
     * moved the server away from it. Without one, the account is anonymous,
     * named from the token's subject when it says one; a reconnect whose
     * token names another subject fails with `account_mismatch`, and one
     * without a subject on either side keeps the account it had.
     */
    identity_url: z.url().nullable(),
  }),
);
export type McpOAuthAuthTemplate = z.infer<typeof McpOAuthAuthTemplate>;

export const TokenInput = z.object({
  key: z.string(),
  label: z.string(),
  secret: z.boolean(),
  help: z.string().nullable(),
  placeholder: z.string().nullable(),
  /** Optional regular expression the value must match. */
  pattern: z.string().nullable(),
});
export type TokenInput = z.infer<typeof TokenInput>;

export const TokenPlacement = z.object({ location: z.literal("header"), name: z.string(), prefix: z.string() });
export type TokenPlacement = z.infer<typeof TokenPlacement>;

export const TokenAuthTemplate = named(
  "TokenAuthTemplate",
  z.object({
    type: z.literal("token"),
    inputs: z.array(TokenInput),
    placement: TokenPlacement,
    /** Safe, read-only request used to verify a credential; `null` when not set. */
    verify_url: z.url().nullable(),
    instructions: z.string(),
    docs_url: z.url().nullable(),
  }),
);
export type TokenAuthTemplate = z.infer<typeof TokenAuthTemplate>;

export const AuthTemplate = named(
  "AuthTemplate",
  z.discriminatedUnion("type", [OAuthAuthTemplate, McpOAuthAuthTemplate, TokenAuthTemplate]),
);
export type AuthTemplate = z.infer<typeof AuthTemplate>;

export const ToolDefinition = named(
  "ToolDefinition",
  z.object({ name: z.string(), title: z.string(), description: z.string(), effect: ToolEffect }),
);
export type ToolDefinition = z.infer<typeof ToolDefinition>;

export const ConfigurationSummary = named(
  "ConfigurationSummary",
  z.object({
    environment: Environment,
    status: ConfigurationStatus,
    version: z.number().int(),
    updated_at: instant.nullable(),
  }),
);
export type ConfigurationSummary = z.infer<typeof ConfigurationSummary>;

/**
 * An app's key: snake case, 1 to 24 characters, starting with a letter
 * (`taskboard`, `google_workspace`).
 */
export const AppKey = named(
  "AppKey",
  z
    .string()
    .min(1)
    .max(24)
    .regex(/^[a-z][a-z0-9]*(_[a-z0-9]+)*$/),
);
export type AppKey = z.infer<typeof AppKey>;

export const AppDefinition = named(
  "App",
  z.object({
    id: idSchema("app"),
    organization_id: idSchema("organization"),
    /** `null` for an organization app; the owning workspace for a workspace app. */
    owner_workspace_id: idSchema("workspace").nullable(),
    owner_scope: AppOwnerScope,
    kind: AppKind,
    name: z.string(),
    /** Fixed once the app is created. Starts every tool name a model is offered. */
    key: AppKey,
    description: z.string(),
    icon: AppIcon,
    auth: AuthTemplate,
    tools: z.array(ToolDefinition),
    version: z.number().int(),
    /**
     * Organization apps carry both environments. A workspace app carries only
     * its workspace's environment.
     */
    configurations: z.array(ConfigurationSummary),
    installation_count: z.number().int(),
    created_at: instant,
    updated_at: instant,
  }),
);
export type AppDefinition = z.infer<typeof AppDefinition>;

export const CreateAppInput = z.object({
  kind: AppKind,
  name: z.string(),
  /**
   * Unique across the organization: its catalog and every workspace's apps
   * share one key space (`409 app_key_taken`, which never says where the key
   * is used). It can't be changed later.
   */
  key: z.string(),
  description: z.string(),
  auth_type: AuthType,
});
export type CreateAppInput = z.infer<typeof CreateAppInput>;
export const UpdateAppInput = z.object({
  name: z.string().optional(),
  description: z.string().optional(),
  /**
   * Replaces the app's authentication template, whole. Its `type` must be
   * the app's own (`422 auth_type_immutable`). URLs must be public HTTPS
   * (`422 insecure_url`, `422 destination_not_allowed`); a scope a
   * configuration still requests can't be removed (`409 scope_in_use`). An
   * `mcp_oauth` identity URL must be on each configured MCP server
   * (`422 identity_off_server`).
   * Input patterns use a small grammar both the browser and the server read
   * alike. A catalog app's template is shared by both environments, so an API
   * key can't send this field there (`403 console_only`). Raises the app's
   * `version`.
   */
  auth: AuthTemplate.optional(),
});
export type UpdateAppInput = z.infer<typeof UpdateAppInput>;

export const SecretState = named(
  "SecretState",
  z.object({ set: z.boolean(), last4: z.string().nullable(), updated_at: instant.nullable() }),
);
export type SecretState = z.infer<typeof SecretState>;

export const OAuthClientSettings = z.object({
  client_id: z.string().nullable(),
  client_secret: SecretState,
  /** Fixed provider callback registered with the provider. Server-derived. */
  redirect_uri: z.url(),
  scopes: z.array(z.string()),
});
export type OAuthClientSettings = z.infer<typeof OAuthClientSettings>;

export const McpSettings = z.object({ server_url: z.url().nullable(), transport: z.literal("streamable_http") });
export type McpSettings = z.infer<typeof McpSettings>;

export const ClientConfiguration = named(
  "ClientConfiguration",
  z.object({
    app_id: idSchema("app"),
    environment: Environment,
    status: ConfigurationStatus,
    version: z.number().int(),
    mcp: McpSettings,
    /**
     * Present only when the app's authentication type is `oauth2`. An
     * `mcp_oauth` app has no client to configure: it is ready once it has a
     * server URL.
     */
    oauth: OAuthClientSettings.nullable(),
    /** Fields still required before the configuration is ready. */
    missing: z.array(z.string()),
    updated_at: instant.nullable(),
    updated_by: User.nullable(),
  }),
);
export type ClientConfiguration = z.infer<typeof ClientConfiguration>;

/**
 * The `oauth_*` fields apply only to an `oauth2` app; a token or `mcp_oauth`
 * app refuses a client ID or secret (`422 oauth_not_supported`), and an
 * `mcp_oauth` app requests the scopes its template names, so it refuses
 * scopes here too.
 */
export const UpdateConfigurationInput = z.object({
  mcp_server_url: z.string().nullable().optional(),
  oauth_client_id: z.string().nullable().optional(),
  /** Write-only. Omit to keep the stored secret. */
  oauth_client_secret: z.string().optional(),
  oauth_scopes: z.array(z.string()).optional(),
});
export type UpdateConfigurationInput = z.infer<typeof UpdateConfigurationInput>;

/** An app a workspace may install: eligible, ready and visible to the caller. */
export const AvailableApp = named(
  "AvailableApp",
  z.object({ app: AppDefinition, configuration: ConfigurationSummary }),
);
export type AvailableApp = z.infer<typeof AvailableApp>;

// ---------------------------------------------------------------------------
// Installations and connections

export const ConnectedAccount = named(
  "ConnectedAccount",
  z.object({ external_id: z.string(), display_name: z.string(), email: z.email().nullable() }),
);
export type ConnectedAccount = z.infer<typeof ConnectedAccount>;

export const AccountConnection = named(
  "AccountConnection",
  z.object({
    account: ConnectedAccount,
    granted_scopes: z.array(z.string()),
    credential_version: z.number().int(),
    connected_at: instant,
    expires_at: instant.nullable(),
  }),
);
export type AccountConnection = z.infer<typeof AccountConnection>;

/** An installation's short ID: six characters of lowercase base32 (`k7m2qd`). */
export const InstallationShortId = named("InstallationShortId", z.string().regex(/^[a-z2-7]{6}$/));
export type InstallationShortId = z.infer<typeof InstallationShortId>;

export const InstallationApp = named(
  "InstallationApp",
  z.object({
    id: idSchema("app"),
    name: z.string(),
    key: AppKey,
    owner_scope: AppOwnerScope,
    icon: AppIcon,
    auth_type: AuthType,
  }),
);
export type InstallationApp = z.infer<typeof InstallationApp>;

export const Installation = named(
  "Installation",
  z.object({
    id: idSchema("installation"),
    workspace_id: idSchema("workspace"),
    app: InstallationApp,
    /**
     * Six lowercase base32 characters naming the installation within its
     * workspace, for people and models. Read-only: set when the installation
     * is created, kept across reconnects and renames, never reused in the
     * workspace. A label, not an identifier: the API never finds an
     * installation by it.
     */
    short_id: InstallationShortId,
    label: z.string(),
    status: InstallationStatus,
    configuration_version: z.number().int(),
    connection: AccountConnection.nullable(),
    grant_count: z.number().int(),
    created_at: instant,
    updated_at: instant,
  }),
);
export type Installation = z.infer<typeof Installation>;

/** A page of a list: where to start and how many. */
export const PageQuery = z.object({
  cursor: z.string().optional(),
  limit: z
    .number()
    .int()
    .optional()
    .describe("Page size, 1 to 100 (default 25); values outside are clamped, and a non-integer means the default."),
});
export type PageQuery = z.infer<typeof PageQuery>;

export const InstallationToolStatus = z.enum(["current", "changed", "gone"]);
export type InstallationToolStatus = z.infer<typeof InstallationToolStatus>;

/** What a tool's definition says, as its app's MCP server listed it. */
export const ToolText = named(
  "ToolText",
  z.object({
    title: z.string().nullable(),
    description: z.string().nullable(),
    /** The JSON Schema of the tool's arguments. */
    input_schema: z.record(z.string(), z.unknown()).nullable(),
    /** The JSON Schema of the tool's structured result. */
    output_schema: z.record(z.string(), z.unknown()).nullable(),
    /** The server's hints about the tool, such as `readOnlyHint`. Hints only: never trusted. */
    annotations: z.record(z.string(), z.unknown()).nullable(),
  }),
);
export type ToolText = z.infer<typeof ToolText>;

/**
 * A tool an installation's MCP server listed. The first definition seen is
 * `pinned`; a later one that differs is `latest`, unreviewed, and the tool is
 * `changed`. A tool the server stopped listing is `gone`; an installation keeps
 * at most 500 gone tools, dropping those gone longest.
 */
/** A definition's fingerprint: 64 lowercase hex digits (the backend's is its SHA-256). */
const definitionHash = z.string().regex(/^[0-9a-f]{64}$/);

export const InstallationTool = named(
  "InstallationTool",
  z.object({
    name: z.string(),
    effect: ToolEffect,
    status: InstallationToolStatus,
    pinned: ToolText,
    /** Identifies the pinned definition. */
    pinned_hash: definitionHash,
    latest: ToolText.nullable(),
    /** Identifies the latest definition: send it back to accept exactly the change you reviewed. */
    latest_hash: definitionHash.nullable(),
    first_seen_at: instant,
    seen_at: instant,
    changed_at: instant.nullable(),
    gone_at: instant.nullable(),
  }),
);
export type InstallationTool = z.infer<typeof InstallationTool>;

/** An installation seen from its app's organization-level page. */
export const AppInstallationRef = named(
  "AppInstallationRef",
  z.object({ installation: Installation, workspace: WorkspaceRef }),
);
export type AppInstallationRef = z.infer<typeof AppInstallationRef>;

/**
 * Accepts a changed tool's latest definition: it becomes the pinned one, and
 * the tool is current again. `latest_hash` must be the latest definition's
 * (`409 stale_definition` otherwise, when it changed again since you read it);
 * a tool that isn't changed answers `409 tool_not_changed`, one the
 * installation doesn't have `404`.
 */
export const AcceptToolChangeInput = z.object({ name: z.string(), latest_hash: z.string() });
export type AcceptToolChangeInput = z.infer<typeof AcceptToolChangeInput>;

export const UpdateInstallationInput = z.object({ label: z.string() });
export type UpdateInstallationInput = z.infer<typeof UpdateInstallationInput>;

/**
 * What a channel Connect session sets up, instead of an app's installation.
 * `channel_app_manager` links a team so Zupflow can create apps in it (in
 * Slack, by pasting a configuration token); `manager` is the app manager it
 * made, once completed. `channel_app` installs one agent's generated app in
 * that team; `connection` is the connection it made, once completed. Both
 * name their `provider`.
 */
export const ConnectTarget = named(
  "ConnectTarget",
  z.discriminatedUnion("kind", [
    z.object({
      kind: z.literal("channel_app_manager"),
      provider: ChannelProvider,
      manager: idSchema("channel_app_manager").nullable(),
    }),
    z.object({
      kind: z.literal("channel_app"),
      provider: ChannelProvider,
      app: idSchema("channel_app"),
      connection: idSchema("channel_connection").nullable(),
    }),
  ]),
);
export type ConnectTarget = z.infer<typeof ConnectTarget>;

const connectSessionFields = {
  id: idSchema("connect_session"),
  workspace_id: idSchema("workspace"),
  environment: Environment,
  /** The app it installs; null for a channel session, which has a `target` instead. */
  app: InstallationApp.nullable(),
  /** What a channel session sets up; null for an app's session. */
  target: ConnectTarget.nullable(),
  intent: ConnectIntent,
  installation_id: idSchema("installation").nullable(),
  label: z.string(),
  status: ConnectSessionStatus,
  return_url: z.url().nullable(),
  created_at: instant,
  expires_at: instant,
  completed_at: instant.nullable(),
  failure_code: z.string().nullable(),
  /** Present on the hosted Connect read so the page can render its form. */
  auth: AuthTemplate.nullable(),
  requested_scopes: z.array(z.string()),
  /** For a reconnect: the account that must be used again. */
  expected_account: ConnectedAccount.nullable(),
};
export const ConnectSession = named("ConnectSession", z.object(connectSessionFields));
export type ConnectSession = z.infer<typeof ConnectSession>;

/**
 * The creating response, the only one that carries the session's link. The
 * link's reference authorizes the hosted page, so it's shown once, like a
 * secret, and never returned by a read.
 */
export const CreatedConnectSession = named(
  "CreatedConnectSession",
  z.object({
    ...connectSessionFields,
    /**
     * The hosted Connect page for this session. Send the user here (redirect
     * or popup); Zupflow runs the provider flow and returns them to
     * `return_url`.
     */
    url: z.url(),
  }),
);
export type CreatedConnectSession = z.infer<typeof CreatedConnectSession>;

export const CreateAppConnectSessionInput = z.object({
  app_id: idSchema("app"),
  intent: ConnectIntent,
  label: z.string(),
  installation_id: idSchema("installation").nullable(),
  return_url: z.string().nullable(),
});
export type CreateAppConnectSessionInput = z.infer<typeof CreateAppConnectSessionInput>;

/**
 * A channel session. `channel_app_manager` links a team for the provider
 * (Slack: a configuration token, pasted on the hosted page); `channel_app`
 * installs that generated app, which must be `awaiting_install` or
 * `installed` (a reinstall), else `409 channel_app_not_ready`. A
 * `channel_app_manager` target names a provider whose apps Zupflow makes
 * (`422 provider_not_managed` for `custom`). Developers
 * and API keys only; the Console can't start one in Production
 * (`403 console_read_only_in_production`).
 */
export const CreateChannelConnectSessionInput = z.object({
  target: z.discriminatedUnion("kind", [
    z.object({ kind: z.literal("channel_app_manager"), provider: ChannelProvider }),
    z.object({ kind: z.literal("channel_app"), app: idSchema("channel_app") }),
  ]),
  return_url: z.url().nullable(),
});
export type CreateChannelConnectSessionInput = z.infer<typeof CreateChannelConnectSessionInput>;

/** An app's session (`app_id`), or a channel's (`target`). */
export const CreateConnectSessionInput = z.union([CreateAppConnectSessionInput, CreateChannelConnectSessionInput]);
export type CreateConnectSessionInput = z.infer<typeof CreateConnectSessionInput>;

export const SubmitConnectCredentialsInput = z.object({ values: z.record(z.string(), z.string()) });
export type SubmitConnectCredentialsInput = z.infer<typeof SubmitConnectCredentialsInput>;

export const InstallationConnectResult = named(
  "InstallationConnectResult",
  z.object({ session: ConnectSession, installation: Installation }),
);
export type InstallationConnectResult = z.infer<typeof InstallationConnectResult>;

export const AuthorizeConnectResult = named(
  "AuthorizeConnectResult",
  z.object({
    /** Top-level navigation target for the provider's consent screen. */
    authorization_url: z.url(),
  }),
);
export type AuthorizeConnectResult = z.infer<typeof AuthorizeConnectResult>;

// ---------------------------------------------------------------------------
// Agents and grants

export const AgentGrant = named(
  "Grant",
  z.object({
    id: idSchema("grant"),
    workspace_id: idSchema("workspace"),
    agent_id: idSchema("agent"),
    installation_id: idSchema("installation"),
    /** Tools the agent may call through this installation. */
    tools: z.array(z.string()),
    /** Subset of `tools` that pause the run for human approval. */
    approval_required: z.array(z.string()),
    created_at: instant,
    updated_at: instant,
  }),
);
export type AgentGrant = z.infer<typeof AgentGrant>;

/**
 * An agent's memory: `default`, the organization's default memory type (none
 * while it has no default); `type`, one of the organization's memory types of
 * its own; `off`, none, whatever the default.
 */
export const AgentMemory = z.enum(["default", "type", "off"]);
export type AgentMemory = z.infer<typeof AgentMemory>;

/** The most turns a limit can allow, and the most tokens. */
export const MAX_TURNS_LIMIT = 500;
export const MAX_TOKENS_LIMIT = 1_000_000_000_000;

const turnsLimit = z.number().int().min(1).max(MAX_TURNS_LIMIT).nullable();
const tokensLimit = z.number().int().min(1).max(MAX_TOKENS_LIMIT).nullable();

/** What a run does when it reaches one of its limits. */
export const OnLimit = z.enum(["fail", "wrap_up"]);
export type OnLimit = z.infer<typeof OnLimit>;

/**
 * What a run may take before it stops: turns, and tokens in three counts.
 * A run is checked before each request to its model, against what its
 * answers took so far (`RunUsage`); at or past a limit it fails, with
 * `too_many_turns` for the turns and `token_limit` for a token count. The
 * check sits between requests, so the request that crosses a limit is still
 * answered and counted: set a limit one request's worth below what the run
 * must never pass.
 *
 * The three token counts are limited apart because they aren't worth the
 * same: what a model reads from its provider's prompt cache is most of a
 * long run's input, and the cheapest part of it. Limits are in tokens only;
 * what a token costs is yours to know.
 *
 * `null` leaves a count to the deployment's own default: its turn limit, and
 * for tokens whatever it sets, which may be no limit.
 *
 * `on_limit` says what a run does at a limit. `fail`, which `null` means
 * too, fails it with no output. `wrap_up` asks its model once more, for a
 * last answer: the request carries the same tools, which the model may not
 * call, and a short fixed note that the run reached its limit and should
 * say what it did and what is left. The run then completes with that answer
 * as its output, and `ended_by` is `limit`. That last request is past the
 * limit and counted like any other, so a run that wraps up can take one
 * request more than its limits: set them with that in mind. A run whose
 * last answer doesn't end it (a provider that calls a tool all the same, a
 * channel run that answers with nothing) fails at the limit as before.
 */
const limitFields = {
  max_turns: turnsLimit.describe(
    `The most requests to the model that become turns, 1 to ${MAX_TURNS_LIMIT}: the run fails \`too_many_turns\` rather than ask for one more.`,
  ),
  max_output_tokens: tokensLimit.describe("The most tokens the model writes over the whole run."),
  max_uncached_input_tokens: tokensLimit.describe(
    "The most tokens the model reads over the whole run that its provider didn't serve from its prompt cache: `input_tokens` less `cache_read_input_tokens`.",
  ),
  max_cache_read_input_tokens: tokensLimit.describe(
    "The most tokens the model reads from its provider's prompt cache over the whole run.",
  ),
  on_limit: OnLimit.nullable().describe(
    "What a run does at a limit: `fail`, or `wrap_up` to end with one last answer. `null` is `fail`.",
  ),
};
export const RunLimits = named("RunLimits", z.object(limitFields));
export type RunLimits = z.infer<typeof RunLimits>;

/**
 * Limits as a create or an update sends them: the whole set at once. A count
 * left out is `null`.
 */
export const RunLimitsInput = z.object({
  max_turns: limitFields.max_turns.optional(),
  max_output_tokens: limitFields.max_output_tokens.optional(),
  max_uncached_input_tokens: limitFields.max_uncached_input_tokens.optional(),
  max_cache_read_input_tokens: limitFields.max_cache_read_input_tokens.optional(),
  on_limit: limitFields.on_limit.optional(),
});
export type RunLimitsInput = z.infer<typeof RunLimitsInput>;

export const Agent = named(
  "Agent",
  z.object({
    id: idSchema("agent"),
    workspace_id: idSchema("workspace"),
    name: z.string(),
    description: z.string(),
    /**
     * The model this agent overrides its environment's default with: one the
     * organization added in the agent's workspace's environment. `null` runs
     * on the environment's default model.
     */
    model_id: idSchema("model").nullable(),
    memory: AgentMemory,
    /** The memory type it uses when `memory` is `type`; `null` otherwise. */
    memory_type_id: idSchema("memory_type").nullable(),
    /**
     * What each of its runs may take; `null` when it sets none, and its runs
     * take the deployment's defaults. A run keeps the limits it started
     * with: changing them here changes the agent's next runs only.
     */
    limits: RunLimits.nullable(),
    instructions: z.string(),
    status: AgentStatus,
    grant_count: z.number().int(),
    runs_last_24h: z.number().int(),
    last_run_at: instant.nullable(),
    created_at: instant,
    updated_at: instant,
  }),
);
export type Agent = z.infer<typeof Agent>;

/**
 * `model_id` names a model of the same organization, added in the
 * workspace's environment (`422 unknown_model`, `fields.model_id`, for any
 * other); omitted or `null`, the agent runs on the environment's default.
 *
 * `memory` is `default` when omitted. `type` needs a `memory_type_id`, and a
 * `memory_type_id` needs `type` (`400 validation_failed`,
 * `fields.memory_type_id`, otherwise). It names one of the organization's
 * memory types (`422 unknown_memory_type`, `fields.memory_type_id`, for any
 * other).
 *
 * `limits` is what each run of the agent may take (`RunLimits`); omitted or
 * `null`, the deployment's defaults. A count out of range is
 * `400 validation_failed`, naming it (`fields["limits.max_turns"]`).
 */
export const CreateAgentInput = z.object({
  name: z.string(),
  description: z.string(),
  model_id: idSchema("model").nullable().optional(),
  memory: AgentMemory.optional(),
  memory_type_id: idSchema("memory_type").nullable().optional(),
  limits: RunLimitsInput.nullable().optional(),
  instructions: z.string(),
});
export type CreateAgentInput = z.infer<typeof CreateAgentInput>;
export const UpdateAgentInput = z.object({
  name: z.string().optional(),
  description: z.string().optional(),
  /** As for creating; `null` goes back to the environment's default. Omitted keeps the agent's. */
  model_id: idSchema("model").nullable().optional(),
  /**
   * Omitted keeps the agent's; `default` and `off` clear its
   * `memory_type_id`. As for creating, the agent ends on `type` with a
   * `memory_type_id`, or on another with none (`400 validation_failed`,
   * `fields.memory_type_id`, otherwise).
   */
  memory: AgentMemory.optional(),
  /** Omitted keeps the agent's; a new one moves an agent on `type` to that type. */
  memory_type_id: idSchema("memory_type").nullable().optional(),
  /**
   * Omitted keeps the agent's. Sent, it replaces them whole: a count left
   * out goes back to the deployment's default, and `null` clears them all.
   * Runs under way keep the limits they started with.
   */
  limits: RunLimitsInput.nullable().optional(),
  instructions: z.string().optional(),
  status: AgentStatus.optional(),
});
export type UpdateAgentInput = z.infer<typeof UpdateAgentInput>;

/**
 * Held inside the organization's policy for a catalog app's tools: a tool it
 * denies can't be granted (`422 tool_denied`, `fields.tools`), and every
 * granted tool it sets to `approve` must be in `approval_required`
 * (`422 approval_required_by_policy`, `fields.approval_required`). A tool
 * without a confirmed level takes the policy's `new_tool_level`. A workspace
 * app's tools have no organization level: the grant alone decides.
 */
export const CreateGrantInput = z.object({
  installation_id: idSchema("installation"),
  tools: z.array(z.string()),
  approval_required: z.array(z.string()),
});
export type CreateGrantInput = z.infer<typeof CreateGrantInput>;
export const UpdateGrantInput = z.object({ tools: z.array(z.string()), approval_required: z.array(z.string()) });
export type UpdateGrantInput = z.infer<typeof UpdateGrantInput>;

// ---------------------------------------------------------------------------
// Model providers: bring your own key (decisions 0049, 0050)

/**
 * The providers a model connection can reach. A registry: adding one is an
 * entry here (and an adapter on the server). `routes_to_others` marks a
 * provider that serves other authors' models, shown "via" it.
 */
export const MODEL_PROVIDER_KINDS = ["openai", "anthropic", "openrouter"] as const;
export const ModelProviderKind = named("ModelProviderKind", z.enum(MODEL_PROVIDER_KINDS));
export type ModelProviderKind = z.infer<typeof ModelProviderKind>;

export interface ModelProviderInfo {
  /** The provider's name, as people know it. */
  name: string;
  /** Serves other authors' models: a model added through it is shown "via" it. */
  routes_to_others: boolean;
  /** Where its API keys are made, for people adding a connection. */
  keys_url: string;
}

export const MODEL_PROVIDERS: Record<ModelProviderKind, ModelProviderInfo> = {
  openai: { name: "OpenAI", routes_to_others: false, keys_url: "https://platform.openai.com/api-keys" },
  anthropic: { name: "Anthropic", routes_to_others: false, keys_url: "https://console.anthropic.com/settings/keys" },
  openrouter: { name: "OpenRouter", routes_to_others: true, keys_url: "https://openrouter.ai/settings/keys" },
};

/**
 * `invalid_key`: the provider refused the key; replace it to use the
 * connection's models again. `out_of_credits`: the provider answered that
 * the account behind the key has nothing left to spend; runs on its models
 * fail `model_out_of_credits` until the account is topped up with the
 * provider. Runs are still tried, and the first answer sets the connection
 * `active` again, as replacing the key does.
 */
export const ModelConnectionStatus = z.enum(["active", "invalid_key", "out_of_credits"]);
export type ModelConnectionStatus = z.infer<typeof ModelConnectionStatus>;

/**
 * One organization's account with one provider, in one environment: its
 * models are added in that environment only, and Sandbox and Production never
 * share a connection or a key. Several per organization, several of one kind
 * too. The API key is write-only: responses say whether it's set and its last
 * four characters, never the key.
 */
export const ModelConnection = named(
  "ModelConnection",
  z.object({
    id: idSchema("model_connection"),
    organization_id: idSchema("organization"),
    environment: Environment,
    kind: ModelProviderKind,
    label: z.string(),
    api_key: SecretState,
    /** Raised each time the key is replaced. A model attempt records the version it used. */
    key_version: z.number().int(),
    status: ModelConnectionStatus,
    /** Models the organization added from it. */
    model_count: z.number().int(),
    created_at: instant,
    updated_at: instant,
  }),
);
export type ModelConnection = z.infer<typeof ModelConnection>;

export const ModelConnectionListQuery = z.object({
  environment: Environment.optional().describe(
    "Only this environment's connections. An API key reads its own environment's; naming another is `422 environment_mismatch`.",
  ),
});
export type ModelConnectionListQuery = z.infer<typeof ModelConnectionListQuery>;

/**
 * The key is checked with the provider (by listing its models) before
 * anything is saved: a key it refuses is `422 invalid_api_key`, `fields.api_key`.
 * A deployment that reaches no model providers can't check it:
 * `501 model_providers_not_configured`, which retrying doesn't change.
 */
export const CreateModelConnectionInput = z.object({
  environment: Environment,
  kind: ModelProviderKind,
  label: z.string(),
  /** Write-only. */
  api_key: z.string(),
});
export type CreateModelConnectionInput = z.infer<typeof CreateModelConnectionInput>;

export const UpdateModelConnectionInput = z.object({ label: z.string() });
export type UpdateModelConnectionInput = z.infer<typeof UpdateModelConnectionInput>;

/**
 * Replaces the key with a new version, checked like a new connection's. A key
 * the provider refuses is `422 invalid_api_key` and the connection keeps its
 * key. A key that works makes an `invalid_key` connection `active` again.
 * Two replacements at once: the one that saves second finds the key it
 * replaced gone and is `409 key_changed`, saving nothing.
 */
export const ReplaceModelConnectionKeyInput = z.object({ api_key: z.string() });
export type ReplaceModelConnectionKeyInput = z.infer<typeof ReplaceModelConnectionKeyInput>;

/** Dollars per million tokens, as the provider lists them. */
export const ModelPricing = named(
  "ModelPricing",
  z.object({ input_per_million_usd: z.number(), output_per_million_usd: z.number() }),
);
export type ModelPricing = z.infer<typeof ModelPricing>;

/**
 * A model the provider lists for a connection's key, searched on the server
 * (the server keeps the provider's list for about ten minutes). Only a model
 * that can call tools can be added: an agent's work is calling tools.
 */
export const ProviderModel = named(
  "ProviderModel",
  z.object({
    /** The provider's own ID, sent to it as is: `gpt-5`, `claude-sonnet-4-5`, `openai/gpt-5`. */
    provider_model_id: z.string(),
    name: z.string(),
    /** Who made it (`openai`, `anthropic`, `google`…), whoever serves it. */
    author: z.string(),
    /** Tokens; `null` when the provider doesn't say. */
    context_window: z.number().int().nullable(),
    supports_tools: z.boolean(),
    /** `null` when the provider doesn't list prices. */
    pricing: ModelPricing.nullable(),
    /** The model already added from this connection, if any. */
    added_model_id: idSchema("model").nullable(),
  }),
);
export type ProviderModel = z.infer<typeof ProviderModel>;

export const ProviderModelListQuery = PageQuery.extend({
  /** Matches the provider's model ID, name or author. */
  q: z.string().optional(),
});
export type ProviderModelListQuery = z.infer<typeof ProviderModelListQuery>;

/** `unavailable`: the provider stopped serving it (it answered `404` for it). */
export const ModelStatus = z.enum(["available", "unavailable"]);
export type ModelStatus = z.infer<typeof ModelStatus>;

/** The connection a model is reached through: its route. */
export const ModelRoute = named(
  "ModelRoute",
  z.object({ connection_id: idSchema("model_connection"), kind: ModelProviderKind, label: z.string() }),
);
export type ModelRoute = z.infer<typeof ModelRoute>;

/**
 * A model the organization added from one of its connections, in that
 * connection's environment. The route is its identity: GPT-5 through an
 * OpenAI connection and `openai/gpt-5` through OpenRouter are two models,
 * never swapped for each other.
 */
export const Model = named(
  "Model",
  z.object({
    id: idSchema("model"),
    organization_id: idSchema("organization"),
    environment: Environment,
    route: ModelRoute,
    provider_model_id: z.string(),
    /** Shown to people; the organization may rename it. */
    name: z.string(),
    author: z.string(),
    context_window: z.number().int().nullable(),
    supports_tools: z.boolean(),
    status: ModelStatus,
    /** The environment's default model. */
    is_default: z.boolean(),
    /** Agents that override the default with it, across the environment's workspaces. */
    agent_count: z.number().int(),
    created_at: instant,
    updated_at: instant,
  }),
);
export type Model = z.infer<typeof Model>;

export const ModelListQuery = PageQuery.extend({
  environment: Environment.optional().describe(
    "Only this environment's models. An API key reads its own environment's; naming another is `422 environment_mismatch`.",
  ),
  connection_id: idSchema("model_connection")
    .optional()
    .describe("Only this connection's models. A malformed or unknown ID matches nothing."),
  /** Matches the name, the provider's model ID or the author. */
  q: z.string().optional(),
});
export type ModelListQuery = z.infer<typeof ModelListQuery>;

/**
 * Adds a model the connection's provider lists (`422 unknown_provider_model`
 * otherwise) and that can call tools (`422 tools_unsupported`). The same
 * provider model twice on one connection is `409 model_exists`.
 */
export const CreateModelInput = z.object({
  connection_id: idSchema("model_connection"),
  provider_model_id: z.string(),
  /** Defaults to the provider's name for it. */
  name: z.string().optional(),
});
export type CreateModelInput = z.infer<typeof CreateModelInput>;

export const UpdateModelInput = z.object({ name: z.string() });
export type UpdateModelInput = z.infer<typeof UpdateModelInput>;

/**
 * The model agents in one environment run on unless they override it. Until
 * one is chosen, `model` is `null`, and a run of an agent with no override is
 * refused (`422 model_not_configured`), never given a model silently.
 */
export const DefaultModel = named(
  "DefaultModel",
  z.object({
    environment: Environment,
    model: Model.nullable(),
    updated_at: instant.nullable(),
    /** Who last changed it: null before anyone did or when an API key did; "Former member" once they are gone. */
    updated_by: User.nullable(),
  }),
);
export type DefaultModel = z.infer<typeof DefaultModel>;

/**
 * A model of this organization in this environment (`422 unknown_model`,
 * `fields.model_id`, otherwise), or `null` to have none.
 */
export const UpdateDefaultModelInput = z.object({ model_id: idSchema("model").nullable() });
export type UpdateDefaultModelInput = z.infer<typeof UpdateDefaultModelInput>;

// ---------------------------------------------------------------------------
// Memory: what an agent keeps from one conversation for the next. A memory
// kind is an implementation a server serves by its key; a memory type is an
// organization's named setup of a kind; an agent uses the organization's
// default type, a type of its own, or none (`AgentMemory`). Types and the
// default are the organization's, the same in both environments.

/** The kind this repository ships: short notes, recalled at the start of each run. */
export const MEMORY_KIND_NOTES = "notes";

/**
 * A kind's key: 1 to 32 characters of `a-z`, `0-9` and `_`. An open string:
 * a deployment may serve kinds this repository doesn't ship.
 */
const memoryKindKey = z.string().regex(/^[a-z0-9_]{1,32}$/);

/**
 * Whether a type's agents may write their memory with their tools: without
 * asking (`allow`), once a person approves each call (`approve`, like any
 * approve-level tool call), or not at all (`deny`: they search only).
 */
export const MemoryWrites = z.enum(["allow", "approve", "deny"]);
export type MemoryWrites = z.infer<typeof MemoryWrites>;

/** A kind this server serves, as it describes it. */
export const MemoryKind = named(
  "MemoryKind",
  z.object({
    /** Its key: `notes`. */
    kind: memoryKindKey,
    /** As people know it: `Notes`. */
    name: z.string(),
    description: z.string(),
    /** The JSON Schema of its settings, with their defaults. */
    settings_schema: z.record(z.string(), z.unknown()),
    /** What people can do with its memories, from the API and the Console. */
    manage: z.object({ list: z.boolean(), add: z.boolean(), change: z.boolean(), forget: z.boolean() }),
  }),
);
export type MemoryKind = z.infer<typeof MemoryKind>;

/**
 * An organization's named setup of a kind: its settings, and whether its
 * agents may write. Both environments use the same types.
 */
export const MemoryType = named(
  "MemoryType",
  z.object({
    id: idSchema("memory_type"),
    /** 1 to 60 characters, unique in the organization. */
    name: z.string(),
    /** Fixed once the type is created. */
    kind: memoryKindKey,
    /** As its kind checked them, with the kind's defaults filled in. */
    settings: z.record(z.string(), z.unknown()),
    writes: MemoryWrites,
    /** False when this server doesn't serve the kind: its agents run without memory. */
    served: z.boolean(),
    /** Agents that name it, across the organization's workspaces; agents on the default aren't counted. */
    agent_count: z.number().int(),
    /** The organization's default memory type. */
    is_default: z.boolean(),
    created_at: instant,
    updated_at: instant,
  }),
);
export type MemoryType = z.infer<typeof MemoryType>;

/**
 * A kind this server serves (`422 unknown_memory_kind`, `fields.kind`,
 * otherwise), with settings it accepts: each setting it refuses is named in
 * `fields` as `settings.<key>` (`422 invalid_memory_settings`). A name
 * another of the organization's types has is `409 memory_type_name_taken`.
 */
export const CreateMemoryTypeInput = z.object({
  /** 1 to 60 characters, trimmed. */
  name: z.string(),
  kind: z.string(),
  /** The kind's settings; one left out takes its default. */
  settings: z.record(z.string(), z.unknown()).optional(),
  /** Defaults to `allow`. */
  writes: MemoryWrites.optional(),
});
export type CreateMemoryTypeInput = z.infer<typeof CreateMemoryTypeInput>;

/**
 * As for creating; the kind never changes. `settings` replaces the type's
 * settings, checked by its kind: one left out takes the kind's default.
 */
export const UpdateMemoryTypeInput = z.object({
  name: z.string().optional(),
  settings: z.record(z.string(), z.unknown()).optional(),
  writes: MemoryWrites.optional(),
});
export type UpdateMemoryTypeInput = z.infer<typeof UpdateMemoryTypeInput>;

/**
 * The type every agent on `default` uses. Memory is off until an owner or
 * admin chooses one: while `memory_type` is `null`, agents on the default run
 * without memory.
 */
export const DefaultMemoryType = named(
  "DefaultMemoryType",
  z.object({
    memory_type: MemoryType.nullable(),
    updated_at: instant.nullable(),
    /** Who last changed it: null before anyone did; "Former member" once they are gone. */
    updated_by: User.nullable(),
  }),
);
export type DefaultMemoryType = z.infer<typeof DefaultMemoryType>;

/**
 * A memory type of this organization (`422 unknown_memory_type`,
 * `fields.memory_type_id`, otherwise), or `null` to have none.
 */
export const UpdateDefaultMemoryTypeInput = z.object({ memory_type_id: idSchema("memory_type").nullable() });
export type UpdateDefaultMemoryTypeInput = z.infer<typeof UpdateDefaultMemoryTypeInput>;

/**
 * Who wrote a memory's current text: a run's call of a memory tool, an API
 * key, or a member from the Console. Saving a memory sets it, and so does
 * each change of its text.
 */
export const MemoryOrigin = named(
  "MemoryOrigin",
  z.discriminatedUnion("type", [
    z.object({
      type: z.literal("run"),
      run_id: idSchema("run"),
      tool_call_id: idSchema("tool_call"),
      /**
       * The run had read an app's tool result before the call, so what it
       * wrote may come from that content: a product can review it. For a
       * `channel` run, so had any earlier run in the same thread, even one
       * before the session started over (under another `session_id`).
       */
      after_app_content: z.boolean(),
    }),
    z.object({ type: z.literal("api_key"), api_key_id: idSchema("api_key") }),
    z.object({ type: z.literal("member"), user_id: idSchema("user") }),
  ]),
);
export type MemoryOrigin = z.infer<typeof MemoryOrigin>;

/**
 * One thing an agent remembers in one workspace, in one memory type: for
 * `notes`, a note. The memories are the agent's in that workspace: another
 * agent's, workspace's or organization's is `404`. So is one, by its ID,
 * whose memory type's kind this server doesn't serve: a server finds a
 * memory through the kinds it serves.
 */
export const Memory = named(
  "Memory",
  z.object({
    id: idSchema("memory"),
    workspace_id: idSchema("workspace"),
    agent_id: idSchema("agent"),
    memory_type_id: idSchema("memory_type"),
    /**
     * How the agent names it, as in `[k7m2qd]`: random, and unique among the
     * agent's memories of its type in the workspace. Never how the API finds it.
     */
    short_id: InstallationShortId,
    /** As its kind keeps it: for `notes`, one line of 1 to 500 characters. */
    text: z.string(),
    /** Set when saved in a direct conversation: recalled and found only there. */
    channel_conversation_id: idSchema("channel_conversation").nullable(),
    origin: MemoryOrigin,
    /** When it was saved. */
    created_at: instant,
    /** When its text last changed. */
    updated_at: instant,
  }),
);
export type Memory = z.infer<typeof Memory>;

/** A page of an agent's memories in one memory type, newest first by when each was saved, then by ID. */
export const MemoryListQuery = PageQuery.extend({
  memory_type: idSchema("memory_type")
    .optional()
    .describe(
      "The memory type to list. By default the agent's own, or the organization's default for an agent on it; with none, the page is empty. One that isn't the organization's is `422 unknown_memory_type` (`fields.memory_type`).",
    ),
  q: z
    .string()
    .optional()
    .describe(
      "Only the memories holding every word of it, each a whole word, in any case and accent. Words are split at whitespace, and each needs a letter or a digit: with none, nothing matches. Blank lists every memory.",
    ),
});
export type MemoryListQuery = z.infer<typeof MemoryListQuery>;

/**
 * A memory for the whole workspace, in `memory_type_id` or, left out, the
 * agent's own type (the organization's default for an agent on it):
 * `422 memory_off` when it has none. The type is one of the organization's
 * (`422 unknown_memory_type`, `fields.memory_type_id`), of a kind this server
 * serves (`422 memory_kind_not_served`) that can add memories
 * (`422 memory_kind_unsupported`). The kind keeps the text or refuses it
 * (`422 invalid_memory_text`, `fields.text`), and the agent keeps fewer
 * memories in the type than its `max_notes` (`422 memory_full`).
 */
export const CreateMemoryInput = z.object({
  /**
   * For `notes`: line breaks and tabs become spaces, other control characters
   * and invisible ones that can hide or reorder text are removed, and what's
   * left is trimmed; 1 to 500 characters must remain.
   */
  text: z.string(),
  memory_type_id: idSchema("memory_type").optional(),
});
export type CreateMemoryInput = z.infer<typeof CreateMemoryInput>;

/** New text, kept as for saving. The text the memory holds already changes nothing. */
export const UpdateMemoryInput = z.object({ text: z.string() });
export type UpdateMemoryInput = z.infer<typeof UpdateMemoryInput>;

// ---------------------------------------------------------------------------
// Tool permissions (decision 0040)

/**
 * What the organization lets a tool do: `allow` runs it, `approve` pauses the
 * run until your product decides, `deny` keeps it out of every grant.
 */
export const ToolLevel = z.enum(["allow", "approve", "deny"]);
export type ToolLevel = z.infer<typeof ToolLevel>;
/** Who decides a call that needs approval. Only `manual` so far: a person, in your product. */
export const ApprovalMode = z.enum(["manual"]);
export type ApprovalMode = z.infer<typeof ApprovalMode>;
/** The level of a tool nobody has set one for: `approve` or `deny`, never `allow`. */
export const NewToolLevel = z.enum(["approve", "deny"]);
export type NewToolLevel = z.infer<typeof NewToolLevel>;

/**
 * The organization's tool policy: one for the whole organization, both
 * environments. Until someone saves it, it reads as `manual` with new tools
 * at `approve`, and `updated_at` null.
 */
export const ToolPolicy = named(
  "ToolPolicy",
  z.object({
    organization_id: idSchema("organization"),
    mode: ApprovalMode,
    /**
     * The level of a tool whose level nobody has confirmed (new, or only
     * suggested from its hints), and of a changed tool until its change is
     * accepted.
     */
    new_tool_level: NewToolLevel,
    updated_at: instant.nullable(),
    /** The member who last saved it; null before that, or when they're gone. */
    updated_by: User.nullable(),
  }),
);
export type ToolPolicy = z.infer<typeof ToolPolicy>;

export const UpdateToolPolicyInput = z.object({ mode: ApprovalMode, new_tool_level: NewToolLevel });
export type UpdateToolPolicyInput = z.infer<typeof UpdateToolPolicyInput>;

/**
 * The organization's level for one tool of a catalog app, by name. A tool an
 * installation lists for the first time gets a suggested level from its hints
 * (read-only: `allow`, otherwise `approve`; `destructive` flagged), not
 * `confirmed`: hints never decide alone, so until a person sets it, the
 * policy's `new_tool_level` applies instead.
 */
export const AppToolLevel = named(
  "AppToolLevel",
  z.object({
    app_id: idSchema("app"),
    tool: z.string(),
    level: ToolLevel,
    /** Set by a person. Only a confirmed level is in force. */
    confirmed: z.boolean(),
    /** The tool's hints said it may destroy data. A hint, shown to help decide. */
    destructive: z.boolean(),
    updated_at: instant,
    /** Who confirmed it; null while suggested, or when they're gone. */
    updated_by: User.nullable(),
  }),
);
export type AppToolLevel = z.infer<typeof AppToolLevel>;

/**
 * Sets levels by tool name, each confirmed: 1 to 100, names 1 to 128
 * characters, each once. A name no installation has listed yet can be set
 * ahead of it. Grants already holding a tool are not rewritten when its level
 * tightens: a call the level denies is refused when it's made, and one it
 * sets to `approve` waits for approval.
 */
export const UpdateAppToolLevelsInput = z.object({
  levels: z.array(z.object({ tool: z.string(), level: ToolLevel })),
});
export type UpdateAppToolLevelsInput = z.infer<typeof UpdateAppToolLevelsInput>;

// ---------------------------------------------------------------------------
// Channels: agents reached in a team's chat (Slack first). Everything is
// workspace-scoped except tool levels and channel settings, which are the
// organization's. Zupflow's own names avoid "bot": a connection acts as its
// identity, and people or apps posting automatically are automated accounts.

/**
 * How Zupflow creates apps in a team: `configuration_token`, an app
 * configuration token and its refresh token, pasted by a team admin.
 */
export const ChannelAppManagerMethod = z.enum(["configuration_token"]);
export type ChannelAppManagerMethod = z.infer<typeof ChannelAppManagerMethod>;
/**
 * A channel provider this deployment reaches, so the workspace can link
 * teams there: every one the server ships is available at once (Slack
 * whenever the server has a public HTTPS address). Linking a team of a
 * provider that isn't listed answers `501 channel_providers_not_configured`.
 */
export const AvailableChannelProvider = named(
  "AvailableChannelProvider",
  z.object({
    provider: ChannelProvider,
    /** How a team is linked there. */
    methods: z.array(ChannelAppManagerMethod).min(1),
  }),
);
export type AvailableChannelProvider = z.infer<typeof AvailableChannelProvider>;

/** `token_expired`: the token can't be rotated any more; paste a new one. */
export const ChannelAppManagerStatus = z.enum(["active", "token_expired", "disconnected"]);
export type ChannelAppManagerStatus = z.infer<typeof ChannelAppManagerStatus>;

/** The provider's team (in Slack, a workspace): learned from the first install, then every install must match it. */
export const ChannelTeam = named("ChannelTeam", z.object({ id: z.string().nullable(), name: z.string().nullable() }));
export type ChannelTeam = z.infer<typeof ChannelTeam>;

/**
 * How Zupflow makes apps for this workspace's agents in one team. The tokens
 * are write-only: `configuration_token` says whether one is set and its last
 * four characters, never its value; the refresh token isn't shown at all.
 */
export const ChannelAppManager = named(
  "ChannelAppManager",
  z.object({
    id: idSchema("channel_app_manager"),
    workspace_id: idSchema("workspace"),
    provider: ChannelProvider,
    method: ChannelAppManagerMethod,
    team: ChannelTeam,
    status: ChannelAppManagerStatus,
    configuration_token: SecretState,
    /** When the configuration token is next due to be rotated; null when it isn't known. */
    token_expires_at: instant.nullable(),
    /** Apps it made that aren't deleted. */
    app_count: z.number().int(),
    /** Who linked the team; null when they're gone. */
    created_by: User.nullable(),
    created_at: instant,
    updated_at: instant,
  }),
);
export type ChannelAppManager = z.infer<typeof ChannelAppManager>;

/**
 * Links a team with a configuration token and its refresh token, both
 * checked with the provider first (`422 invalid_configuration_token`,
 * `fields.configuration_token`). Developers and API keys; the Console can't
 * in Production (`403 console_read_only_in_production`).
 */
/** A token as pasted: 1 to 4,096 characters, surrounding spaces ignored. */
const channelToken = z.string().trim().min(1).max(4096);

export const CreateChannelAppManagerInput = z.object({
  provider: ChannelProvider,
  method: ChannelAppManagerMethod,
  configuration_token: channelToken,
  refresh_token: channelToken,
});
export type CreateChannelAppManagerInput = z.infer<typeof CreateChannelAppManagerInput>;

/** Replaces both tokens, checked as on creating; the manager is `active` again. */
export const UpdateChannelAppManagerInput = z.object({
  configuration_token: channelToken,
  refresh_token: channelToken,
});
export type UpdateChannelAppManagerInput = z.infer<typeof UpdateChannelAppManagerInput>;

/**
 * `creating` until the job has made the app with the provider, then
 * `awaiting_install` until someone allows it in the team (a `channel_app`
 * Connect session), then `installed`. `updating` while a changed agent name
 * or description is sent; `deleting`, then `deleted`, once removed; `failed`
 * with `last_error` when the provider refused it.
 */
export const ChannelAppStatus = z.enum([
  "creating",
  "awaiting_install",
  "installed",
  "updating",
  "deleting",
  "deleted",
  "failed",
]);
export type ChannelAppStatus = z.infer<typeof ChannelAppStatus>;

/**
 * One agent's own app in one team, generated from the agent's name and
 * description, so each agent has its own identity there. Its secrets
 * (client secret, signing secret) are never shown. A deleted app reads as
 * `404`.
 */
export const ChannelApp = named(
  "ChannelApp",
  z.object({
    id: idSchema("channel_app"),
    workspace_id: idSchema("workspace"),
    manager_id: idSchema("channel_app_manager"),
    agent_id: idSchema("agent"),
    provider: ChannelProvider,
    /** The provider's ID for the app (Slack: `A0…`), once created. */
    external_app_id: z.string().nullable(),
    status: ChannelAppStatus,
    /** Why it failed: a stable code, never the provider's text. */
    last_error: z.string().nullable(),
    /** The connection its install made; null until installed. */
    connection_id: idSchema("channel_connection").nullable(),
    created_at: instant,
    updated_at: instant,
  }),
);
export type ChannelApp = z.infer<typeof ChannelApp>;

export const ChannelAppListQuery = PageQuery.extend({
  agent_id: idSchema("agent").optional().describe("Only this agent's apps. A malformed or unknown ID matches nothing."),
  manager_id: idSchema("channel_app_manager")
    .optional()
    .describe("Only this manager's apps. A malformed or unknown ID matches nothing."),
});
export type ChannelAppListQuery = z.infer<typeof ChannelAppListQuery>;

/**
 * Makes the agent's app in the manager's team. Answers `202` with the app
 * `creating`: a job makes it with the provider, then it's
 * `awaiting_install`. One live app per agent per manager
 * (`409 channel_app_exists`); the manager must be `active`
 * (`409 channel_app_manager_inactive`). Developers and API keys; the Console
 * can't in Production.
 */
export const CreateChannelAppInput = z.object({
  agent_id: idSchema("agent"),
  manager_id: idSchema("channel_app_manager"),
});
export type CreateChannelAppInput = z.infer<typeof CreateChannelAppInput>;

export const ChannelConnectionStatus = z.enum(["connected", "reconnect_required", "disconnected"]);
export type ChannelConnectionStatus = z.infer<typeof ChannelConnectionStatus>;
/** Which messages wake the connection's agent: `mention`, DMs, mentions and thread follow-ups. */
export const ChannelHandler = z.enum(["mention"]);
export type ChannelHandler = z.infer<typeof ChannelHandler>;

/**
 * An installed app: one team, one identity (in Slack, the app's bot user),
 * one agent. A `custom` connection is registered through the API instead,
 * for one agent, with no app. Its short ID comes from the same pool as
 * installations', so a channel tool never shares a name with an app tool.
 */
export const ChannelConnection = named(
  "ChannelConnection",
  z.object({
    id: idSchema("channel_connection"),
    workspace_id: idSchema("workspace"),
    provider: ChannelProvider,
    /** The generated app it installed; null for a `custom` connection. */
    app_id: idSchema("channel_app").nullable(),
    /** The agent it belongs to: its app's, or the one a `custom` connection was registered for. */
    agent_id: idSchema("agent").nullable(),
    short_id: InstallationShortId,
    label: z.string(),
    handler: ChannelHandler,
    status: ChannelConnectionStatus,
    team: z.object({ id: z.string(), name: z.string().nullable(), enterprise_id: z.string().nullable() }),
    /** Who the agent is in the team: the provider's ID and handle. */
    identity: z.object({ external_id: z.string(), handle: z.string() }),
    granted_scopes: z.array(z.string()),
    /** `custom`: where Zupflow posts the agent's messages, signed with the connection's secret; null otherwise. */
    delivery_url: z.string().nullable(),
    connected_at: instant.nullable(),
    last_event_at: instant.nullable(),
    created_at: instant,
    updated_at: instant,
  }),
);
export type ChannelConnection = z.infer<typeof ChannelConnection>;

export const ChannelConnectionListQuery = PageQuery.extend({
  agent_id: idSchema("agent")
    .optional()
    .describe("Only this agent's connections. A malformed or unknown ID matches nothing."),
  provider: z.string().optional().describe("Only this provider's connections. An unknown provider matches nothing."),
});
export type ChannelConnectionListQuery = z.infer<typeof ChannelConnectionListQuery>;

export const ChannelConversationKind = z.enum(["channel", "private_channel", "dm", "group_dm"]);
export type ChannelConversationKind = z.infer<typeof ChannelConversationKind>;

/** An ID from your own chat: 1 to 100 characters, surrounding spaces ignored. */
const customId = z.string().trim().min(1).max(100);

/**
 * Registers your own chat as a `custom` connection for one agent: its team
 * (your tenant), the identity the agent posts as there, and `delivery_url`,
 * the `https://` endpoint Zupflow posts the agent's messages to (`422
 * insecure_url` otherwise). The connection is `connected` at once, with the
 * agent's channel on it at its defaults. One live `custom` connection per
 * agent and team (`409 channel_connection_exists`). Developers and API keys;
 * the Console can't in Production (`403 console_read_only_in_production`).
 */
export const CreateChannelConnectionInput = z.object({
  provider: z.literal("custom"),
  agent_id: idSchema("agent"),
  /** 1 to 40 characters; the identity's handle when left out. */
  label: z.string().trim().min(1).max(40).optional(),
  /** Up to 2,000 characters, `https://`, with no user name, password or fragment. */
  delivery_url: z.string().max(2000),
  team: z.object({ id: customId, name: z.string().trim().min(1).max(300).nullable().optional() }),
  identity: z.object({ external_id: customId, handle: customId }),
});
export type CreateChannelConnectionInput = z.infer<typeof CreateChannelConnectionInput>;

/** A conversation in your chat, as an event names it. */
const customConversation = z.object({
  id: customId,
  kind: ChannelConversationKind,
  /** Null for a DM. */
  name: z.string().trim().min(1).max(300).nullable().optional(),
});

/**
 * A new message in your chat. `thread_id` is the thread's first message,
 * absent or null at the top level: a top-level message in a channel starts
 * its own thread, and a DM's top level is one thread, so one session.
 * `mentions_agent` says it mentions the connection's identity; `mentions`
 * are other people's IDs. Text is kept as sent, up to 40,000 characters.
 */
export const CustomMessageCreated = z.object({
  type: z.literal("message.created"),
  /** Your ID for this delivery; a message is recorded once by its own ID whatever this says. */
  event_id: z.string().trim().min(1).max(200),
  conversation: customConversation,
  message: z.object({
    id: customId,
    thread_id: customId.nullable().optional(),
    text: z.string().max(40000),
    sent_at: instant,
  }),
  sender: z.object({
    id: customId,
    name: z.string().trim().min(1).max(300),
    handle: z.string().trim().min(1).max(100).nullable().optional(),
    /** An app or integration posting automatically. */
    is_automated: z.boolean().optional(),
  }),
  mentions_agent: z.boolean(),
  mentions: z.array(customId).max(50).optional(),
});
/** A message's new text; only a message Zupflow kept changes, beside what it first said. */
export const CustomMessageEdited = z.object({
  type: z.literal("message.edited"),
  event_id: z.string().trim().min(1).max(200),
  conversation: z.object({ id: customId }),
  message: z.object({ id: customId, text: z.string().max(40000), edited_at: instant.optional() }),
});
/** A message deleted. */
export const CustomMessageDeleted = z.object({
  type: z.literal("message.deleted"),
  event_id: z.string().trim().min(1).max(200),
  conversation: z.object({ id: customId }),
  message: z.object({ id: customId, deleted_at: instant.optional() }),
});

/**
 * What your chat sends a `custom` connection. A message is recorded once
 * per conversation and message ID: sending it again answers
 * `duplicate: true` and changes nothing.
 */
export const ChannelConnectionEvent = named(
  "ChannelConnectionEvent",
  z.discriminatedUnion("type", [CustomMessageCreated, CustomMessageEdited, CustomMessageDeleted]),
);
export type ChannelConnectionEvent = z.infer<typeof ChannelConnectionEvent>;

/**
 * `recorded`: the event changed what Zupflow keeps; `duplicate`: it was
 * recorded before. `message_id` is Zupflow's ID for the message a
 * `message.created` names, the same however often the event is sent, and
 * `null` for an edit or a deletion. Keep it to find the run that takes the
 * message in: `GET /v1/workspaces/{ws}/runs?channel_message_id=`, and each
 * run's `channel.messages`.
 */
export const ChannelConnectionEventResult = named(
  "ChannelConnectionEventResult",
  z.object({
    recorded: z.boolean(),
    duplicate: z.boolean(),
    message_id: idSchema("channel_message").nullable(),
  }),
);
export type ChannelConnectionEventResult = z.infer<typeof ChannelConnectionEventResult>;

/**
 * What Zupflow posts to a `custom` connection's `delivery_url`, signed with
 * its secret (`Zupflow-Signature`, as webhooks). `send_id` is the same on
 * every attempt of one send: Zupflow sends a post again with the same
 * `send_id` when an answer was lost, so treat a repeat as the first.
 * Answer `message.post` with `{ "message_id": "…" }`, your ID for it; any
 * `2xx` is done. `429` waits, `5xx` and timeouts are tried again, `401` or
 * `403` refuse that call (the next is still made), `404` on a delete is done.
 */
export const CustomChannelDelivery = named(
  "CustomChannelDelivery",
  z.object({
    type: z.enum(["message.post", "message.edit", "message.delete", "reaction.add", "reaction.remove"]),
    conversation_id: z.string(),
    /** The thread to post in; null at a DM's top level, and for edits, deletes and reactions. */
    thread_id: z.string().nullable(),
    /** The message an edit, delete or reaction is for. */
    message_id: z.string().optional(),
    /** Markdown, for a post or an edit. */
    text: z.string().optional(),
    /** An emoji's name, for a reaction. */
    emoji: z.string().optional(),
    send_id: z.string(),
  }),
);
export type CustomChannelDelivery = z.infer<typeof CustomChannelDelivery>;
/** What every channel delivery carries, whatever its type: a type may be added later, as webhook events are. */
export const ChannelDeliveryEnvelope = z.looseObject({ type: z.string(), send_id: z.string() });
export type ChannelDeliveryEnvelope = z.infer<typeof ChannelDeliveryEnvelope>;

/** A label of 1 to 40 characters, and the handler. */
export const UpdateChannelConnectionInput = z.object({
  label: z.string().trim().min(1).max(40).optional(),
  handler: ChannelHandler.optional(),
});
export type UpdateChannelConnectionInput = z.infer<typeof UpdateChannelConnectionInput>;

/** A conversation the connection has seen a message in. */
export const ChannelConversation = named(
  "ChannelConversation",
  z.object({
    id: idSchema("channel_conversation"),
    workspace_id: idSchema("workspace"),
    connection_id: idSchema("channel_connection"),
    /** The provider's ID for it (Slack: the channel ID). */
    external_id: z.string(),
    kind: ChannelConversationKind,
    /** Null for a DM, and when the provider doesn't say. */
    name: z.string().nullable(),
    /**
     * Shared with another organization (Slack Connect). An agent's runs that
     * start here once it's shared have no memory: no memory tools, and
     * nothing recalled.
     */
    is_external: z.boolean(),
    /** Whether the connection's identity is in it. */
    identity_is_member: z.boolean(),
    last_message_at: instant.nullable(),
    /** The conversation breaker paused agents here until then; null when it isn't paused. */
    paused_until: instant.nullable(),
    created_at: instant,
  }),
);
export type ChannelConversation = z.infer<typeof ChannelConversation>;

/** Most recent message first. `q` matches the name, case-insensitively. */
export const ChannelConversationListQuery = PageQuery.extend({
  q: z.string().optional(),
  kind: ChannelConversationKind.optional(),
});
export type ChannelConversationListQuery = z.infer<typeof ChannelConversationListQuery>;

export const ChannelMessageDirection = z.enum(["inbound", "outbound"]);
export type ChannelMessageDirection = z.infer<typeof ChannelMessageDirection>;

/** Who wrote a message, as the connection saw them. */
export const ChannelPerson = named(
  "ChannelPerson",
  z.object({
    id: idSchema("channel_person"),
    handle: z.string().nullable(),
    display_name: z.string().nullable(),
    /** Posts automatically: an app, or another agent. */
    is_automated: z.boolean(),
  }),
);
export type ChannelPerson = z.infer<typeof ChannelPerson>;

/**
 * A message in a conversation, as the agent reads it: its text rendered
 * once, when it arrived, and never rewritten. Kept for the organization's
 * retention period.
 */
export const ChannelMessage = named(
  "ChannelMessage",
  z.object({
    id: idSchema("channel_message"),
    workspace_id: idSchema("workspace"),
    connection_id: idSchema("channel_connection"),
    conversation_id: idSchema("channel_conversation"),
    /** The provider's ID for it (Slack: its `ts`). */
    external_id: z.string(),
    /** The thread it's in: its root's external ID; empty for a DM's top level. */
    thread_key: z.string(),
    direction: ChannelMessageDirection,
    /** Null for the connection's own (outbound) messages. */
    author: ChannelPerson.nullable(),
    text: z.string(),
    /** The provider's IDs of the people and identities it mentions, in order. */
    mentions: z.array(z.string()),
    /** Outbound: the run that sent it. */
    run_id: idSchema("run").nullable(),
    /** Outbound: the tool call that sent it; null when it was the run's output. */
    tool_call_id: idSchema("tool_call").nullable(),
    /** How many agent turns led to it: 0 when a person wrote it. */
    agent_hop: z.number().int(),
    sent_at: instant,
    edited_at: instant.nullable(),
    deleted_at: instant.nullable(),
    created_at: instant,
  }),
);
export type ChannelMessage = z.infer<typeof ChannelMessage>;

/** Newest first. `thread` keeps one thread's messages. */
export const ChannelMessageListQuery = PageQuery.extend({ thread: z.string().optional() });
export type ChannelMessageListQuery = z.infer<typeof ChannelMessageListQuery>;

/** Where the agent may send: the conversation it was woken in, that and the listed ones, or anywhere it's a member. */
export const ChannelAudience = z.enum(["origin", "listed", "anywhere"]);
export type ChannelAudience = z.infer<typeof ChannelAudience>;
/** Whether replies in a thread wake the agent without a mention: never, when it was the last addressed, or always. */
export const ThreadFollowUp = z.enum(["off", "when_last_addressed", "always"]);
export type ThreadFollowUp = z.infer<typeof ThreadFollowUp>;
/** Other agents' messages: ignored, or answered when they mention this one (up to `max_agent_hops`). */
export const AgentMessages = z.enum(["ignore", "mentions"]);
export type AgentMessages = z.infer<typeof AgentMessages>;
/** Who may wake the agent: anyone in the team, or only the people in `sender_list`. */
export const ChannelSenders = z.enum(["anyone", "listed"]);
export type ChannelSenders = z.infer<typeof ChannelSenders>;
/** Messages that arrive while a run is busy in the thread: joined into it (`steer`) or answered after it (`collect`). */
export const MidRun = z.enum(["steer", "collect"]);
export type MidRun = z.infer<typeof MidRun>;

export const ChannelPersona = named("ChannelPersona", z.object({ name: z.string(), avatar_url: z.url().nullable() }));
export type ChannelPersona = z.infer<typeof ChannelPersona>;

const agentChannelSettings = {
  /** Channel tools the agent may call here. */
  tools: z.array(z.string()),
  /** Subset of `tools` that pause the run for approval. */
  approval_required: z.array(z.string()),
  audience: ChannelAudience,
  /** With `listed`: conversations of this connection it may send to, besides the one it was woken in. */
  audience_conversations: z.array(idSchema("channel_conversation")),
  /** How its messages are signed, where the provider allows it; null uses the app's own name and icon. */
  persona: ChannelPersona.nullable(),
  answers_dms: z.boolean(),
  answers_mentions: z.boolean(),
  thread_follow_up: ThreadFollowUp,
  agent_messages: AgentMessages,
  /** 1 to 5: an agent's message carries one more hop than the run that sent it. */
  max_agent_hops: z.number().int(),
  mid_run: MidRun,
  senders: ChannelSenders,
  /** With `listed`: email addresses, each once (compared without case). */
  sender_list: z.array(z.string()),
  /** Whether automated accounts (apps, integrations) may wake it. */
  allow_automated: z.boolean(),
  /** Whether people from other organizations in shared conversations (Slack Connect) may wake it. */
  allow_external: z.boolean(),
  /** Post a channel run's answer in the thread it came from. Runs started through the API never post on their own. */
  reply_with_output: z.boolean(),
};

/** An agent on one of its own connections: its channel tools and what it answers. */
export const AgentChannel = named(
  "AgentChannel",
  z.object({
    id: idSchema("agent_channel"),
    workspace_id: idSchema("workspace"),
    agent_id: idSchema("agent"),
    connection_id: idSchema("channel_connection"),
    ...agentChannelSettings,
    created_at: instant,
    updated_at: instant,
  }),
);
export type AgentChannel = z.infer<typeof AgentChannel>;

/**
 * The creating response, the only one that carries `signing_secret`
 * (`chsec_test_…` or `chsec_live_…`): every delivery to `delivery_url` is
 * signed with it, as webhooks are (`Zupflow-Signature: t=…,v1=…`, an
 * HMAC-SHA256 of `"<t>.<raw body>"`). Shown once.
 */
export const CreatedChannelConnection = named(
  "CreatedChannelConnection",
  z.object({ connection: ChannelConnection, agent_channel: AgentChannel, signing_secret: z.string() }),
);
export type CreatedChannelConnection = z.infer<typeof CreatedChannelConnection>;

/**
 * Every setting, replacing what was there. The connection must be the
 * agent's own app's (`422 not_agents_app`) and not disconnected
 * (`409 channel_connection_disconnected`). Tools must be channel tools
 * (`422 unknown_tool`), none the organization denies (`422 tool_denied`),
 * each it sets to `approve` in `approval_required`
 * (`422 approval_required_by_policy`), and `approval_required` within
 * `tools` (`422 approval_outside_grant`). `senders: listed` needs a
 * `sender_list` (`422 sender_list_required`) of addresses each once
 * (`422 duplicate_sender`), and not on a `custom` connection, whose chat
 * gives no emails (`422 senders_not_supported`), nor tools that connection
 * can't do (`422 tool_not_offered`, see `channelToolsOf`); `audience_conversations` must be this
 * connection's (`422 unknown_conversation`).
 */
export const PutAgentChannelInput = z.object({
  ...agentChannelSettings,
  /** A name of 1 to 80 characters, and an `https://` avatar or none. */
  persona: z
    .object({
      name: z.string().trim().min(1).max(80),
      avatar_url: z
        .string()
        .regex(/^https:\/\/\S+$/)
        .nullable(),
    })
    .nullable(),
  max_agent_hops: z.number().int().min(1).max(5),
  /** Up to 500 addresses of up to 320 characters. */
  sender_list: z.array(z.email().max(320)).max(500),
});
export type PutAgentChannelInput = z.infer<typeof PutAgentChannelInput>;

/** What an agent channel starts with when an install creates it: a fresh copy each call. */
export function agentChannelDefaults(): PutAgentChannelInput {
  return {
    tools: [],
    approval_required: [],
    audience: "origin",
    audience_conversations: [],
    persona: null,
    answers_dms: true,
    answers_mentions: true,
    thread_follow_up: "when_last_addressed",
    agent_messages: "ignore",
    max_agent_hops: 3,
    mid_run: "steer",
    senders: "anyone",
    sender_list: [],
    allow_automated: false,
    allow_external: false,
    reply_with_output: true,
  };
}

/**
 * The tools every channel gives an agent, with what each does and its level
 * until the organization sets one. Sending anywhere but the thread waits
 * for approval; deleting is denied.
 */
export const CHANNEL_TOOLS = {
  list_conversations: { effect: "read", level: "allow" },
  get_conversation: { effect: "read", level: "allow" },
  read_messages: { effect: "read", level: "allow" },
  read_thread: { effect: "read", level: "allow" },
  search_messages: { effect: "read", level: "allow" },
  find_people: { effect: "read", level: "allow" },
  get_person: { effect: "read", level: "allow" },
  get_attachment: { effect: "read", level: "allow" },
  reply: { effect: "write", level: "allow" },
  send_message: { effect: "write", level: "approve" },
  send_direct_message: { effect: "write", level: "approve" },
  react: { effect: "write", level: "allow" },
  edit_message: { effect: "write", level: "allow" },
  delete_message: { effect: "destructive", level: "deny" },
} as const satisfies Record<string, { effect: ToolEffect; level: ToolLevel }>;
export type ChannelToolName = keyof typeof CHANNEL_TOOLS;
export const CHANNEL_TOOL_NAMES = Object.keys(CHANNEL_TOOLS) as ChannelToolName[];
/**
 * The channel tools an agent can be granted on a provider's connection. A
 * custom chat can't open a DM or hand over attachments, so those two are
 * refused there (`422 tool_not_offered`).
 */
export function channelToolsOf(provider: ChannelProvider): ChannelToolName[] {
  return provider === "custom"
    ? CHANNEL_TOOL_NAMES.filter((tool) => tool !== "get_attachment" && tool !== "send_direct_message")
    : CHANNEL_TOOL_NAMES;
}

/**
 * The organization's level for one channel tool, in both environments.
 * Unlike an app's suggested level, a channel tool's default is Zupflow's
 * own and in force until someone sets another (`confirmed`).
 */
export const ChannelToolLevel = named(
  "ChannelToolLevel",
  z.object({
    provider: ChannelProvider,
    tool: z.string(),
    level: ToolLevel,
    /** Set by a person; false while it's the default. */
    confirmed: z.boolean(),
    effect: ToolEffect,
    updated_at: instant.nullable(),
    /** Who set it; null for the default, or when they're gone. */
    updated_by: User.nullable(),
  }),
);
export type ChannelToolLevel = z.infer<typeof ChannelToolLevel>;

/**
 * Sets levels by tool name, each confirmed; 1 to the provider's tool count,
 * each tool once, every one a channel tool (`422 unknown_tool`). Agent
 * channels already holding a tool aren't rewritten when its level tightens:
 * a denied call is refused when it's made.
 */
export const UpdateChannelToolLevelsInput = z.object({
  provider: ChannelProvider,
  levels: z
    .array(z.object({ tool: z.string(), level: ToolLevel }))
    .min(1)
    .max(CHANNEL_TOOL_NAMES.length),
});
export type UpdateChannelToolLevelsInput = z.infer<typeof UpdateChannelToolLevelsInput>;

/**
 * The organization's channel settings, both environments. The conversation
 * breaker pauses agents in a conversation for `breaker_pause_minutes` after
 * `breaker_runs` runs within `breaker_window_minutes`; messages are kept
 * `message_retention_days`. Until saved, the defaults, with `updated_at` null.
 */
export const ChannelSettings = named(
  "ChannelSettings",
  z.object({
    organization_id: idSchema("organization"),
    breaker_runs: z.number().int(),
    breaker_window_minutes: z.number().int(),
    breaker_pause_minutes: z.number().int(),
    message_retention_days: z.number().int(),
    updated_at: instant.nullable(),
    updated_by: User.nullable(),
  }),
);
export type ChannelSettings = z.infer<typeof ChannelSettings>;

export const CHANNEL_SETTINGS_DEFAULTS = {
  breaker_runs: 20,
  breaker_window_minutes: 10,
  breaker_pause_minutes: 10,
  message_retention_days: 30,
} as const;

/** Runs 1 to 200, minutes 1 to 1440, retention 1 to 365 days. */
export const UpdateChannelSettingsInput = z.object({
  breaker_runs: z.number().int().min(1).max(200),
  breaker_window_minutes: z.number().int().min(1).max(1440),
  breaker_pause_minutes: z.number().int().min(1).max(1440),
  message_retention_days: z.number().int().min(1).max(365),
});
export type UpdateChannelSettingsInput = z.infer<typeof UpdateChannelSettingsInput>;

/** A hosted Connect session that finished, with what it made. */
export const ChannelAppManagerConnectResult = named(
  "ChannelAppManagerConnectResult",
  z.object({ session: ConnectSession, channel_app_manager: ChannelAppManager }),
);
export type ChannelAppManagerConnectResult = z.infer<typeof ChannelAppManagerConnectResult>;
export const ChannelConnectionConnectResult = named(
  "ChannelConnectionConnectResult",
  z.object({ session: ConnectSession, channel_connection: ChannelConnection }),
);
export type ChannelConnectionConnectResult = z.infer<typeof ChannelConnectionConnectResult>;
/** What a finished hosted Connect session made: an installation, an app manager or a channel connection. */
export const ConnectResult = named(
  "ConnectResult",
  z.union([InstallationConnectResult, ChannelAppManagerConnectResult, ChannelConnectionConnectResult]),
);
export type ConnectResult = z.infer<typeof ConnectResult>;

/**
 * What the inbound endpoint answers the provider, in the provider's format,
 * not the envelope. Slack's URL check gets its `challenge` back; anything
 * else, null.
 */
export const ChannelInboundAnswer = named("ChannelInboundAnswer", z.object({ challenge: z.string().nullable() }));
export type ChannelInboundAnswer = z.infer<typeof ChannelInboundAnswer>;
/** The provider's event, as it sends it: verified against its signature before anything is read. */
export const ChannelInboundEvent = z.looseObject({ type: z.string() });

// ---------------------------------------------------------------------------
// Runs

/**
 * The tokens a model read and wrote, as its provider counted them.
 * `input_tokens` is every token the model read, those served from the
 * provider's prompt cache and those written to it included, whichever
 * provider served the run; the two cache counts are parts of it.
 */
const tokenFields = {
  input_tokens: z
    .number()
    .int()
    .describe("Every token the model read, those read from or written to the provider's prompt cache included."),
  output_tokens: z.number().int().describe("Every token the model wrote."),
  cache_read_input_tokens: z
    .number()
    .int()
    .describe("The part of `input_tokens` the provider served from its prompt cache."),
  cache_write_input_tokens: z
    .number()
    .int()
    .describe(
      "The part of `input_tokens` the provider wrote to its prompt cache. Providers that cache on their own report none.",
    ),
};

/** What a provider counted for one answer. */
export const TokenUsage = named("TokenUsage", z.object(tokenFields));
export type TokenUsage = z.infer<typeof TokenUsage>;

/**
 * What a run took: the tokens of every answer its provider returned, summed,
 * and the calls it sent.
 *
 * Every answer counts, whether or not it became a turn of the run: one that
 * came back after the run was cancelled, or after it failed, was still
 * answered, and is in these sums. A request that got no answer is in none of
 * them, since nobody knows what it took; `attempts_without_usage` says how
 * many of those the provider may have worked on. A run's requests, each with
 * its own count, are `GET /v1/workspaces/{ws}/runs/{run}/attempts`.
 */
export const RunUsage = named(
  "RunUsage",
  z.object({
    ...tokenFields,
    tool_calls: z.number().int().describe("Calls sent to an app's server, a channel or the agent's memory."),
    model_attempts: z.number().int().describe("Requests sent to the model, answered or not."),
    attempts_without_usage: z
      .number()
      .int()
      .describe(
        "The requests among `model_attempts` that timed out or were abandoned with no answer kept. The provider may have worked on them; their tokens are in no count here.",
      ),
  }),
);
export type RunUsage = z.infer<typeof RunUsage>;

/**
 * Where a request to the model stands. `prepared`: sent, or about to be, and
 * nothing came of it yet. `answered`: the provider answered, and its tokens
 * are counted. `abandoned`: the run moved on with no answer from it (its
 * worker stopped, or the run ended first). `unanswered`: the provider gave no
 * answer (it was unavailable, or took too long).
 */
export const ModelAttemptState = z.enum(["prepared", "answered", "abandoned", "unanswered"]);
export type ModelAttemptState = z.infer<typeof ModelAttemptState>;

/**
 * One request a run sent its model. A turn is asked again, as its next
 * attempt, when the provider gives no answer or the worker asking stops, so a
 * turn can have several; at most one of them is `committed`.
 */
export const ModelAttempt = named(
  "ModelAttempt",
  z.object({
    run_id: idSchema("run"),
    turn: z.number().int().describe("The turn it asks for, from 0."),
    attempt: z.number().int().describe("Its place among the turn's requests, from 1."),
    state: ModelAttemptState,
    committed: z
      .boolean()
      .describe(
        "Whether its answer became the run's turn. An `answered` attempt that isn't committed came back to a run that had moved on, or gave an answer no turn could be made of: its tokens are counted all the same.",
      ),
    timed_out: z.boolean().describe("`unanswered` because it was sent and no answer came in time."),
    /** The provider's model ID the run calls. */
    model: z.string(),
    /** The organization's model; `null` only from a server that doesn't hold organizations' models yet. */
    model_id: idSchema("model").nullable(),
    /** What the provider counted for its answer; `null` without one. */
    usage: TokenUsage.nullable(),
    created_at: instant,
    /** When it was answered, abandoned or given up on; `null` while the request is out. */
    finished_at: instant.nullable(),
  }),
);
export type ModelAttempt = z.infer<typeof ModelAttempt>;

/**
 * Every code a run fails with today, each with what it means. They fall in
 * three groups, which is what a product deciding what a failed run means to
 * its own users usually needs:
 *
 * The agent's own work: the run did what it was asked and didn't finish.
 * - `too_many_turns`: it took as many turns as it may without a final answer.
 * - `token_limit`: its answers took as many tokens as it may, in one of its three counts.
 * - `empty_output`: a channel run ended with no answer twice and never called `stay_silent`.
 *
 * The model provider: the request never got a usable answer.
 * - `model_out_of_credits`: the provider's account behind the connection's key has nothing left to spend.
 * - `model_key_invalid`: the provider refused the connection's key.
 * - `model_refused`: the provider refused this request with a key it accepts: the model isn't available to
 *   the account or in its region, or the provider flagged the conversation.
 * - `model_unavailable`: the model or its connection was removed, the provider no longer serves the model,
 *   or it gave no answer on any try.
 * - `model_failed`: any other failure of the provider's, an answer no turn can be made of, or a turn that
 *   timed out twice.
 *
 * What the run depends on.
 * - `installation_reconnect_required`: an installation's credential stopped working mid-run.
 * - `channel_session_removed`: a channel run used its session's memory when the session went with its
 *   agent's channel, connection or app.
 * - `run_unavailable`: nothing could take the run forward any more.
 */
export const RUN_ERROR_CODES = [
  "too_many_turns",
  "token_limit",
  "empty_output",
  "model_out_of_credits",
  "model_key_invalid",
  "model_refused",
  "model_unavailable",
  "model_failed",
  "installation_reconnect_required",
  "channel_session_removed",
  "run_unavailable",
] as const;
export const RunErrorCode = named("RunErrorCode", z.enum(RUN_ERROR_CODES));
export type RunErrorCode = z.infer<typeof RunErrorCode>;

/**
 * Why a run failed, or a call. `code` is stable: branch on it, never on
 * `message`. A run's is one of `RunErrorCode` today; it stays a string so
 * that a code added later is read by a client built before it, which should
 * treat one it doesn't know as it treats `model_failed`. A call's codes are
 * its own (`tool_refused`, `tool_error`, `tool_changed` and the like).
 */
export const RunError = named("RunError", z.object({ code: z.string(), message: z.string() }));
export type RunError = z.infer<typeof RunError>;

/** What woke the agent: a DM, a mention, or a reply in a thread it follows. */
export const ChannelWakeReason = z.enum(["direct_message", "mentioned", "thread_follow_up"]);
export type ChannelWakeReason = z.infer<typeof ChannelWakeReason>;

/** What became of channel messages a run took in: they started it, joined it mid-run, or were collected after it. */
export const ChannelMessagesOutcome = z.enum(["started", "steered", "collected"]);
export type ChannelMessagesOutcome = z.infer<typeof ChannelMessagesOutcome>;

/** Where a channel run came from. */
export const RunChannel = named(
  "RunChannel",
  z.object({
    connection_id: idSchema("channel_connection"),
    conversation_id: idSchema("channel_conversation"),
    thread_key: z.string(),
    /** The message that started it; null once retention removed it. */
    origin_message_id: idSchema("channel_message").nullable(),
    reason: ChannelWakeReason,
    /** The reason the agent gave `stay_silent`; null when it answered. */
    silent_reason: z.string().nullable(),
    /**
     * Every message the run took in, oldest first, with how: `started` (it
     * woke the agent and began the run), `steered` (it arrived while the
     * run worked, and joined it before its next turn) or `collected` (it
     * arrived while the session's run before worked, waited for it, and
     * began this one). A message one run takes in is taken in by no other.
     * One that retention removed is no longer listed.
     */
    messages: z.array(z.object({ message_id: idSchema("channel_message"), outcome: ChannelMessagesOutcome })),
  }),
);
export type RunChannel = z.infer<typeof RunChannel>;

export const RunTrigger = z.enum(["api", "console", "channel"]);
export type RunTrigger = z.infer<typeof RunTrigger>;

/**
 * What a run does with its agent's memory. `agent`: the agent's memory as
 * it's set (its own type, the organization's default, or none). `off`: the
 * run recalls nothing, and the agent's memory tools stay offered, so its
 * prompt is the same, but every call to one is refused.
 */
export const RunMemory = z.enum(["agent", "off"]);
export type RunMemory = z.infer<typeof RunMemory>;

const runFields = {
  id: idSchema("run"),
  workspace_id: idSchema("workspace"),
  agent_id: idSchema("agent"),
  agent_name: z.string(),
  session_id: idSchema("session"),
  trigger: RunTrigger,
  /** Where a `channel` run came from; null for any other. */
  channel: RunChannel.nullable(),
  memory: RunMemory.describe("What the run was started with. A `channel` run's is `agent`."),
  status: RunStatus,
  input: z.string(),
  output: z.string().nullable(),
  usage: RunUsage,
  /**
   * What the run may take. Its agent's limits when it started, tightened by
   * what the run was started with, are fixed from then on; a count neither
   * set follows the deployment's default, shown as it is now. `max_turns`
   * is always a number; a token count is `null` where nothing limits it.
   */
  limits: RunLimits,
  /**
   * What ended a completed run before its agent was done: `limit` for a run
   * that reached one of its limits and was told to wrap up (`limits.on_limit`),
   * whose `output` is the last answer it gave then. `null` for a run that
   * ended of its own, and for one that didn't complete.
   */
  ended_by: z.enum(["limit"]).nullable(),
  error: RunError.nullable(),
  created_at: instant,
  started_at: instant.nullable(),
  finished_at: instant.nullable(),
};
export const Run = named("Run", z.object(runFields));
export type Run = z.infer<typeof Run>;

/** A run listed across an organization's workspaces. */
export const OrganizationRun = named("OrganizationRun", z.object({ ...runFields, workspace: WorkspaceRef }));
export type OrganizationRun = z.infer<typeof OrganizationRun>;

export const CreateRunInput = z.object({
  input: z.string(),
  memory: RunMemory.optional().describe(
    "`agent` (the default): the agent's memory as it's set. `off`: the run recalls nothing, and every call to a memory tool is refused. Any other value is `400 validation_failed` (`fields.memory`).",
  ),
  limits: RunLimitsInput.optional().describe(
    "Limits for this run alone, each at or below its agent's (or, where the agent sets none, the deployment's default): a run can be held tighter than its agent, never looser. A count above the agent's is `422 limit_above_agent`, naming it (`fields[\"limits.max_turns\"]`); one left out or `null` takes the agent's. `on_limit` is the run's own to choose, either way.",
  ),
});
export type CreateRunInput = z.infer<typeof CreateRunInput>;

export const RunListQuery = z.object({
  agent_id: idSchema("agent").optional().describe("Only this agent's runs. A malformed or unknown ID matches nothing."),
  status: RunStatus.optional(),
  channel_message_id: idSchema("channel_message")
    .optional()
    .describe(
      "Only the run that took this channel message in (`channel.messages`): none until one does, and at most one for each agent that heard it. A malformed or unknown ID matches nothing.",
    ),
  cursor: z.string().optional(),
  limit: z
    .number()
    .int()
    .optional()
    .describe("Page size, 1 to 100 (default 25); values outside are clamped, and a non-integer means the default."),
});
export type RunListQuery = z.infer<typeof RunListQuery>;

export const OrganizationRunListQuery = z.object({
  environment: Environment.optional(),
  workspace_id: idSchema("workspace")
    .optional()
    .describe("Only this workspace's rows. A malformed or unknown ID matches nothing."),
  status: RunStatus.optional(),
  cursor: z.string().optional(),
  limit: z
    .number()
    .int()
    .optional()
    .describe("Page size, 1 to 100 (default 25); values outside are clamped, and a non-integer means the default."),
});
export type OrganizationRunListQuery = z.infer<typeof OrganizationRunListQuery>;

/** A call to a tool of one of the workspace's installations. */
export const InstallationToolCallRef = z.object({
  call_id: idSchema("tool_call"),
  installation_id: idSchema("installation"),
  installation_label: z.string(),
  app_name: z.string(),
  tool: z.string(),
});
export type InstallationToolCallRef = z.infer<typeof InstallationToolCallRef>;
/** A call to a channel tool, through one of the agent's channel connections. */
export const ChannelToolCallRef = z.object({
  call_id: idSchema("tool_call"),
  channel_connection_id: idSchema("channel_connection"),
  connection_label: z.string(),
  provider: ChannelProvider,
  tool: z.string(),
});
export type ChannelToolCallRef = z.infer<typeof ChannelToolCallRef>;
/**
 * A call to one of the agent's memory tools, in the memory type the run
 * started with: `kind` is the type's kind (`notes`), and `memory_type_name`
 * the type's name when the run started.
 */
export const MemoryToolCallRef = z.object({
  call_id: idSchema("tool_call"),
  memory_type_id: idSchema("memory_type"),
  memory_type_name: z.string(),
  kind: z.string(),
  tool: z.string(),
});
export type MemoryToolCallRef = z.infer<typeof MemoryToolCallRef>;
/** The tool a call targets: an installation's, a channel connection's, or the agent's memory's; only one. */
export const ToolCallRef = z.union([InstallationToolCallRef, ChannelToolCallRef, MemoryToolCallRef]);
export type ToolCallRef = z.infer<typeof ToolCallRef>;
const toolCall = <S extends z.ZodRawShape>(shape: S) =>
  z.union([InstallationToolCallRef.extend(shape), ChannelToolCallRef.extend(shape), MemoryToolCallRef.extend(shape)]);

export const ApprovalDecision = z.enum(["approved", "denied"]);
export type ApprovalDecision = z.infer<typeof ApprovalDecision>;

const runEventBase = {
  id: idSchema("run_event"),
  run_id: idSchema("run"),
  workspace_id: idSchema("workspace"),
  sequence: z.number().int(),
  created_at: instant,
};
const runEvent = <T extends string, D extends z.ZodType>(type: T, data: D) =>
  z.object({ ...runEventBase, type: z.literal(type), data });

export const RunEvent = named(
  "RunEvent",
  z.discriminatedUnion("type", [
    runEvent("run.queued", z.object({})),
    runEvent(
      "run.started",
      z.object({
        /** The provider's model ID the run calls. */
        model: z.string(),
        /**
         * The organization's model and the connection it's reached through,
         * fixed when the run starts: two connections can serve the same
         * provider model ID. `null` only from a server that doesn't hold
         * organizations' models yet.
         */
        model_id: idSchema("model").nullable(),
        connection_id: idSchema("model_connection").nullable(),
      }),
    ),
    runEvent(
      "model.answered",
      z.object({
        turn: z.number().int(),
        attempt: z.number().int(),
        /** The provider's model ID that answered. */
        model: z.string(),
        /** What the provider counted for this answer alone. */
        usage: TokenUsage,
        /**
         * Whether the answer became the run's turn. `false` for one that came
         * back to a run that had moved on, which can follow the event that
         * ended the run.
         */
        committed: z.boolean(),
      }),
    ),
    runEvent("message.assistant", z.object({ text: z.string() })),
    runEvent(
      "channel_messages.received",
      z.object({
        outcome: ChannelMessagesOutcome,
        connection_id: idSchema("channel_connection"),
        conversation_id: idSchema("channel_conversation"),
        message_ids: z.array(idSchema("channel_message")),
      }),
    ),
    runEvent("tool_call.started", toolCall({ arguments: z.unknown() })),
    runEvent("tool_call.completed", toolCall({ result: z.unknown(), duration_ms: z.number() })),
    runEvent("tool_call.failed", toolCall({ error: RunError, duration_ms: z.number() })),
    runEvent("approval.requested", toolCall({ arguments: z.unknown() })),
    runEvent(
      "approval.resolved",
      z.object({
        call_id: idSchema("tool_call"),
        decision: ApprovalDecision,
        /** The API key that sent the decision. Who decided is the organization's business, not recorded here. */
        api_key_id: idSchema("api_key"),
      }),
    ),
    runEvent("run.stayed_silent", z.object({ reason: z.string() })),
    runEvent("run.completed", z.object({ usage: RunUsage })),
    runEvent("run.failed", z.object({ error: RunError, usage: RunUsage })),
    runEvent("run.cancelled", z.object({ cancelled_by: z.string(), usage: RunUsage })),
  ]),
);
export type RunEvent = z.infer<typeof RunEvent>;
export type RunEventType = RunEvent["type"];

/**
 * The decision your product made on the call a run waits for. A denial's
 * optional `reason` (trimmed, up to 500 characters) goes back to the agent's
 * model as the call's result, so it can continue without it; without one, the
 * model reads that a person denied the call. A reason with an approval is
 * ignored.
 */
export const ResolveApprovalInput = z.object({
  call_id: idSchema("tool_call"),
  decision: ApprovalDecision,
  reason: z.string().max(500).optional(),
});
export type ResolveApprovalInput = z.infer<typeof ResolveApprovalInput>;

// ---------------------------------------------------------------------------
// Developer settings

export const ConnectSettings = named(
  "ConnectSettings",
  z.object({
    environment: Environment,
    /** Exact URLs Connect may return to. No wildcards. */
    return_urls: z.array(z.url()),
    /** Origins allowed to embed Connect and receive its browser messages. */
    allowed_origins: z.array(z.string()),
    updated_at: instant.nullable(),
  }),
);
export type ConnectSettings = z.infer<typeof ConnectSettings>;

export const UpdateConnectSettingsInput = z.object({
  return_urls: z.array(z.string()),
  allowed_origins: z.array(z.string()),
});
export type UpdateConnectSettingsInput = z.infer<typeof UpdateConnectSettingsInput>;

export const ApiKey = named(
  "ApiKey",
  z.object({
    id: idSchema("api_key"),
    organization_id: idSchema("organization"),
    environment: Environment,
    name: z.string(),
    /** Public selector shown in lists, e.g. `zf_live_9KcB`. */
    prefix: z.string(),
    last4: z.string(),
    created_by: User,
    created_at: instant,
    last_used_at: instant.nullable(),
    revoked_at: instant.nullable(),
  }),
);
export type ApiKey = z.infer<typeof ApiKey>;

/** Returned once, on creation. The secret is never readable again. */
export const CreatedApiKey = named("CreatedApiKey", z.object({ key: ApiKey, secret: z.string() }));
export type CreatedApiKey = z.infer<typeof CreatedApiKey>;

export const CreateApiKeyInput = z.object({ name: z.string(), environment: Environment });
export type CreateApiKeyInput = z.infer<typeof CreateApiKeyInput>;

export const WEBHOOK_EVENT_TYPES = [
  "installation.connected",
  "installation.reconnect_required",
  "installation.disconnected",
  "connect_session.completed",
  "connect_session.failed",
  "run.completed",
  "run.failed",
  "run.waiting_for_approval",
  "run.cancelled",
  "app.tools_changed",
  "channel_message.received",
  "channel_message.sent",
  "channel_app_manager.status_changed",
  "channel_app.status_changed",
  "channel_connection.status_changed",
  "channel_conversation.paused",
  "memory.saved",
  "memory.updated",
  "memory.forgotten",
] as const;
/**
 * The event types an endpoint can subscribe to. `webhook.test` is sent only
 * by the test button. `app.tools_changed` is sent when a listing of a
 * connected installation's tools changes one or more of them, once per
 * listing. `channel_app_manager.status_changed` is also sent, as `active`,
 * when a team is linked, through the API or hosted Connect. `memory.saved`,
 * `memory.updated` and `memory.forgotten` are sent when an agent's memory is
 * saved, its text changes, or it's forgotten: one for each memory
 * `deleteMemories` forgets, and none for the memories that go with their
 * agent, workspace or memory type.
 */
export const WebhookEventType = z.enum(WEBHOOK_EVENT_TYPES);
export type WebhookEventType = z.infer<typeof WebhookEventType>;

// ---------------------------------------------------------------------------
// Webhook events: the body of each delivery (decision 0017). Lean on purpose:
// what changed and where, never content; the consumer reads current state.

/** The workspace an event happened in, with your own ID for it so you can route without a lookup. */
export const WebhookEventWorkspace = named(
  "WebhookEventWorkspace",
  z.object({ id: idSchema("workspace"), external_id: z.string().nullable() }),
);

// Each event's `data`, with `status` narrowed to what that event means: a
// `run.completed` is always `completed`, so a server can't send otherwise.
const installationData = <S extends z.ZodType>(status: S) =>
  z.object({ object: z.literal("installation"), id: idSchema("installation"), app_id: idSchema("app"), status });
const connectSessionData = <S extends z.ZodType>(status: S) =>
  z.object({
    object: z.literal("connect_session"),
    id: idSchema("connect_session"),
    status,
    /** The installation it created or reconnected; null for a channel session, and when it didn't finish. */
    installation_id: idSchema("installation").nullable(),
    /**
     * A channel session's target, with what it made once completed: the app
     * manager it linked, or the connection it installed. Null for an app's
     * session.
     */
    target: ConnectTarget.nullable(),
    /** Why it didn't finish, e.g. `consent_denied`; null when it completed. */
    failure_code: z.string().nullable(),
  });
const runData = <S extends z.ZodType>(status: S) =>
  z.object({ object: z.literal("run"), id: idSchema("run"), agent_id: idSchema("agent"), status });

const channelMessageData = z.object({
  object: z.literal("channel_message"),
  id: idSchema("channel_message"),
  connection_id: idSchema("channel_connection"),
  conversation_id: idSchema("channel_conversation"),
});

// A memory's events name it, its agent and its type, and who wrote its text
// (a run's `origin` says when that may come from an app's content), never the
// text: `getMemory` reads it, until it's forgotten.
const memoryData = z.object({
  object: z.literal("memory"),
  id: idSchema("memory"),
  agent_id: idSchema("agent"),
  memory_type_id: idSchema("memory_type"),
  origin: MemoryOrigin,
});

const webhookEventName = (type: string) =>
  `${type.replace(/(^|[._])([a-z])/g, (_, __, c: string) => c.toUpperCase())}WebhookEvent`;

const envelopeFields = {
  /** Stable across every attempt and resend: deduplicate on it. */
  id: idSchema("webhook_event"),
  created_at: instant,
  environment: Environment,
  organization_id: idSchema("organization"),
};

function webhookEvent<T extends string, D extends z.ZodType, W extends z.ZodType>(type: T, data: D, workspace: W) {
  return named(webhookEventName(type), z.object({ ...envelopeFields, type: z.literal(type), workspace, data }));
}

/** Every delivery body, by `type`. */
export const WebhookEvent = named(
  "WebhookEvent",
  z.discriminatedUnion("type", [
    webhookEvent(
      "installation.connected",
      installationData(InstallationStatus.extract(["connected"])),
      WebhookEventWorkspace,
    ),
    webhookEvent(
      "installation.reconnect_required",
      installationData(InstallationStatus.extract(["reconnect_required"])),
      WebhookEventWorkspace,
    ),
    webhookEvent(
      "installation.disconnected",
      installationData(InstallationStatus.extract(["disconnected"])),
      WebhookEventWorkspace,
    ),
    webhookEvent(
      "connect_session.completed",
      connectSessionData(ConnectSessionStatus.extract(["completed"])),
      WebhookEventWorkspace,
    ),
    webhookEvent(
      "connect_session.failed",
      connectSessionData(ConnectSessionStatus.extract(["failed", "expired", "cancelled"])),
      WebhookEventWorkspace,
    ),
    webhookEvent("run.completed", runData(RunStatus.extract(["completed"])), WebhookEventWorkspace),
    webhookEvent("run.failed", runData(RunStatus.extract(["failed"])), WebhookEventWorkspace),
    webhookEvent(
      "run.waiting_for_approval",
      runData(RunStatus.extract(["waiting_for_approval"])),
      WebhookEventWorkspace,
    ),
    webhookEvent("run.cancelled", runData(RunStatus.extract(["cancelled"])), WebhookEventWorkspace),
    // A connected installation's app listed a tool with a new definition: review it before calls use it.
    webhookEvent(
      "app.tools_changed",
      installationData(InstallationStatus.extract(["connected"])),
      WebhookEventWorkspace,
    ),
    // A message reached one of the workspace's channel connections, or one of its agents sent one.
    webhookEvent("channel_message.received", channelMessageData, WebhookEventWorkspace),
    webhookEvent("channel_message.sent", channelMessageData, WebhookEventWorkspace),
    webhookEvent(
      "channel_app_manager.status_changed",
      z.object({
        object: z.literal("channel_app_manager"),
        id: idSchema("channel_app_manager"),
        status: ChannelAppManagerStatus,
      }),
      WebhookEventWorkspace,
    ),
    webhookEvent(
      "channel_app.status_changed",
      z.object({
        object: z.literal("channel_app"),
        id: idSchema("channel_app"),
        agent_id: idSchema("agent"),
        status: ChannelAppStatus,
      }),
      WebhookEventWorkspace,
    ),
    webhookEvent(
      "channel_connection.status_changed",
      z.object({
        object: z.literal("channel_connection"),
        id: idSchema("channel_connection"),
        app_id: idSchema("channel_app").nullable(),
        status: ChannelConnectionStatus,
      }),
      WebhookEventWorkspace,
    ),
    // The conversation breaker paused agents in a conversation until `paused_until`.
    webhookEvent(
      "channel_conversation.paused",
      z.object({
        object: z.literal("channel_conversation"),
        id: idSchema("channel_conversation"),
        connection_id: idSchema("channel_connection"),
        paused_until: instant,
      }),
      WebhookEventWorkspace,
    ),
    // An agent's memory saved (from a run, the API or the Console), its text changed, or forgotten.
    webhookEvent("memory.saved", memoryData, WebhookEventWorkspace),
    webhookEvent("memory.updated", memoryData, WebhookEventWorkspace),
    webhookEvent("memory.forgotten", memoryData, WebhookEventWorkspace),
    // The test button's event belongs to no workspace.
    webhookEvent(
      "webhook.test",
      z.object({ object: z.literal("webhook_endpoint"), id: idSchema("webhook_endpoint") }),
      z.null(),
    ),
  ]),
);
export type WebhookEvent = z.infer<typeof WebhookEvent>;
/** Every type a delivery can carry: the subscribable ones and `webhook.test`. */
export type WebhookDeliveryType = WebhookEvent["type"];
export const WEBHOOK_DELIVERY_TYPES = WebhookEvent.options.map((variant) => variant.shape.type.value);

/**
 * What every delivery has, whatever its type, including types added after a
 * client was built. Open, like every contract object: fields added later pass
 * through.
 */
export const WebhookEventEnvelope = named(
  "WebhookEventEnvelope",
  z.looseObject({
    ...envelopeFields,
    type: z.string(),
    workspace: WebhookEventWorkspace.nullable(),
    // Any object's ID, including kinds added after this client: checked as a string, not by prefix.
    data: z.looseObject({ object: z.string(), id: z.string() }),
  }),
);
export type WebhookEventEnvelope = z.infer<typeof WebhookEventEnvelope>;

/**
 * An endpoint's last answer: its HTTP status, or `0` when none came back (a
 * timeout, a network error, a refused destination). Only the endpoint's own
 * answers count: when Zupflow can't send (its store or key service is down),
 * the test button answers `503 unavailable`, like any route whose store is
 * down, and nothing is recorded against the endpoint.
 */
export const WebhookDelivery = named(
  "WebhookDelivery",
  z.object({ status_code: z.number().int(), delivered_at: instant }),
);
export type WebhookDelivery = z.infer<typeof WebhookDelivery>;

export const WEBHOOK_DELIVERY_STATES = ["pending", "succeeded", "failed", "skipped"] as const;
export const WebhookDeliveryState = z.enum(WEBHOOK_DELIVERY_STATES);
export type WebhookDeliveryState = z.infer<typeof WebhookDeliveryState>;

/** Safe failure classes only: never the endpoint's response text or an internal error. */
export const WebhookDeliveryErrorClass = z.enum([
  "status",
  "refused",
  "redirected",
  "timeout",
  "too_large",
  "unreachable",
  "failed",
  "store_unavailable",
  "secret_unavailable",
]);
export type WebhookDeliveryErrorClass = z.infer<typeof WebhookDeliveryErrorClass>;

/** One recorded attempt, numbered from one within its delivery. */
export const WebhookDeliveryAttempt = named(
  "WebhookDeliveryAttempt",
  z.object({
    number: z.number().int().positive(),
    status_code: z.number().int().min(100).max(999).nullable(),
    error_class: WebhookDeliveryErrorClass.nullable(),
    attempted_at: instant,
    /** Null when this attempt predates duration recording. */
    duration_ms: z.number().int().nonnegative().nullable(),
  }),
);
export type WebhookDeliveryAttempt = z.infer<typeof WebhookDeliveryAttempt>;

/** A delivery to one endpoint; the legacy test-button answer stays `WebhookDelivery`. */
export const WebhookDeliverySummary = named(
  "WebhookDeliverySummary",
  z.object({
    id: idSchema("webhook_delivery"),
    organization_id: idSchema("organization"),
    endpoint_id: idSchema("webhook_endpoint"),
    event_id: idSchema("webhook_event"),
    environment: Environment,
    event_type: z.enum(WEBHOOK_DELIVERY_TYPES),
    event_created_at: instant,
    workspace: WebhookEventWorkspace.nullable(),
    state: WebhookDeliveryState,
    attempts: z.number().int().nonnegative(),
    last_status_code: z.number().int().min(100).max(999).nullable(),
    last_error: WebhookDeliveryErrorClass.nullable(),
    last_attempt_at: instant.nullable(),
    next_attempt_at: instant.nullable(),
    created_at: instant,
  }),
);
export type WebhookDeliverySummary = z.infer<typeof WebhookDeliverySummary>;

export const WebhookDeliveryDetail = named(
  "WebhookDeliveryDetail",
  WebhookDeliverySummary.extend({
    event: WebhookEvent,
    /**
     * Whether every recorded attempt has a history row. Older deliveries can
     * have only a summary. This says nothing about interrupted network calls.
     */
    attempt_history_complete: z.boolean(),
  }),
);
export type WebhookDeliveryDetail = z.infer<typeof WebhookDeliveryDetail>;

export const WebhookDeliveryListQuery = PageQuery.extend({
  workspace_id: idSchema("workspace").optional(),
  state: WebhookDeliveryState.optional(),
  event_type: z.enum(WEBHOOK_DELIVERY_TYPES).optional(),
});
export type WebhookDeliveryListQuery = z.infer<typeof WebhookDeliveryListQuery>;

export const WebhookEndpoint = named(
  "WebhookEndpoint",
  z.object({
    id: idSchema("webhook_endpoint"),
    organization_id: idSchema("organization"),
    environment: Environment,
    url: z.url(),
    description: z.string(),
    events: z.array(WebhookEventType),
    enabled: z.boolean(),
    signing_secret_last4: z.string(),
    /** The old secret's 24-hour overlap deadline; null once it is no longer active. */
    previous_signing_secret_expires_at: instant.nullable(),
    created_at: instant,
    last_delivery: WebhookDelivery.nullable(),
  }),
);
export type WebhookEndpoint = z.infer<typeof WebhookEndpoint>;

export const CreatedWebhookEndpoint = named(
  "CreatedWebhookEndpoint",
  z.object({ endpoint: WebhookEndpoint, signing_secret: z.string() }),
);
export type CreatedWebhookEndpoint = z.infer<typeof CreatedWebhookEndpoint>;

export const CreateWebhookEndpointInput = z.object({
  environment: Environment,
  url: z.string(),
  description: z.string(),
  events: z.array(WebhookEventType),
});
export type CreateWebhookEndpointInput = z.infer<typeof CreateWebhookEndpointInput>;
export const UpdateWebhookEndpointInput = z.object({
  url: z.string().optional(),
  description: z.string().optional(),
  events: z.array(WebhookEventType).optional(),
  enabled: z.boolean().optional(),
});
export type UpdateWebhookEndpointInput = z.infer<typeof UpdateWebhookEndpointInput>;

// ---------------------------------------------------------------------------
// Audit and usage

export const AuditActor = z.object({
  type: z.enum(["user", "api_key", "system"]),
  /** The user or API key; `null` for Zupflow itself (`system`). */
  id: AnyIdSchema.nullable(),
  name: z.string(),
});
export type AuditActor = z.infer<typeof AuditActor>;

export const AuditTarget = z.object({
  type: z.string(),
  /** `null` for targets that aren't objects, such as an environment's Connect settings. */
  id: AnyIdSchema.nullable(),
  name: z.string(),
});
export type AuditTarget = z.infer<typeof AuditTarget>;

export const AuditEvent = named(
  "AuditEvent",
  z.object({
    id: idSchema("audit_event"),
    organization_id: idSchema("organization"),
    workspace_id: idSchema("workspace").nullable(),
    /** The workspace the event happened in, named so the log reads on its own. */
    workspace: WorkspaceRef.nullable(),
    environment: Environment.nullable(),
    actor: AuditActor,
    action: z.string(),
    target: AuditTarget,
    created_at: instant,
  }),
);
export type AuditEvent = z.infer<typeof AuditEvent>;

export const AuditListQuery = z.object({
  workspace_id: idSchema("workspace")
    .optional()
    .describe("Only this workspace's rows. A malformed or unknown ID matches nothing."),
  cursor: z.string().optional(),
  limit: z
    .number()
    .int()
    .optional()
    .describe("Page size, 1 to 100 (default 50); values outside are clamped, and a non-integer means the default."),
});
export type AuditListQuery = z.infer<typeof AuditListQuery>;

const usageCounts = {
  runs: z.number().int(),
  failed_runs: z.number().int(),
  tool_calls: z.number().int(),
  ...tokenFields,
};

/** One UTC day of runs created that day, with their calls and tokens. */
export const UsageDay = named("UsageDay", z.object({ date: z.iso.date(), ...usageCounts }));
export type UsageDay = z.infer<typeof UsageDay>;

export const UsageReport = named(
  "UsageReport",
  z.object({
    environment: Environment,
    days: z.array(UsageDay),
    totals: z.object(usageCounts),
  }),
);
export type UsageReport = z.infer<typeof UsageReport>;
