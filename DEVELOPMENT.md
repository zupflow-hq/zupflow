# Developing Zupflow

The reference for working on this repository: running each part locally, the
backend's settings, the test suites, and how the Console is built. For what
Zupflow is and how to use it, start with the [README](README.md) and the
documentation. Read [`AGENTS.md`](AGENTS.md) for the rules every change follows.

## Repository layout

This repository is the monorepo for the platform: the developer **Console**,
the TypeScript **SDK**, the API **contract**, and the Rust **backend**, which
serves that contract. The Console can also run against an in-browser mock of
the API, with no backend at all.

```
apps/
  console/        Developer Console — Vite, React 19, TanStack Router + Query, shadcn/ui
  docs/           Documentation site — Astro Starlight, Markdown/MDX with React components
packages/
  contract/       @zupflow/contract — zod schemas, route table, generated openapi.json
  contract-tests/ @zupflow/contract-tests — the black-box suite every server must pass
  sdk/            @zupflow/sdk — HTTP transport, typed resource client, verifyWebhook
  brand/          B1 Precision brand kit (SVG/PNG/ICO) and usage notes
server/           The Rust backend — a Cargo workspace
  crates/zupflow-core/        Shared types and the external-resource traits: typed IDs, API errors, scopes,
                              KeyService, Cache, ObjectStore, EventBus, JobQueue, Metrics, Identity,
                              ModelProvider, ModelProviderCatalog, the organizations, workspaces, API key,
                              app, installation, tool, agent, model, run and webhook stores
  crates/zupflow-basic/       The basic implementations: local keys, an in-memory cache, local files,
                              an in-process event bus, in-process metrics, local sign-in, the scripted
                              model and model providers (development and tests only)
  crates/zupflow-sqlite/      The basic database: SQLite, its migrations, the stores, the job queue
  crates/zupflow-oidc/        Console sign-in through any OpenID Connect provider
  crates/zupflow-outbound/    The safe outbound HTTP path: public HTTPS only, no redirects, bounded
  crates/zupflow-mcp/         A minimal MCP client: lists a server's tools through the safe path
  crates/zupflow-providers/   The model provider adapters: OpenAI-compatible chat completions (OpenAI,
                              OpenRouter) and Anthropic Messages, and each provider's model list
  crates/zupflow-channels/    Channel providers: for now the fake one, which reads deliveries in Slack's
                              format and signs them as Slack does, with an in-memory team chat for tests
  crates/zupflow-contract/    Development only: the server and fixture the contract suite runs against
  crates/zupflow-taskboard/   Development only: Taskboard, a fake MCP app with its own OAuth, for end-to-end runs
  crates/zupflow-conformance/ The suites every implementation of a trait must pass
  crates/zupflow-server/      The API server (`zupflow` binary), on axum
```

## Getting started

Requires Node 22+ and pnpm 10.

```bash
pnpm install
pnpm dev
```

The Console opens on <http://localhost:5180>. Choose **Continue as Jordan Lee**
to explore the seeded Northwind organization (a fictional product that embeds
Zupflow), or **Create a new account** to walk through onboarding from an empty
organization.

Nobody joins an organization without accepting an invitation: after sign-in,
pending invitations are listed on the onboarding screen and under
**Invitations** in the user menu, each with **Accept** and **Decline**. Jordan
has one from Fernhill; signing up as `mei@northwind.example` shows Northwind's.

An invitation goes to an address, and stands only while whoever sent it (or
last changed its role) can still grant that role: removing or demoting them
withdraws it. Inviting an address whose invitation expired sends it again.
An account keeps the address it was created with: if the sign-in provider
later sends another one, invitations don't follow it, and only a sign-in that
verifies the original address can answer them (the backend answers `403
email_unverified` otherwise; the mock doesn't simulate verification).

With no `VITE_ZUPFLOW_API_URL` set, `pnpm dev` serves every request from the
mock API in `apps/console/src/mocks` through a service worker. Data is kept in
this browser's localStorage; **Reset demo data** in the user menu reseeds it.

The mock exists only in the dev server and tests. A build (`pnpm build`, in
any `--mode`) leaves it out, service worker included, and calls the API at
`VITE_ZUPFLOW_API_URL` (by default `/api` on the Console's own origin);
`scripts/check-build.mjs` fails the build if any of the mock is left in. A
preview build that runs on the mock must say so twice: `VITE_ZUPFLOW_MOCK=1
pnpm --filter @zupflow/console build --allow-mock`.

Every build carries a Content-Security-Policy in `index.html`: scripts only
from the Console's own files (no inline script), requests only to itself,
`VITE_ZUPFLOW_API_URL`'s origin and `VITE_ZUPFLOW_OIDC_ORIGINS` (the sign-in
provider's issuer, and its token endpoint's origin if different; set it at
build time for `oidc`, or sign-in is blocked), no plugins, no `<base>`, forms
to itself only. `check-build.mjs` checks it is there. A meta tag can't forbid
framing, so whatever serves the Console must also send `Content-Security-Policy:
frame-ancestors 'none'` and `X-Frame-Options: DENY`, as the dev and preview
servers do.

### The Console against the backend

Start the backend (below), then point the Console at it and tell the backend
where the Console is served from:

```bash
ZUPFLOW_CONSOLE_ORIGIN=http://localhost:5180 pnpm --filter @zupflow/server dev
VITE_ZUPFLOW_API_URL=http://localhost:8080 pnpm dev
```

The Console asks the API how to sign in (`GET /v1/sign-in-settings`). With
`local` nobody signs in: the Console is the server's built-in owner, and says
so in the user menu. With `oidc` it signs in at the provider with the
authorization code flow and PKCE, at the redirect URI
`{Console origin}/sign-in/callback`, and sends the provider's ID token, which
the API verifies. The provider's client for the Console must be a public one
(no secret) that allows that redirect URI and answers its token endpoint
cross-origin. The ID token is kept in the tab's `sessionStorage` until it
expires, and a refresh token, if the provider issues one, in memory only;
signing out forgets both but doesn't end the provider's own session. A reload
or a new tab drops the refresh token, so that session lasts until its ID token
expires. Script running on the Console's origin could read the ID token from
`sessionStorage`; the CSP is what keeps foreign script off it. The
alternatives, memory only (sign in again on every reload) or a backend session
cookie, trade that for convenience or a server-side session.

### The backend

Requires Rust (the version is pinned in `server/rust-toolchain.toml`; rustup
picks it up).

```bash
pnpm --filter @zupflow/server dev   # or: cd server && ZUPFLOW_IDENTITY=local ZUPFLOW_MODEL_PROVIDER=scripted cargo run --bin zupflow
```

It listens on `127.0.0.1:8080` (`ZUPFLOW_LISTEN`), keeps its data in one
SQLite file (`ZUPFLOW_DATABASE`, default `zupflow.db`, created readable by its
owner only) and logs JSON (`ZUPFLOW_LOG`, a tracing filter). An invalid, empty
or non-UTF-8 value stops startup rather than falling back.

`ZUPFLOW_IDENTITY` is required: there's no default, and unset stops startup.
The `dev` script sets `ZUPFLOW_IDENTITY=local` (and the scripted model
providers, below), for one person on their own machine: no sign-in, every
Console request is one built-in owner (`owner@local.invalid`). It exists only in a build with the `local-identity`
feature (on by default; a build without it refuses `local`). Because that trusts
anyone who can reach the port, the server refuses to start with it on
anything but a loopback address, and answers only requests addressed to
`localhost`, `127.0.0.1` or `[::1]` and its port, so a web page can't reach it
through DNS rebinding. Browser requests must come from an allowed origin: the
server's own, or one listed in `ZUPFLOW_ALLOWED_ORIGINS` (comma-separated,
like `http://localhost:5173`). Request bodies must be `application/json`.

For a team, `ZUPFLOW_IDENTITY=oidc` signs the Console in through any OpenID
Connect provider: set `ZUPFLOW_OIDC_ISSUER` (the `iss` of its tokens) and
`ZUPFLOW_OIDC_AUDIENCE` (the Console's client ID), and optionally
`ZUPFLOW_OIDC_JWKS_URL` to skip discovery. The server then verifies the
provider's ID token as the bearer and may listen on any address.
`GET /v1/sign-in-settings`, which needs no credential, tells the Console the
mode, and for `oidc` the issuer and client ID.

`ZUPFLOW_CONSOLE_ORIGIN` is the origin the Console is served from when it
isn't the API's own (like `http://localhost:5180`). The guard admits it, and
the server answers CORS for it and for no other origin: its preflights, and
every answer it receives, errors included. CORS never allows credentials; the
Console sends its token itself. Unset, no origin gets CORS. Like every
`ZUPFLOW_*` setting, an invalid value (not exactly one origin) stops startup.

The server's own secret, `ZUPFLOW_SECRET_KEY` (32 bytes, base64:
`openssl rand -base64 32`), keys what must not be guessable from the database:
API keys (`zf_test_…`, `zf_live_…`) are stored as an HMAC under it, and so are
idempotency fingerprints, and the key that seals apps' OAuth client secrets is
derived from it. With `local` it's optional: the server generates one on first
start and keeps it in the database. With `oidc` it's required, so it lives
outside the database. Changing it invalidates every API key and every stored
client secret.

`ZUPFLOW_PUBLIC_URL` is the origin providers and browsers reach the server at
(default `http://localhost:{port}`). An app's OAuth redirect URI is built on it:
`{ZUPFLOW_PUBLIC_URL}/connect/oauth/callback`, one per deployment, registered
once per OAuth client.

So far it serves `/health`, `/ready`, `/v1/sign-in-settings`, `/v1/me`, the
signed-in person's invitations (accepted or declined only by the person whose
verified email was invited), organizations, members,
workspaces, API keys, the memory kinds it serves with the organization's
memory types and its default one, what each agent remembers in its workspace,
catalog and workspace apps with their client
configurations, the apps available to a workspace, installations (read,
renamed, disconnected and deleted), and Connect's settings and sessions with
the hosted page's read, cancel and a token app's credentials, checked against
the app's inputs and verified at its `verify_url` through the safe outbound
path. An OAuth app's consent starts from the hosted page with a single-use
`state` and PKCE; the provider sends the browser to
`/connect/oauth/callback`, which exchanges the code with the client's secret
(HTTP Basic), identifies the account at the app's `identity_url`, seals the
tokens for the installation and sends the browser back to the hosted page;
every other path answers the API's `404` envelope, and an unsupported method
on a served path the `405` one.

The hosted Connect page itself is served too, at
`{ZUPFLOW_PUBLIC_URL}/connect/{reference}`: a small page of its own in
`server/crates/zupflow-server/connect-page` (one stylesheet, one script, built
into the binary), with none of the Console's code. The server renders each
state with everything escaped; the script sends the token form, the OAuth
start and the cancel to the hosted Connect API on the same origin. The request
guard admits that public origin for hosted Connect's paths only (`/connect/…`
and `/v1/connect/sessions/…`), never for a Console or workspace route, and
answers it no CORS. The page's Content-Security-Policy allows only its own
files (pinned by integrity hashes), one inline style by its hash, requests and
forms to itself, and no script sinks; it may be framed only by the session's
environment's `allowed_origins` (by nobody when there are none; `http://localhost`
only in Sandbox), and only they hear
`postMessage({ type: "zupflow.connect.finished", session_id, status })` when it
finishes, from an opener or a parent frame. The message is a hint, not a
result: an embedder checks its origin, then reads the session through the API
(`GET /v1/workspaces/{ws}/connect-sessions/{session}`) before believing it,
and keeps polling, since a window the provider's sign-in passed through may
have lost its opener. The Console does exactly that, and hears the message only
when its origin is among the allowed ones. The page sends no referrer, is never
cached (its files are, for a year, each at an address naming its version), and
the link's reference, a bearer secret, is never logged or written into the
page. A link that names no session, one that expired, and one used more than
five minutes past its expiry all answer the same generic `404` page, and the
hosted API's `GET /v1/connect/sessions/{reference}` the same `404` as no
session; until then a used link shows its outcome, so the OAuth callback can
send the browser back to it. A session whose app is gone shows the generic page
too. When it finishes in a popup, the page tells the opener and closes; in a
tab, a completed session sends the person to its return URL, told
`zupflow_session` (replacing any it carried), only while that URL is still on
the allowlist.

It also serves agents and their grants: a grant names tools of one installation of the
same workspace, and only tools that installation's registry holds and doesn't
hold as gone (`422 unknown_tool`, `422 tool_gone`); a tool that goes later
stays in the grant, refused when called.

Tool permissions (decision 0040) are served too: the organization's tool
policy (`manual` mode, and the level for tools nobody has confirmed a level
for, `approve` or `deny`) and its level per catalog app and tool name
(`allow`, `approve`, `deny`). Every member and the organization's API keys
read them; owners and admins change them from the Console. Discovery suggests
a level from each new tool's hints (read-only: `allow`, otherwise `approve`;
destructive flagged), unconfirmed; only a confirmed level is in force. A grant
of a catalog app's installation is held inside the levels in force
(`422 tool_denied`, `422 approval_required_by_policy`); tightening a level
rewrites no grant. Owners, admins and API keys accept a changed tool's latest
definition, exactly as reviewed (`409 stale_definition` otherwise), which pins
it. `ConfiguredPolicy` in `zupflow-basic` is the built-in `ApprovalPolicy`
that decides each call a run makes; it fails closed, requiring approval when
its configuration can't be read.

The audit log is served too: owners and admins read their organization's
events from the Console, newest first, paged and filtered by workspace on the
server. Each change the mock records writes its event in the same transaction,
naming who made it (a member, an API key, or Connect), what changed and where;
never a secret. A deleted workspace's events stay (decision: keep history);
they go only with their organization.

Model providers (decisions 0049 and 0050) are served: an organization
connects its own OpenAI, Anthropic or OpenRouter accounts per environment,
adds models from them and chooses a default model per environment (see the
mock section below for the rules, which the backend holds to the same codes).
Owners, admins and the organization's API keys manage them; an API key reaches
only its own environment's (another's is `404`, naming it `422
environment_mismatch`). A connection's key is checked with its provider before
it's saved, then sealed (`keys::seal`, under the connection's
`model_provider_key` context, one value per key version) and opened only to
ask the provider again; responses, errors, logs, idempotency records and the
audit log show only whether it's set and its last four characters. Removing a
model or connection the default or an agent uses is `409 model_in_use`,
checked in the transaction that removes it; of two key replacements at once,
the later one is `409 key_changed`.

An agent's `model_id` is a model of its workspace's environment (`422
unknown_model` otherwise), or `null` for the environment's default. A run
records its model, connection and provider model when it starts (`422
model_not_configured` with neither an override nor a default), names them in
`run.started`, and checks before every model call that both are still there
(else it fails `model_unavailable`) and that the provider hasn't refused the
key (`model_key_invalid`); each model attempt records the key version used.
A run admitted before organizations had models fails `model_unavailable`
when a worker takes it up, rather than asking a provider for a deployment's
model.

What checks keys and lists a provider's models is `ModelProviderCatalog`, a
trait with a conformance suite; what answers runs is `ModelProvider`.
`ZUPFLOW_MODEL_PROVIDER=providers`, a deployment's setting, uses the adapters
in `zupflow-providers` (decision 0049): plain HTTP to each provider's own API
through the safe outbound path, no vendor SDK. OpenAI
(`api.openai.com`) and OpenRouter (`openrouter.ai/api`) get chat completions
with function tools; Anthropic (`api.anthropic.com`) gets Messages, with
`anthropic-version: 2023-06-01` and the key in `x-api-key`. Every request
names exactly one model ID, the run's, and never `models` or
`openrouter/auto`: through OpenRouter any host of that model may serve it,
but never another model. Every turn caps its output at 16,000 tokens
(`max_completion_tokens` to OpenAI, `max_tokens` to the others). A run's
conversation (its input, the model's text and calls, each call's result, an
error result flagged as one) is written in each protocol and read back with
its stop reason and token counts; a Claude model's thinking isn't kept
between turns.

Each turn's request starts with the one before it exactly (the same tools
and instructions, the run's recall, then the earlier messages as sent) so
providers serve it from their prompt cache. A run's recall (what its agent
remembers, framed in `<memory>`) is the first block of its first user
message, before its input, never the system prompt: a `text` block of its
own, or a content part of its own to OpenAI and OpenRouter; with nothing to
recall there's no block at all. Anthropic, and Claude through OpenRouter
(`anthropic/` models, sent with `text` parts), cache only at breakpoints:
`cache_control` marks the instructions (the last tool without them), the
recall, the last message and the message before the latest answer, where
the turn before put its last one (never more than the four allowed,
five-minute lifetime); through OpenRouter tools aren't marked and an empty
text isn't either. OpenAI and OpenRouter cache on their own and get a
`prompt_cache_key`: `zf_` and a digest of the organization, workspace, agent
and tool list, never the recall, so an agent's runs share it and it names
nothing. Token counts keep what a turn read from
the cache and wrote to it as parts of its input tokens
(`cache_read_input_tokens`, `cache_write_input_tokens`), on each model
attempt, turn and run and in usage.

A key is checked by listing models, so it must be allowed to: an OpenAI
restricted key needs read access to Models (OpenRouter's list is public, so
its `/api/v1/key` is asked first). OpenAI lists IDs only, so names are made
from them and whether a model calls tools is judged from its family
(`gpt-`, `o<n>`, less embeddings, images, audio, speech, search, moderation,
completions and the models of other APIs; a fine-tuned `ft:` model by its
base), while Anthropic gives context windows and OpenRouter prices, context
and `supported_parameters`. A model that writes fewer tokens than the cap
(`gpt-3.5`, `gpt-4`, the Claude 3 models before 3.7, an OpenRouter model
whose `max_completion_tokens` is below it) isn't offered for tools, and
neither, through OpenRouter, are Google's Gemini models: they expect their
`reasoning_details` sent back with each tool call, which a run's conversation
doesn't keep yet. Model calls run under their own limits (120 seconds, 4
MiB), listing under tighter ones (20 seconds).

Each turn opens its connection's sealed key in the run's own organization and
environment, at the key version its model attempt was prepared with, only
for that call; the outbound path injects it last and scrubs it from what
comes back, and the adapter scrubs it again before reading anything. What a
provider answers is classified by status, never by its words, which go
nowhere:

- `401` marks the connection `invalid_key` and fails the run
  `model_key_invalid`, unless the key was replaced while the turn was in
  flight: then the next attempt takes the new one.
- `402` fails the run `model_out_of_credits`: the account behind the key has
  nothing left to spend. The connection reads `out_of_credits` until the
  provider answers again; runs are still tried, and the first answer makes
  it `active`.
- `403` fails the run `model_refused`: the provider refused the request with
  a key it accepts (a region, a permission, a moderation flag). Nothing is
  marked.
- `404`, or OpenRouter's `400` naming the model not a valid model ID, marks
  the model `unavailable` (an answer marks it `available` again) and fails
  the run `model_unavailable`.
- `408`, `409`, `425`, `429`, `5xx` and no connection are tried again through
  the run job's attempts, after the provider's `Retry-After` (at most 60
  seconds) when it gives one, the run failing `model_unavailable` when they
  run out.
- A timeout is tried again once: the provider may have worked on the turn,
  and billed it, all the same, so a second fails the run `model_failed`.
- Anything else fails the run `model_failed`.

Each answer is logged as `runs.model_answered`, with its outcome and latency,
never what was said.

Unset, `ZUPFLOW_MODEL_PROVIDER` configures none: connecting a provider,
replacing a key or listing a provider's models answers `501
model_providers_not_configured`, and every run fails `model_unavailable`.
`ZUPFLOW_MODELS`, the deployment-wide model list of earlier versions, is no
longer read: set, it stops startup. For local work and tests,
`ZUPFLOW_MODEL_PROVIDER=scripted` uses the scripted providers in
`zupflow-basic` (the mock's provider fixtures: any key of the right shape is
accepted, one containing `invalid` refused) and answers runs with the
scripted model, which serves every listed model that can call tools and calls
a tool for each line `call <tool> <json-object>` of a run's input, a line
`then` starting the next round of calls once the round before is answered
(otherwise it answers `You said: …`), so runs are deterministic. Never use it in a
deployment: it turns what a run's input says into tool calls. Any other value
stops startup; the server logs which applies. `pnpm --filter @zupflow/server
dev` sets it.

No test reaches a real provider. `zupflow_providers::fake` fakes the three
providers' APIs in process, behind the same `OutboundHttp` seam, reading each
request as its provider would and answering in its format; it can refuse a
key, drop a model, fail turns with a status or a timeout, and repeat the key
it received in everything it answers, which proves the key never reaches a
run, its events, the audit log, the API or the logs
(`server/crates/zupflow-server/tests/model_calls.rs`). It keeps each
request's bytes, checks breakpoints as each provider does, and fakes each
provider's prompt cache, so tests check that every turn of a run continues
the one before and reads it from the cache on every provider path, through
tool calls, an approval pause, a worker restart, a retry and a key rotation,
and with memory: a save mid-run, a change to the memory between runs, a run
with memory off, the same recall through a retry, a restart and an approval
pause, and never more than four breakpoints (`tests/prompt_cache.rs`); each
adapter also has a golden test of its bytes. Live tests against the
real providers are opt-in: `ZUPFLOW_LIVE_OPENAI_KEY`,
`ZUPFLOW_LIVE_ANTHROPIC_KEY` or `ZUPFLOW_LIVE_OPENROUTER_KEY` (and optionally
`ZUPFLOW_LIVE_<KIND>_MODEL`) run the catalog and model suites with
`cargo test -p zupflow-providers --test live`; unset, they ask nothing. Never
set them in CI.

Runs are served: started (`403 console_read_only_in_production` for a
Console session in Production, `422 agent_paused`), listed per workspace and
across the organization, read with their timelines, and cancelled. A worker
in the same process takes each run forward as an explicit state machine
(decision 0046): a pure reducer plans each step from the run as committed,
the run store commits it in one transaction with its events, webhook
announcements, audit rows and jobs, and only then does the worker make the
one call the step allows. The model is offered the agent's granted tools
that neither the floor nor the policy refuses, each named
`<app_key>_<short_id>_<tool_name>` after its app's key and its
installation's short ID and described with the installation's label
(`taskboard_k7m2qd_create_task`, decision 0047), read once for the run's
first model attempt and frozen for the whole run, so every turn offers the
same list and the provider's prompt cache holds; a name the model uses is
looked up in that offer, never parsed. A grant narrowed, a policy changed,
a tool gone or an installation renamed, disconnected or removed meanwhile
leaves the list as it was: a call to a tool no longer allowed is refused when
it's decided or sent, one to a tool whose definition changed since (a change
accepted mid-run) as no longer available in this run, and a tool granted since
waits for the next run.
An API or Console run is started with its agent's memory (`memory: "agent"`,
the default) or without it (`"off"`). Its memory is resolved with its tools,
at the first model attempt, and frozen with them: the agent's memory type
(its own, or the organization's default), that kind's fixed tool definitions
for the type's `writes` (`deny` offers only `search_memory`), under the
kind's own names (`save_memory`), which no app's tool can have, joined to
the one list by name, and the recall, the type's memories as the kind
recalls them for the workspace, kept on the run once with its digest. Every
later attempt sends the same again from the run, held to it by the digest,
through a retry, a restart or an approval pause; nothing reads the recall
again during a run, the run drops it when it ends and keeps the digest, and
what it saves reaches the next run. A run with memory off is offered the
same tools, recalls nothing, and has every call to one refused
(`memory_off`). Each memory call is decided as it's made, on the type as it
is then: `search_memory` is allowed, a tool that writes follows the type's
`writes` now (`approve` pauses the run as an app's call does, `deny` refuses
it), and a call is refused whose type was deleted (`memory_type_removed`),
whose kind this server doesn't serve (`memory_kind_not_served`) or whose
stored settings its kind refuses now (`invalid_memory_settings`), with the
same code whether that's found when it's decided, just before it's made or
as it's made. Deleting a type queues a job in the same transaction that
refuses each call waiting for approval in it, in any workspace of its
organization, so its run goes on without anyone deciding. A call is made in
the run's own organization, workspace and agent, with an origin naming the
run, the call and whether the model had read an app's result before it
(`after_app_content`), and one that changes a memory commits a record of
itself with its change, one for each call; one that gives a memory the
text it holds commits the record alone, with no webhook event. One whose
worker stopped is answered by that record, as it was made, whatever became
of the memory since, and its change is never made again; one with no record
(a search, a refusal, or a call never made) is made then. A worker that
makes its call after another settled it is refused, and changes nothing. A
channel run's memory is its session's (below): it's decided, made and settled
the same way.
Each call it asks for is decided (floor, then policy) and recorded with its
policy, mode and rule; allowed calls go only to their own installation's MCP
server through the safe outbound path, with its credential injected last. A
call that needs approval pauses the run until the organization's backend
decides with an API key (`POST …/runs/{run}/approvals`; a Console session
gets `403 approval_requires_api_key`); a denial and its optional `reason` go
back to the model as the call's result. Just before a call is sent it is
decided again on what holds then (a call that now needs approval waits for
it; one now refused, or whose installation was removed or disconnected, or
whose tool changed since, isn't sent), and it is sent under a claim of its
own: one whose worker stopped is settled as unknown once that claim lapses,
and never sent again. Deleting or disconnecting an installation queues a job
in the same transaction that refuses each call waiting for approval on it
(`installation_removed` or `installation_disconnected`), so its run goes on
without anyone deciding, and a decision sent later answers `409
not_waiting`; a call to it the run hasn't asked about yet is refused before
anyone is asked. Cancelling closes every call not yet sent. A worker
whose claim ran out can't write, and a long run hands its claim back
without using up its job's attempts. A run no job takes forward any more
(its last job died) is failed `run_unavailable` by the worker's periodic
sweep. Each event is announced on the in-process event bus, to the workspace
and to its environment.

Every transition a run commits is logged as one JSON line (`runs.transition`,
with the run's ID, organization, workspace and environment, the operation and
the call, turn, code or outcome it concerned), and every send that comes back
as another (`runs.call_answered`, with its latency); never a run's input, the
model's text, a memory's text or a run's recall, a call's arguments or
result, or a credential. The same
transitions are counted through the `Metrics` trait: runs started, waiting,
completed, failed (by code) and cancelled; tool calls by how their send came
back, with a latency histogram; calls refused or settled unknown; model
attempts abandoned. The basic implementation, `InProcessMetrics`, keeps them in
memory, bounded, and exports nothing yet. A run's job that gives up after its
attempts logs `runs.job_exhausted` (the periodic sweep then fails the run
`run_unavailable`), and a job that refuses the calls waiting on a deleted or
disconnected installation and gives up logs `runs.refusals_job_exhausted`;
such a call is still refused when it would be sent.

The run engine is tested under faults too (`server/crates/zupflow-server/tests/run_faults.rs`,
with the kit in `tests/common/faults.rs`): real workers are stopped or crashed
at named points around every transition they apply, the model's answer and the
outbound `tools/call`, the first time or the nth; a test clock runs leases out;
two workers race on one run. A run with two calls is stopped at every boundary
of both calls and both turns, as are approvals, cancels, finishes and yields,
the stopped worker or request crashed there or let go on. What happened is
read from the fake MCP server's own ledger of the requests it received (with
the credential each carried) and the answers the model produced, never only
from the runtime's records. `tests/run_races.rs` interleaves two workers and
the API's cancels and decisions at boundaries a seeded generator picks, ten
seeds a run (`ZUPFLOW_RUN_RACE_SEEDS=1000` for more,
`ZUPFLOW_RUN_RACE_SEED=<seed>` to replay one), and checks the same invariants.
A hole found later is written there as a test marked `#[ignore = "…"]`,
failing on the assertion that names it (`cargo test -p zupflow-server --test
run_faults -- --ignored`), or as a seed in the races' regressions, until the
change that closes it; none is open today.

Usage is served too: runs, failed runs, tool calls and tokens (input, output,
and the input's parts read from and written to a prompt cache) per UTC day in one
environment (`?environment=`, required; `days` 1 to 90, 14 by default), every
day listed; an API key reads its own environment's only. A workspace's
`runs_last_24h` counts the runs started in it in the last 24 hours. Usage
isn't split per model yet, though each run records its model and tokens.

Webhook endpoints are served (decision 0017): every member and the
organization's API keys list them; owners, admins and API keys add, change,
delete and test them, a key only in its own environment (another
environment's endpoint is `404`, adding one there `422
environment_mismatch`). URLs are public HTTPS, checked when saved and again,
after DNS, at every delivery. Each endpoint's signing secret
(`whsec_test_…`, `whsec_live_…`) is sealed under its own
`webhook_signing_secret` context and shown once, in the creating response;
responses show its last four characters. The test button sends a real, signed
`webhook.test` event and answers the endpoint's status (`0` when nothing came
back), kept as the endpoint's `last_delivery`.

Connect outcomes and installation lifecycle events are recorded with their
state changes, as immutable lean bodies and queued deliveries in the same
transaction. A successful new connection or reconnect emits
`installation.connected` and `connect_session.completed`; cancellation,
expiry and terminal failure emit `connect_session.failed`. Failed reconnects
have no result `installation_id`. Disconnecting emits
`installation.disconnected` once; repeating it changes nothing and records no
second audit. Deleting an installation emits its own disconnected event,
including when it was already disconnected. Credential failures likewise
record `installation.reconnect_required` with their transition.

A background sweep persists at most 100 expired pending sessions each second,
using their expiry instant for the event time. Concurrent completions,
cancellations and sweeps cannot finish a session twice. Lifecycle events keep
the original status, app, workspace external ID and event ID even after a
reconnect, a workspace edit or installation deletion. Credentials, account
details, session references and provider responses never enter an event.

Run and tool events use announcements queued in their transition's transaction:
`run.completed`, `run.failed`, `run.cancelled`, `approval.requested` (sent as
`run.waiting_for_approval`) and `app.tools_changed`. A worker records each event
once, with a delivery for every enabled endpoint of its organization and
environment that subscribes to its type. Events are lean: type, IDs,
environment, the workspace's `external_id` and the object's status. Each
delivery is signed (`Zupflow-Signature: t=…,v1=…`, HMAC-SHA256 over
`"<t>.<raw body>"`, with `Zupflow-Event-Id`, `Zupflow-Event-Type` and
`Zupflow-Delivery-Attempt`) and sent through the safe outbound path; any
`2xx` within 10 seconds is success, anything else is tried again about 1
minute, 5 minutes, 30 minutes, 2, 6, 12 and 24 hours later (with jitter):
eight attempts, at least once, unordered, the same event ID every time. An
endpoint that has failed every attempt for three days is disabled; enabling
it again doesn't replay what it missed.

A memory saved, changed or forgotten through the API or the Console is
recorded with the change, in the transaction the memory kind makes it in:
its `memory.saved`, `memory.updated` or `memory.forgotten` event (the
memory, its agent and type, and who wrote its text, never the text) with its
deliveries, and its audit event. A run's memory call records its event the
same way, with the change, and no audit event: the run's timeline is the
record. A kind keeps its memories in the database
that holds the server's records, so a change and its records commit
together, and a save, which checks in its transaction that its agent and
type are there, can't land after the deletion that has them forgotten. The
SQLite store does this here; another database's store does the same with its
own tables. A request cut off leaves the change with its records, or
neither. Text a memory already holds changes nothing and records nothing. An
idempotency key keeps only a saved memory's ID, never its text: a retry
answers the memory as a read shows it now, or `409
idempotency_key_completed` once it's forgotten or when its kind can't list
memories. Forgetting all of an agent's memories is an erasure, whatever its
kinds let people do: each memory type's memories go a hundred at a time,
oldest first, each hundred in a transaction of its own with one event per
memory and one audit event naming the type and the count. The erasure waits
between two of them as long as the last took, up to half a second, so other
writers get the database meanwhile. Deleting an agent, a workspace or a
memory type queues, in the same transaction, a job for each memory kind of
the organization's types (the type's own kind, for a type) that has the kind
forget what went, by its IDs, without an event for each. A worker asks the
kind until it has, backing off up to sixty minutes apart and giving up,
loudly, only after more than three days; a kind the server doesn't serve
keeps its job, without using an attempt, for a server that does, looked at
again after five minutes, then twice as long each time, up to six hours.

Each endpoint has paginated delivery history at
`GET /v1/organizations/{org}/webhooks/{hook}/deliveries`, filtered by
`workspace_id`, `state` and `event_type`. A delivery's own path returns its
lean event, and `/attempts` lists its attempts with status, a safe error class,
duration and timing. Response bodies, request headers and signing secrets are
never included. Older deliveries may have only a summary;
`attempt_history_complete` identifies those gaps without inventing attempts.

Owners, admins and an API key for the endpoint's environment can resend a
delivery with `POST …/deliveries/{delivery}/resend`, including from the Console
in Production. It returns `201` with a new pending delivery and a fresh retry
budget. The original event ID, exact body and previous history stay intact;
consumers still deduplicate by event ID. Pending deliveries, disabled endpoints
and events the endpoint no longer subscribes to answer `409`. Test events need
no subscription. An `Idempotency-Key` replays the same response; each newly
created resend records one `webhook.delivery_resent` audit event.

The same managers can rotate an endpoint's signing secret with
`POST /v1/organizations/{org}/webhooks/{hook}/roll-secret`, including in
Production. Its `200` response contains `{ endpoint, signing_secret }`; save
the new secret when it appears. The endpoint's public
`previous_signing_secret_expires_at` gives the end of the 24-hour overlap,
or `null` when no previous secret is active. Until that deadline, deliveries
carry two `v1` signatures over the same timestamp and raw body, so a receiver
can move to the new secret without dropping deliveries. Afterwards only the
new secret signs. Another roll during overlap returns `409
rotation_in_progress`; a repeated successful `Idempotency-Key` returns `409
idempotency_key_completed` and never reveals the secret again. Rotation
preserves event IDs and delivery history and records one
`webhook.secret_rolled` audit event.

Limits, per server process: one loop records events, so a slow endpoint never
holds one up, and eight more send deliveries, so at most eight are in flight
at once. An endpoint has at most one delivery in flight across every worker
(a hold on its row, released after the attempt or 30 seconds); a delivery that
finds its endpoint busy waits about five seconds without using an attempt.
Only the endpoint's own answers are attempts: when Zupflow can't send (a store
or the key service is down), the job backs off from 5 seconds, doubling to an
hour, and the test button answers `503 unavailable`. A delivery's job allows
twelve such claims beyond its eight attempts; one that runs out settles its
delivery as failed, leaving the endpoint's record alone. An announcement is
claimed up to 30 times, about 20 hours of backing off, and is then buried and
logged as lost.

An installation's OAuth access token is refreshed before discovery or a tool
call when it expires within 30 seconds. Refresh preserves the original
authorization's audience: `mcp_oauth` sends its saved `resource`, while
configured `oauth2` omits it. A `401` refreshes once and retries
once; a `403`, timeout, `5xx` or uncertain tool outcome never triggers replay.
A durable claim serializes each credential version before exchanging its
single-use refresh token. The winner seals the rotated tokens as a new
version, saving them with the new expiry atomically; other workers read that
version. A claim left by a crash is never reused: after a minute it requires
a reconnect, as does a failed refresh or a second `401`. That status change,
its audit event and its `installation.reconnect_required` webhook outbox
commit together. Reconnecting clears the status. An `invalid_client` response
from the token endpoint forgets only the refused dynamic registration so the
next Connect registers again. Browser callback errors affect only their own
session. A configured OAuth client's configuration changing also requires a
reconnect before refresh, preserving which client the old token belongs to.

OAuth callbacks check a discovered server's `iss` exactly, before exchanging
a code or trusting an error; a server advertising RFC 9207 must send it.
Configured `oauth2` templates accept an optional `issuer` in the API and the
Console's authentication editor. Set the provider's exact public HTTPS issuer
without credentials, a query or a fragment. Every callback must then contain
that exact `iss`, including errors; letter case and trailing slashes matter.
The issuer is sealed with the authorization attempt, so editing the template
does not change what an in-progress sign-in trusts. Omitted or `null` keeps
legacy providers working without `iss`, and refuses a callback that supplies
it. A bad or already-used `state` shows a generic HTML error with Connect's
security headers and no session details.

Once an installation connects, a background worker in the same process lists
its app's tools from the app's MCP server (Streamable HTTP, through the safe
outbound path, with the installation's credential) and records them as that
installation's own in the tool registry: the first definition of each tool is
pinned, a later one that differs is kept beside it as changed, for review, and
a listing that repeats the credential is refused. The listing and suggested
catalog tool levels commit in the same transaction. Jobs wait in the
database's queue, so a restart picks them up again.

A team's chat reaches a workspace's agents through each agent's app. The
provider delivers to `POST /channels/inbound/{inbound_ref}`; the timestamp is
checked before anything is looked up, an unknown reference answers exactly as
a bad signature does, and only a body signed by that app's own secret is read.
A delivery may be up to 1 MiB, on that route alone. The delivery is recorded
once per app, and a new message queues the inbound job in the same
transaction; the job has a worker loop of its own, so making apps never holds
it up. The connection knows its own posts by its user or its bot ID, and any
post with a bot ID is an app's. The job decides who answers (a DM, a mention,
or a reply in a thread the agent was last addressed in, after the sender
rules, people of other organizations only when the agent allows them, and
another agent's message only once its sender recorded how many hops led to
it, while that's under the limit) and starts a run in the thread's session,
one at a time. Every run that starts, collected ones included, counts against
the conversation's breaker in the transaction that starts it. Each run of a
session continues
the ones before it byte for byte, so the provider's prompt cache holds across
runs: the session fixes its model, instructions (a fixed channel preface, then
the agent's own), tools and memory when it starts, every message reaches the model
once (a late job finds its message read), rendered when it's taken in (at most
8,000 characters a turn), each run's transcript is kept as sent when it ends,
and the history is trimmed by whole runs, a quarter of its budget (60% of the
model's context window) at a time, so the cache misses once per trim. Messages that
arrive mid-run join it at its next turn boundary (`steer`) or wait and start
one run after it (`collect`). A run whose dispatch finds the agent's model,
instructions, tools or memory changed starts a new run session, its history
and recall starting over; a collected run continues the session as it is.

A channel run remembers as its session does (`memory: "agent"`; there's no
`off` for one). The session's memory is the agent's type when it starts, with
the kind's tools for the type's `writes` joined to its list by their own
names, for the session's audience: a session in a `dm` or a `group_dm`
recalls and finds the workspace's memories and that conversation's own, and
what it saves is stamped with the conversation, recalled and found there
only; one in a channel or a private channel is the workspace's, and never
sees a direct conversation's. A conversation shared with another
organization (`is_external`), of any kind, has no memory: its sessions get no
memory tools and recall nothing, and once a conversation is shared, its next
run starts a new run session without memory, a collected one too, and so
does one whose job read the conversation before it was shared: the store
reads it in the transaction that starts each run. Only a run under way
keeps what it started with. A session whose type has settings its
kind refuses starts without memory as well, rather than leave the agent
silent in every conversation; the server logs it
(`channels.session_without_memory`). A run that continues a session begun
with memory (one collected, or one started just before) sends the recall
its history start kept; one that has to read the recall while they're
refused, or while the type's kind isn't served, recalls nothing, and the
session's next run reads it again, so the session recalls as soon as the
server can. An API run still fails its step then: it never starts without
the memory its agent has.

The session keeps its recall, once for each history start: the first run
from a start reads it from the session's own type for that audience with its
first model attempt, and every other run from that start sends the same
bytes, as the first block of the history's first message, so each run
continues the one before; a run keeps only the type and the recall's digest.
The recall counts in the history budget beside the history and the new
input, as no more than half the budget: one read anew takes no more than the
room the history and the input leave it, up to that half, and the trim
counts a kept one as no more than half, so a long recall leaves the history
room instead of trimming all of it on every run. A kept one heavier than
half, as one kept under a larger budget may be (a smaller context window
alone starts no new session), is read anew by the next run, in its room, as
after a forget, so no run sends more than its budget. A save or a change in
one run reaches the session's later runs through the conversation, and the
recall at the next trim or run session; a `dm`'s messages outside threads
are one session, so they learn of notes saved elsewhere only then. A trim
reads the recall anew from the session's type.

A forget, or a person's change, reaches a session sooner: forgetting a
memory (`deleteMemory`, each hundred of `deleteMemories`, or a run's
`forget_memory`, the session's own included), or changing its text through
the API or the Console (`updateMemory`), marks the channel sessions of that
agent, in that workspace, kept on that type, that may recall it, in the
change's own transaction: every one for a workspace's memory, and only that
conversation's for a direct conversation's. Deleting a type marks every
session kept on it. A run's own change marks nothing: like a save, it
reaches the recall at the next trim or run session. So that what a person
wants gone leaves the recall at the next run, `notes`' `update_memory`
tells the model to forget the note (`forget_memory`) and save what should
stay rather than change it. The next run of a marked
session reads the recall anew, from the same history start (the mark trims
nothing); but the recall comes before the whole history, so that run misses
the cache once from the recall on. No forgotten or changed text stays
at rest: the change's transaction clears the recall text of a marked session
with no run under way, and a marked session's run clears it as it ends,
keeping only the recall's weight for the next trim. A run under way keeps
the recall it started with, and ends as it would have. Once a type is
deleted, the run that collects what waited for one under way recalls nothing
(its calls are refused `memory_type_removed`, as any run's are), and its
tools stay as they were; the next message to find the session idle starts a
new run session with the agent's memory as it is then. Once a run in a
thread (or among a `dm`'s messages outside threads) read an app's tool
result, every later save there says so (`after_app_content`): any earlier
run in the same thread counts, even one before the session started over (a
trim, a new run session, the retention sweep), since a new run session reads
the thread again, the agent's earlier replies included, and saying it of a
save that didn't need it is the safe side. The mark is never cleared. A run
that uses its session's memory fails `channel_session_removed` if
the session goes, with its agent's channel, connection or app, while it's
under way. `tests/channel_runs.rs` drives all of it through the route with a
fake team chat, and `tests/channel_prompt_cache.rs` checks the prefix turn
by turn on the Anthropic and OpenAI paths, with memory too (the recall's
bytes and place, its share of the budget, the audiences, shared
conversations, an unusable type, `after_app_content`, a forget or a person's
change reaching each session that may recall it at its next run, no recall
text at rest, a deleted type, isolation, and never more than four
breakpoints, through OpenRouter to Claude as well).

### Agents in Slack

A server reaches every channel provider it ships at once, and an agent can
be in several: each linked team, app and connection is served by the provider
it was made with (`ChannelProviders`, keyed by provider), never by one picked
for the whole server. No setting chooses a provider:
`ZUPFLOW_CHANNEL_PROVISIONER`, which picked one in earlier builds, is no
longer read, and set, it stops startup. `GET
/v1/workspaces/{ws}/channel-providers` lists the ones this server reaches, and
the Console offers only those; linking a team of any other answers `501
channel_providers_not_configured`. Slack is the only provider so far.

Each agent gets its own Slack app, made and kept in step through Slack's
manifest API (`zupflow-slack`). The scripted provisioner and the fake
provider, which make apps by fixed rules and call no one, exist only in tests
and the development-only contract server (`zupflow-basic`'s
`scripted-channels` feature): no deployment's build contains them.

1. **Give the server a public HTTPS address.** Slack sends each app's events
   to `{ZUPFLOW_PUBLIC_URL}/channels/inbound/{reference}` and the browser back
   from its consent page to `{ZUPFLOW_PUBLIC_URL}/connect/oauth/callback`, so
   Slack is available only while `ZUPFLOW_PUBLIC_URL` is an `https://` origin,
   and Slack must be able to reach it. Without one the server starts all the
   same, without Slack. For local work,
   point any HTTPS tunnel at `127.0.0.1:8080` without rewriting the `Host`
   header, and set `ZUPFLOW_PUBLIC_URL` to the tunnel's origin; it must stay
   the same for as long as its apps live, since their manifests name it. With
   `local` sign-in, the tunnel's host reaches only Slack's inbound endpoint
   (`/channels/inbound/…`) and the hosted Connect pages, their API and the
   OAuth callback, which what the request carries authorizes (Slack's
   signature, the link's reference or `state`), and never as the local owner;
   every Console and API route stays on loopback. Never use a tunnel that
   rewrites `Host` (to `127.0.0.1` or `localhost`, say) with `local` sign-in:
   every request through it would be the owner, so anyone who found its
   address would have the whole API.
2. **Generate a configuration token.** A Slack workspace admin opens
   [api.slack.com/apps](https://api.slack.com/apps), and under *Your App
   Configuration Tokens* generates one for the workspace. Slack shows an
   access token (`xoxe.xoxp-…`) and a refresh token (`xoxe-…`).
3. **Link the team.** Paste both in the Console (*Link a Slack team*) or
   on a hosted Connect page for a `channel_app_manager` session. The server
   checks them with Slack, seals them, and from then on rotates them itself, an
   hour before each pair's 12-hour life ends (at once for a pasted pair, whose
   age it can't know), one rotation per pair however many workers run. A pair
   Slack refuses leaves the team `token_expired` (with a
   `channel_app_manager.status_changed` webhook), and someone pastes a new one.
4. **Give an agent its app, and install it.** Making the app is a background
   job, in two steps: the app is made without its events, its secrets
   stored, and then its events subscribed, since Slack checks the events URL
   with a request signed by the app's own secret. Installing it is a hosted
   Connect session (`channel_app`) whose page sends the person to Slack's
   consent page with the app's own client. The install must be in the team
   the configuration token belongs to.

Renaming an agent, or changing its description, updates its app's manifest;
disconnecting revokes its bot token. Deleting the app revokes its bot token
and then deletes it at Slack with the team's configuration token, so the team
can't be unlinked until that's done (`409 in_use`); if the team's tokens
expired, pasting new ones finishes it. A Slack rate limit postpones the job
for as long as Slack asked, without using an attempt.

Once installed, the app's events arrive at its inbound endpoint, read in
Slack's terms (`zupflow_slack::SlackChannelProvider`): a mention is read once,
from its `message` event (its `app_mention` is recorded and nothing more);
edits and deletions change nothing a model was sent; a message in a channel
shared with another organization (Slack Connect) is read with its author's
own team, so it wakes the agent only when the agent allows people of other
organizations, and the agent's runs in such a channel have no memory; and
any post with a `bot_id` is an app's. Only for a message
the agent may answer does the inbound job ask Slack about people with
`users.info`: the author's email when a sender list is checked, and once the
message wakes the agent, its author and the people it mentions (ten at
most), so runs read them by name (an ID when Slack can't say). A name, once
read, is kept; someone Slack doesn't show, and an email a sender list
matches, are asked about again a day later. A run's answer is posted in its
thread with `chat.postMessage` by a job of its own, carrying the run's ID, so
a post whose answer was lost is found before it's sent again; a rate limit is
waited out for a day after the run at most.

`ZUPFLOW_SLACK_API_URL` points the calls somewhere other than
`https://slack.com/api` (a stand-in, say); it must be `https://`, and consent
pages are sent to `/oauth/v2/authorize` at the same origin.

Without Slack (a server whose `ZUPFLOW_PUBLIC_URL` isn't `https://`), linking
a Slack team answers `501 channel_providers_not_configured`, a delivery to a
Slack app answers as one with a bad signature, and disconnecting a Slack
connection answers the same `501` with nothing removed, since its bot token
can't be revoked. What's stored for Slack stays: rotating a team's tokens,
making, syncing and removing apps (revoking their bot tokens first) wait,
using no attempt, and carry on once the server is started again reaching
Slack. At startup it logs `channels.provider_unreached`, as an error, with how
many linked teams are waiting. Tokens that lapse meanwhile expire as ever (a
configuration token lasts twelve hours), so their team needs new ones pasted.
Replies and catch-up are tried and given up as when Slack doesn't answer.

### The contract suite against the backend

```bash
CARGO_INCREMENTAL=0 pnpm contract:backend
```

Runs the shared contract suite (the same cases the mock passes) against the
backend: it builds the development-only `zupflow-contract-server`, restores
the reference fixture into a throwaway database, serves it on loopback and
points the suite at it. The backend serves every operation the suite calls, so
nothing is skipped; a case that needs an operation a server doesn't serve is
skipped, naming the operation. CI runs it after `pnpm check`.

For the shared suite, Taskboard journeys and hosted Connect browser tests in
one command (install Chromium as described below first):

```bash
pnpm test:integration
```

This runs the suites serially, with incremental Rust builds disabled and the
usual `server/target` directory. Each starts from a fresh temporary database,
uses the same reference fixture and stops its local processes afterwards.
The fixture has two fictional organizations, sibling workspaces, both
environments and owner, developer, viewer and outsider personas. IDs and
secrets are fresh; tests find the same logical scenarios by slug (apps by key). No provider
account or deployed service is needed.

The reference task app is **Taskboard** (`taskboard`), with a static configured
`oauth2` template under `https://taskboard.example`. It is ready in Sandbox and
deliberately incomplete in Northwind's Production environment. Its Sandbox
registry includes a current `list_tasks`, changed text for `create_task`,
changed hints for `delete_task`, and a synthetic historical `export_tasks`
marked gone. These static records use sample credentials and tool schemas;
live Taskboard journeys create a separate `mcp_oauth` app, `taskboard_live`.

Webhook fixtures include pending, succeeded, failed and skipped deliveries,
plus a test event, with frozen attempt histories for repeatable filters and
pagination checks. They queue no work, so starting workers cannot advance
those scenarios.

To click through the Console on the same fixture, serve it for the Console's
origin. Create a disposable database after the command above has built the
development binary:

```bash
fixture_dir=$(mktemp -d)
server/target/debug/zupflow-contract-server reset "$fixture_dir/contract.sqlite"
server/target/debug/zupflow-contract-server serve "$fixture_dir/contract.sqlite" \
  --console http://localhost:5181
```

`channel-app-secrets <database> <app>` prints what the channel provider holds
for one made app (its inbound reference and signing secret), so the suite can
sign deliveries as the provider would; `pnpm contract:backend` passes it to
the suite.

`reset` is a development command that replaces that database's fixture,
never a backend HTTP endpoint. `serve --console` answers CORS for that origin
and signs a request without a token in as the owner, as `local` does; then run the Console with
`PORT=5181 VITE_ZUPFLOW_API_URL=http://127.0.0.1:<port>`, the port it prints.
Stop the server and remove the temporary directory when finished. For live
Taskboard calls and workers, use the click-through script below instead.

### Taskboard: a fake MCP app, end to end

Taskboard (`server/crates/zupflow-taskboard`, development only) is a fake MCP
app with its own OAuth, built to what an `mcp_oauth` app's sign-in expects
(decision 0039) and strict about it: protected-resource and authorization
server metadata, dynamic registration of public clients, the authorization
code flow with PKCE (`S256`) and a consent page that allows or denies, a
required `state`, `resource` naming its MCP endpoint, single-use codes,
expiring access tokens and rotating refresh tokens (a reused one revokes its
family). Its MCP endpoint (Streamable HTTP) wants a live bearer token and a
session, and serves three tools, one per hint of decision 0040: `list_tasks`
(read-only), `create_task` (writes) and `delete_task` (destructive). Each
registered client has its own board, in memory; the account is a fictional
Robin Park.

It runs on loopback under the reserved name `taskboard.example`, with a
certificate made at start for that name alone. The safe outbound path never
reaches loopback, so the contract server reaches it only when built for it
and told to. Built with its opt-in `local-apps` feature (`cargo build -p
zupflow-contract --features zupflow-contract/local-apps`),
`zupflow-contract-server serve <database> --local-app
taskboard.example:<port>=<certificate.pem>` builds its outbound client with
`SafeHttpClient::for_local_apps` (`zupflow-outbound`'s `local-apps`
feature), which pins each named app to `127.0.0.1` and its port without
asking DNS, trusts only the certificates given, still speaks HTTPS alone and
reaches nothing else. Only names under `.example` are accepted, so a local
app can never stand in for a real host. Nothing turns the feature on by
default, and CI fails if `zupflow-server`'s dependency tree ever has it; the
`zupflow` binary never builds that client. A plain `cargo build` (or
`cargo build --release`) in `server/` leaves the development-only crates out
(`default-members`). With `--local-app`, the contract server also answers
runs with the scripted model and runs the background workers, as `zupflow`
does.

`pnpm check` runs it end to end (`zupflow-contract/tests/taskboard_end_to_end.rs`,
which needs `--features zupflow-contract/local-apps`, as the check passes): it starts Taskboard and the contract server, adds
Taskboard as a catalog app in Sandbox, connects it through hosted Connect
(denied once, then allowed; a tampered or replayed callback is refused and
exchanges nothing), waits for its tools, grants an agent the tools
its levels allow, and runs it: `list_tasks` runs with the installation's
token, `create_task` waits for an approval from an API key, a denied
`delete_task` is never sent. An expired token refreshes and the run succeeds;
concurrent discovery and execution share one rotation. A revoked refresh token
marks reconnect required with its audit event and webhook, a reconnect clears
it, forgotten registrations are registered again, and foreign or missing
advertised issuers are refused without exchanging a code.
Another journey checks webhook delivery history against Taskboard's actual
signed requests: successful and failed tests, then run events across sibling
workspaces, organizations and environments. It resends a failed test after the
receiver recovers, then scoped run events, verifying identical event bytes and
valid signatures, fresh delivery attempts, unchanged source history and one
audit event under idempotent replay. Test-event resends exercise the real job
queue even though test events cannot be subscribed to.
A rotation journey races two HTTP rolls, checks the secret is returned only
once and the overlap deadline stays fixed, then verifies both signatures on
test deliveries and queued resends of events from sibling workspaces. It
also checks that another organization's endpoint and the other environment
keep their own secrets and history. Exact expiry is covered by controlled
clock tests; the HTTP journey needs no long wait or clock-control route. A
lifecycle journey checks successful and denied OAuth, cancellation,
reconnect, repeated disconnect and deletion against actual signed requests,
then resends an unchanged connected event after deleting the installation.
Store tests cover transaction rollback, races, immutable snapshots and
exact session expiry without a clock-control HTTP route.

To click through it yourself:

```bash
CARGO_INCREMENTAL=0 scripts/taskboard-dev.sh
```

It serves Taskboard (on port 7443, `TASKBOARD_PORT`) and the contract server
for a Console at `http://localhost:5181` (`CONSOLE_ORIGIN`), with Taskboard
already in Northwind's catalog as **Taskboard live** (`taskboard_live`), ready in
Sandbox, and prints the command to start the Console. Your browser must reach
`taskboard.example` at `127.0.0.1` and accept its certificate: the script prints a Chromium command that does
both for a profile of its own (add `--no-proxy-server` if your browser goes
through a proxy), or add `127.0.0.1 taskboard.example` to `/etc/hosts` and
accept the certificate warning once. Then, in a Sandbox workspace, **Add
installation**, choose **Taskboard live**, and allow access on Taskboard's page.
Runs are answered by the scripted model: `call create_task {"title":"Hello"}` calls
a tool. Taskboard's home page expires or revokes every token, to see what an
installation does then. Taskboard keeps nothing across restarts: a client the
backend registered with an earlier run is unknown to it. When refreshing
reports `invalid_client`, Zupflow forgets that registration and the next
Connect registers again.

### Hosted Connect browser tests

```bash
pnpm --filter @zupflow/contract-tests exec playwright install chromium
pnpm test:browser
# Run all journeys in one viewport and theme while developing:
pnpm test:browser --project=mobile-dark
```

On Linux, use `playwright install --with-deps chromium` to install the browser's
system dependencies too, as CI does. The suite builds the development binaries
in `server/target` with incremental compilation disabled, then runs 19 journeys
in Chromium at desktop (1280 × 800) and mobile (375 × 812) sizes, each in light
and dark mode: 76 cases. It exercises the backend's hosted page and JavaScript,
with a fresh SQLite fixture and browser context for every case. OAuth journeys
also start a fresh Taskboard server, reached over HTTPS with its own pinned
certificate; token verification uses the contract server's deterministic
provider fixture. No deployed service or provider account is needed.

Coverage includes token validation and retries, stale tabs, cancellation,
unknown and expired links, OAuth consent and denial, callback replay, state and
issuer tampering, expiry during consent, reconnecting the same installation,
and organization, workspace and environment boundaries. It also checks popup
messages, allowed and refused frames, return-URL allowlists, keyboard focus,
layout width, theme, security headers, script errors and browser storage.
Popup cancellation and denial use the page's Close window button. Those checks
handle Playwright's target-closed click race while still requiring a close event
and a responsive opener; unrelated click failures remain failures.
The browser's scope is Chromium; these checks do not establish Firefox or
Safari compatibility or compare pixel snapshots.

Expiry uses the development-only command
`zupflow-contract-server expire-connect <database> <organization> <workspace> <session>`.
It moves one still-pending session's deadline into the past only when all three
typed IDs match, leaving the normal API and expiry worker to record its outcome.
The suite checks wrong scopes, malformed IDs and already-finished sessions.
This adds no clock-control or reset HTTP endpoint.

Connect references, OAuth state and codes can appear in browser diagnostics.
Run this suite through `pnpm test:browser`: its reporter and output filter emit
only fixed case names, outcomes and allowlisted failure-step labels. Script,
security-policy and credential-leak checks have distinct labels. Traces, videos
and screenshots are disabled;
temporary profiles, databases and any automatically generated error context
stay in an owner-only temporary directory that the runner removes on completion,
failure or a handled interrupt. CI uploads no browser artifacts. Investigate a
failure using fixed, source-controlled diagnostic labels rather than logging
URLs, errors, request data or the DOM.

## Documentation

The documentation site is `apps/docs` ([Starlight](https://starlight.astro.build)):
pages are Markdown or MDX in `src/content/docs`, and anything interactive is a
React component in `src/components`. Its API reference is built from
`packages/contract/openapi.json`, so it follows the contract.

```bash
pnpm --filter @zupflow/docs dev   # http://localhost:5190
```

## Checks

```bash
pnpm check        # Biome lint + format, typecheck, tests and build for every package, Rust included
pnpm test         # Vitest and cargo test
pnpm format       # Apply Biome fixes
```

CI runs `pnpm check`, the shared backend contract suite and the hosted Connect
browser suite on every push and pull request.

## How the Console is built

```
@zupflow/sdk (transport + typed client)
  → features/queries.ts (TanStack Query hooks; cache keys and invalidation)
    → routes/** (pages)
```

- Pages never call `fetch` or the SDK directly; they use the hooks in
  `src/features/queries.ts`.
- Wire contracts stay `snake_case`, exactly as the API serves them.
- Workspace-scoped calls carry the workspace ID in the path, and every
  workspace cache key starts with `["ws", workspaceId]`.
- Generic controls come from shadcn/ui (`src/components/ui`, generated — don't
  hand-edit). Console-specific building blocks live in `src/components/app`.
- Every page handles loading (layout-stable skeletons), empty, error,
  permission-denied and destructive-confirmation states, and works at 375 px.
- The Console shows one environment at a time. Sandbox pages live under
  `/{org}/sandbox/…` and Production pages have no prefix; a router rewrite
  (`src/lib/environment-url.ts`) maps the prefix to the environment, and
  `src/features/environment.ts` reads it; older `?env=` links are rewritten to
  the path form on load. Workspaces are listed and searched
  on the server, never loaded in full.

### The mock API

`src/mocks` is a faithful stand-in for the backend, not a fixture file. It
serves the contract in `packages/contract` (zod schemas, the route table and
the generated `openapi.json`) and enforces the API's
rules: membership before existence, environment-matched configuration with no
fallback, single-use Connect sessions, exact return-URL allowlists,
workspace-coherent grants, approvals only from API keys, and no Console
actions in Production. It also simulates runs; one asked to remember
something saves it with the agent's memory tool, decided as the backend
decides it (memory off, a type read-only, needing approval or deleted since).
Those rules are pinned by
the shared contract suite in `packages/contract-tests`, which reaches a server
only over HTTP and runs against the mock in `src/mocks/handlers.test.ts`; the
backend runs the same suite by setting `ZUPFLOW_CONTRACT_URL` (see
`packages/contract-tests/src/remote.test.ts`). Cases that need the mock's
database stay in `handlers.test.ts`.

API keys created through the mock authenticate in their own organization and
environment, including Production Connect sessions, runs and approval decisions.
Their secrets appear only in the creating response; the local mock stores an
HMAC under its instance key, plus public display metadata. Historical seeded
keys are display records with no usable secret. The shared suite creates fresh
keys through the API and exercises the same authentication, isolation,
revocation, idempotency and approval cases against both servers.

The reference fixture has a pending approval in each environment; Sandbox's is
the `qa-playground` Echo bot waiting on `echo_write`. Approving or denying it
through an API key resumes the mock's existing simulated execution. The Console
continues to observe approvals.

Model providers are served by the mock in full. A connection (`mcn_`) is one
organization's account with one provider in one environment; its key is
checked with the provider before it's saved (a key is 20 to 500 characters
with no spaces, in the backend too), then kept
write-only (responses show `set` and `last4`). The mock never keeps the key, and its providers are
fixtures (`src/mocks/providers.ts`): each accepts any key of the right shape
and refuses one containing `invalid`. Models (`mdl_`) are added from a
connection's provider list, searched on the server, and only models that can
call tools are added. Each environment has its own default model, and an
agent either chooses one of its environment's models or uses the default;
with neither, starting a run is refused (`422 model_not_configured`), and a
model or connection that the default or an agent uses can't be removed
(`409 model_in_use`). Owners and admins manage all of it; API keys read and
manage their own environment's. In the Console it is **Model providers**,
under Developers.

The mock keeps two local-development simulations, labelled as such in the UI:

- **Sign-in** is simulated by the mock's auth adapter
  (`src/features/auth/mock-adapter.ts`), which `src/features/auth/session.ts`
  loads only in builds with the mock. Against an API, the session uses the
  `local` or `oidc` adapter the API names.
- **OAuth consent** in the mock sends the browser to
  `/connect/:reference/simulated-consent` instead of a real provider; the
  backend sends it to the app's `authorize_url`.

## Brand

Ink `#10191D` and cyan `#35C8F5`. Sandbox and Production are first-class colors
(amber and cyan): an environment is always visible before anyone connects an
account or starts a run. See `packages/brand/USAGE.txt`.
