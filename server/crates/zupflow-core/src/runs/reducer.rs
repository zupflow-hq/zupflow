//! The reducer: `advance(snapshot, facts) -> Plan` (decision 0046).
//!
//! A pure function. The [`Snapshot`] is the run as committed; the [`Facts`]
//! are what the driver brings: the time as it saw it, the claim it holds,
//! fresh IDs, the turn's offer, the model's answer, the policy's decisions
//! and the send's outcome. A [`Plan`] is one transition request and at most
//! one piece of I/O, to do only after that transition commits: call the
//! model, send one call, or nothing. The same snapshot and facts always give
//! the same plan. Nothing here reads a clock, makes an ID or touches I/O.
//!
//! The worker's steps come from [`advance`]. The others have their own pure
//! constructors: [`admit`] (the API), [`resolve_approval`] (an API key),
//! [`cancel`] (the API or the Console), [`fail_abandoned`] (the sweep) and
//! [`refuse_waiting`] (the job an installation's deletion or disconnection,
//! or a memory type's deletion, queues).
//!
//! | Continuation | Plan |
//! | --- | --- |
//! | any, with the sender's outcome | `RecordOutcome`, fenced by the send claim, whatever the status |
//! | any, with an answer to an attempt the run moved on from | `RecordAnswer`, fenced by the attempt, whatever the status: its tokens are counted, and no turn is made of it |
//! | `Done` | idle; or `SettleUnknown` of a call still `started` whose send lease lapsed (its sender died), fenced by the send claim |
//! | `AwaitApproval` | idle: waiting for a person |
//! | any other, no claim held | `Claim` under a fresh claimant, or idle while another lease or a send claim is live |
//! | a call failed for a reconnect | `Finish` failed |
//! | a channel run whose session's memory is gone with the session | `Finish` failed |
//! | `NeedModel` | `PrepareModel` (offering the tools frozen at the run's first attempt, [`frozen_offer`]) + call the model; `Finish` failed at the run's turn limit, or at one of its token limits, unless its limits say to wrap up: then one `PrepareModel` more, for a last answer without tool calls ([`WRAP_UP_NOTE`]); `Yield` past the step budget |
//! | `AwaitModel` with its answer | `CommitTurn`; `RecordAnswer` then `Finish` failed for an answer no turn can be made of; `Finish` failed; `Yield` when the model is unavailable, `Finish` failed on the job's last attempt, or on a turn's second timeout |
//! | `AwaitModel` without one | `PrepareModel` of a new attempt, the old one abandoned |
//! | `NeedCall` | `Park`, or `AuthorizeCall` refusing a call waiting for approval whose installation went away; `AuthorizeCall` (send or refuse) + send; `Yield` past the step budget |
//! | `AwaitCall`, send lease live | `Yield` until it lapses (the store reads when, from its own records) |
//! | `AwaitCall`, send lease lapsed | `SettleUnknown` |

use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::audit::AuditActor;
use crate::channels::tools::{self, SILENT_WITHOUT_REASON, STAYED_SILENT};
use crate::ids::{
    ApiKeyId, ChannelConnectionId, InstallationId, MemoryTypeId, OrganizationId, RunId, ToolCallId, WorkspaceId,
};
use crate::memory::Audience;
use crate::model_store::RouteState;
use crate::models::{
    Completion, Message, ModelToolCall, Reply, ToolChoice, ToolSpec, Turn, validate_completion, validate_turn,
};
use crate::runs::digest::{Sha256Digest, call_digest, channel_call_digest, digest_json, memory_call_digest};
use crate::runs::history::{NUDGE, blank};
use crate::runs::names::{Offer, OfferedTool, ToolHost};
use crate::runs::state::{
    BoundTarget, CallAttempt, CallDecision, CallRecord, CallVerdict, ClaimantId, Continuation, EXECUTION_VERSION,
    FrozenMemory, InvocationId, ModelAttemptState, RequestId, SessionRecall, Snapshot, SteeredTurn, Usage, supports,
};
use crate::runs::transition::{
    Admit, Authorization, AuthorizeCall, Cancel, Claim, Closing, CommitTurn, FailAbandoned, Finish, Guards,
    ModelAttemptRef, NewCall, Operation, OwnerGuard, Park, PrepareModel, RecordAnswer, RecordOutcome, RefuseWaiting,
    ResolveApproval, RunEnding, SendGuard, SendLease, SendOutcome, SettleUnknown, Settlement, Steer, TransitionRequest,
    WentAway, Yield, YieldReason,
};
use crate::runs::{
    ApprovalDecision, CallOutcome, CallState, Failure, MemoryMode, NewRun, OnLimit, RunLimits, RunStatus, RunTrigger,
};
use crate::time::Timestamp;

/// The domain of model request digests.
pub const MODEL_REQUEST_DOMAIN: &str = "zupflow.run.model_request.v1";

/// What the model reads back for a call a person denied without a reason.
pub const DENIED: &str = "A person denied this call, so it wasn't made. Continue without it.";

/// What the model reads back for a call whose outcome is unknown.
pub const UNKNOWN: &str =
    "The call was sent, but no answer came back, so whether it acted is unknown. It wasn't repeated.";

/// The failure code of a call that needs its installation reconnected; a
/// call failing with it fails the run (decision 0047).
pub const RECONNECT_REQUIRED: &str = "installation_reconnect_required";

/// The failure code of a run whose model gave no answer on its job's last
/// attempt.
pub const MODEL_UNAVAILABLE: &str = "model_unavailable";

/// The run's model can't be called: the provider refused its connection's key.
pub const MODEL_KEY_INVALID: &str = "model_key_invalid";

/// The failure code of a call whose installation was deleted (decision
/// 0047): refused, and the run goes on.
pub const INSTALLATION_REMOVED: &str = "installation_removed";

/// The failure code of a call whose installation was disconnected (decision
/// 0047): refused, and the run goes on.
pub const INSTALLATION_DISCONNECTED: &str = "installation_disconnected";

/// How an installation went away (decision 0047).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gone {
    /// Deleted: its row is gone.
    Removed,
    /// Its credential was deleted; the row is kept.
    Disconnected,
}

impl Gone {
    /// The code a call to the installation labelled `label` is refused with,
    /// and what the model and the timeline read.
    pub fn refusal(self, label: &str) -> (&'static str, String) {
        match self {
            Self::Removed => (
                INSTALLATION_REMOVED,
                format!("{label} was removed, so this call wasn't made."),
            ),
            Self::Disconnected => (
                INSTALLATION_DISCONNECTED,
                format!("{label} was disconnected, so this call wasn't made."),
            ),
        }
    }
}

/// The failure code of a channel tool's call whose connection was deleted:
/// refused, and the run goes on.
pub const CONNECTION_REMOVED: &str = "channel_connection_removed";

/// The failure code of a channel tool's call whose connection was
/// disconnected or needs reconnecting: refused, and the run goes on.
pub const CONNECTION_UNUSABLE: &str = "channel_connection_unusable";

/// The failure code, and the decision's rule, of a memory tool's call whose
/// run's memory type was deleted: refused with [`MEMORY_TYPE_REMOVED_MESSAGE`],
/// and the run goes on.
pub const MEMORY_TYPE_REMOVED: &str = "memory_type_removed";

/// What the model reads back for a memory tool's call whose run's memory
/// type was deleted.
pub const MEMORY_TYPE_REMOVED_MESSAGE: &str = "This run's memory was deleted, so this call wasn't made.";

/// The failure code, and the decision's rule, of a memory tool's call in a
/// run started with memory off: refused with [`MEMORY_OFF_MESSAGE`], and the
/// run goes on.
pub const MEMORY_OFF: &str = "memory_off";

/// What the model reads back for a memory tool's call in a run started with
/// memory off.
pub const MEMORY_OFF_MESSAGE: &str = "Memory is off for this run.";

/// The failure code, and the decision's rule, of a memory tool's call whose
/// run's memory type is of a kind this server doesn't serve: refused with
/// [`MEMORY_KIND_NOT_SERVED_MESSAGE`], and the run goes on. The code the
/// memories API answers such a type with.
pub const MEMORY_KIND_NOT_SERVED: &str = "memory_kind_not_served";

/// What the model reads back for a memory tool's call whose run's memory
/// type is of a kind this server doesn't serve.
pub const MEMORY_KIND_NOT_SERVED_MESSAGE: &str =
    "This run's memory can't be reached on this server, so this call wasn't made.";

/// The failure code, and the decision's rule, of a memory tool's call whose
/// run's memory type holds settings its kind refuses now (a server that
/// changed what it accepts): refused with [`MEMORY_SETTINGS_INVALID_MESSAGE`],
/// and the run goes on. The code a type's settings are refused with when
/// it's saved.
pub const MEMORY_SETTINGS_INVALID: &str = "invalid_memory_settings";

/// What the model reads back for a memory tool's call whose run's memory
/// type holds settings its kind refuses.
pub const MEMORY_SETTINGS_INVALID_MESSAGE: &str =
    "This run's memory has settings this server can't use, so this call wasn't made.";

/// The failure code of a run whose model answered with nothing twice, and
/// never called `stay_silent`.
pub const EMPTY_OUTPUT: &str = "empty_output";

/// The failure code of a channel run whose session was removed (with its
/// agent's channel, connection or app) while the run used the session's
/// memory: the session kept the recall the run's prompt starts with, and
/// who its memory is for, so the run can't go on as it began. Nothing it
/// answered would be posted either.
pub const SESSION_REMOVED: &str = "channel_session_removed";

/// What a run that failed with [`SESSION_REMOVED`] says.
pub const SESSION_REMOVED_MESSAGE: &str = "The agent's channel was removed while the run was under way, and the memory its conversation began with went \
     with it.";

/// What the model reads back for `stay_silent` in a run that posted, or
/// is about to.
pub const POSTED_SO_NOT_SILENT: &str =
    "This run posted in the thread already, so it can't stay silent. Finish with your answer instead.";

/// What the model reads back for a post after `stay_silent` in its turn.
pub const SILENT_SO_NOT_POSTED: &str = "You chose to stay silent in this turn, so nothing more is posted.";

/// Whether a call's target posts a message through a channel.
fn is_post(target: Option<&BoundTarget>) -> bool {
    target.is_some_and(|target| target.channel().is_some() && tools::posts(&target.tool))
}

/// How many changes a run made, or may still make, at its channel's
/// provider: posts, edits, reactions and deletions alike, allowed,
/// awaiting approval, approved, sent or of unknown outcome. What a run's
/// next calls are held to against its limit.
pub fn channel_changes(snapshot: &Snapshot) -> u32 {
    let counted = snapshot
        .calls
        .iter()
        .filter(|call| {
            call.target
                .as_ref()
                .is_some_and(|target| target.channel().is_some() && tools::writes(&target.tool))
        })
        .filter(|call| {
            matches!(
                call.state,
                CallState::Allowed
                    | CallState::AwaitingApproval
                    | CallState::Approved
                    | CallState::Started
                    | CallState::Completed
                    | CallState::Unknown
            )
        })
        .count();
    u32::try_from(counted).unwrap_or(u32::MAX)
}

/// The failure code of a call the floor, the policy, a channel's rules or a
/// run's memory refused, unless its rule names its own (`outside_audience`,
/// `rate_limited`, [`MEMORY_OFF`], [`MEMORY_TYPE_REMOVED`],
/// [`MEMORY_KIND_NOT_SERVED`], [`MEMORY_SETTINGS_INVALID`]).
pub const TOOL_REFUSED: &str = "tool_refused";

/// The code a refused call fails with: its rule's own, for the rules a
/// channel tool's or a memory tool's call is refused by, else
/// [`TOOL_REFUSED`]. A memory call refused for one reason fails with one
/// code, whether it's refused when decided, checked before it's sent, or as
/// it's made.
pub fn refusal_code(decision: &CallDecision) -> &str {
    match decision.rule.as_str() {
        rule @ ("outside_audience"
        | "rate_limited"
        | MEMORY_OFF
        | MEMORY_TYPE_REMOVED
        | MEMORY_KIND_NOT_SERVED
        | MEMORY_SETTINGS_INVALID) => rule,
        _ => TOOL_REFUSED,
    }
}

/// How a call's target went away, as its refusal says it.
fn gone_refusal(gone: Gone, target: &BoundTarget) -> (&'static str, String) {
    let label = &target.installation_label;
    match (target.host(), gone) {
        (ToolHost::Channel(_), Gone::Removed) => (
            CONNECTION_REMOVED,
            format!(
                "{label} was removed from {}, so this call wasn't made.",
                target.app_name
            ),
        ),
        (ToolHost::Channel(_), Gone::Disconnected) => (
            CONNECTION_UNUSABLE,
            format!(
                "{label} was disconnected from {}, so this call wasn't made.",
                target.app_name
            ),
        ),
        // A memory type is only ever deleted.
        (ToolHost::Memory(_), _) => (MEMORY_TYPE_REMOVED, MEMORY_TYPE_REMOVED_MESSAGE.to_owned()),
        _ => gone.refusal(label),
    }
}

impl InstallationCheck {
    /// How the installation went away, if it did.
    pub fn gone(self) -> Option<Gone> {
        match self {
            Self::Removed => Some(Gone::Removed),
            Self::Disconnected => Some(Gone::Disconnected),
            Self::Usable | Self::ReconnectRequired | Self::Unusable => None,
        }
    }
}

/// The limits a worker runs under. Facts, so tests choose them.
///
/// The turn and token limits are the deployment's defaults: a run follows
/// its own ([`Snapshot::limits`]) count by count, and these for the counts
/// it doesn't set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most turns a run takes before it fails.
    pub max_turns: u32,
    /// The most tokens a run's model writes; `None` for no limit.
    pub max_output_tokens: Option<u64>,
    /// The most tokens a run's model reads outside its provider's prompt
    /// cache; `None` for no limit.
    pub max_uncached_input_tokens: Option<u64>,
    /// The most tokens a run's model reads from its provider's prompt
    /// cache; `None` for no limit.
    pub max_cache_read_input_tokens: Option<u64>,
    /// The most calls one turn may ask for; the rest are refused.
    pub max_calls_per_turn: u32,
    /// The most steps one claim takes before it yields the run.
    pub max_steps_per_claim: u32,
    /// How long a claim holds, renewed by every step.
    pub lease_ms: u64,
    /// How long a send claim holds: the outbound timeout for a call, a
    /// refresh and one replay, plus a margin.
    pub send_lease_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_turns: 10,
            max_output_tokens: None,
            max_uncached_input_tokens: None,
            max_cache_read_input_tokens: None,
            max_calls_per_turn: 20,
            max_steps_per_claim: 200,
            lease_ms: 5 * 60 * 1000,
            send_lease_ms: 60 * 1000,
        }
    }
}

/// The model's answer to one prepared attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelAnswer {
    pub turn: u32,
    pub attempt: u32,
    pub result: ModelResult,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelResult {
    Answered(Completion),
    /// No answer, or not yet: nothing is committed, the job tries later.
    Unavailable(Unanswered),
    /// The provider can't answer this run: it fails with this.
    Failed(Failure),
}

/// Why a model attempt got no answer, and when the provider said to try
/// again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unanswered {
    pub why: UnansweredWhy,
    /// The provider's `Retry-After`, already bounded.
    pub retry_after: Option<Duration>,
}

impl Unanswered {
    pub const fn because(why: UnansweredWhy) -> Self {
        Self { why, retry_after: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnansweredWhy {
    /// The provider didn't answer: a rate limit, a `5xx`, no connection.
    NoAnswer,
    /// The turn was sent and no answer came in time. It may have been
    /// worked on and billed: a turn is tried again after one of these at
    /// most once.
    TimedOut,
    /// The connection's key was replaced since the attempt was prepared:
    /// the next attempt takes the new one.
    KeyReplaced,
    /// Our own store or key service didn't answer.
    Internal,
}

/// The failure code of a turn the provider refused or answered unusably.
pub const MODEL_FAILED: &str = "model_failed";

/// The failure code of a turn the provider refused with a key it accepts:
/// the model isn't available to the account or in its region, or the
/// provider flagged the conversation.
pub const MODEL_REFUSED: &str = "model_refused";

/// The failure code of a turn the provider wouldn't answer because the
/// account behind the connection's key has nothing left to spend.
pub const MODEL_OUT_OF_CREDITS: &str = "model_out_of_credits";

/// The failure code of a run nothing can take forward any more.
pub const RUN_UNAVAILABLE: &str = "run_unavailable";

/// Every code a run fails with: the contract's `RunErrorCode`, which a test
/// holds this to. A failure of a run is made with one of these constants,
/// here and in the driver; a new one is added to both lists.
pub const RUN_FAILURE_CODES: [&str; 11] = [
    TOO_MANY_TURNS,
    TOKEN_LIMIT,
    EMPTY_OUTPUT,
    MODEL_OUT_OF_CREDITS,
    MODEL_KEY_INVALID,
    MODEL_REFUSED,
    MODEL_UNAVAILABLE,
    MODEL_FAILED,
    RECONNECT_REQUIRED,
    SESSION_REMOVED,
    RUN_UNAVAILABLE,
];

/// The failure code of a run that took as many turns as it may.
pub const TOO_MANY_TURNS: &str = "too_many_turns";

/// The failure code of a run whose answers took as many tokens as it may,
/// in one of its three counts.
pub const TOKEN_LIMIT: &str = "token_limit";

impl Limits {
    /// The run's own limits, and these for each count it doesn't set.
    pub fn of(&self, snapshot: &Snapshot) -> RunLimits {
        snapshot.limits.or(RunLimits {
            max_turns: Some(self.max_turns),
            max_output_tokens: self.max_output_tokens,
            max_uncached_input_tokens: self.max_uncached_input_tokens,
            max_cache_read_input_tokens: self.max_cache_read_input_tokens,
            on_limit: None,
        })
    }
}

/// The token limit the run has reached, if any: what its answers took so
/// far, at or past one of its three counts. With the message that names the
/// count.
fn token_limit_reached(limits: &RunLimits, usage: &Usage) -> Option<String> {
    let raise = "Raise the agent's limit, or start a run with a narrower request.";
    let uncached = usage.input_tokens.saturating_sub(usage.cache_read_input_tokens);
    let counts = [
        (limits.max_output_tokens, usage.output_tokens, "wrote", ""),
        (
            limits.max_uncached_input_tokens,
            uncached,
            "read",
            " outside its provider's prompt cache",
        ),
        (
            limits.max_cache_read_input_tokens,
            usage.cache_read_input_tokens,
            "read",
            " from its provider's prompt cache",
        ),
    ];
    counts.into_iter().find_map(|(limit, used, did, of)| {
        limit
            .filter(|limit| used >= *limit)
            .map(|limit| format!("The run's model {did} {used} tokens{of}, reaching its limit of {limit}. {raise}"))
    })
}

/// An installation as a send finds it, read again however long the run was
/// parked (decision 0047).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallationCheck {
    Usable,
    /// Deleted: its row is gone.
    Removed,
    /// Its credential was deleted; the row is kept.
    Disconnected,
    /// Its credential stopped working: the run fails.
    ReconnectRequired,
    /// It can't be reached as it's set up (its app's configuration names no
    /// server for its environment, say): the call is refused, and the run
    /// goes on.
    Unusable,
}

/// A call checked again just before it's sent, or, for a call waiting for
/// approval, just before the run parks on it: then only its installation
/// counts, and `decision` is the one recorded with the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendCheck {
    pub call_id: ToolCallId,
    pub installation: InstallationCheck,
    /// The tool's pinned definition now; `None` when the registry no longer
    /// has the tool.
    pub definition_sha256: Option<Sha256Digest>,
    /// The floor, then the policy, read now.
    pub decision: CallDecision,
}

/// What a send returned, for the attempt it was authorized as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendResult {
    pub call_id: ToolCallId,
    pub attempt: u32,
    pub invocation_id: InvocationId,
    pub outcome: SendOutcome,
}

/// A model's answer that came back to a run no longer waiting on it: the
/// run was cancelled or finished meanwhile, or another worker took it over
/// and asked again. No turn is made of it; what the provider counted for it
/// is recorded with its attempt ([`RecordAnswer`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LateAnswer {
    pub turn: u32,
    pub attempt: u32,
    /// The digest of the request this worker sent: the attempt's own.
    pub request_digest: Sha256Digest,
    pub usage: Usage,
}

/// What the driver knows besides the snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct Facts {
    /// The time as the driver read it. The store checks every lease again on
    /// its own clock.
    pub now: Timestamp,
    /// This worker's own identity for a claim, fresh per worker: needed to
    /// claim, and to act under the claim it made.
    pub claimant: Option<ClaimantId>,
    /// The owner epoch this worker holds, if it claimed the run.
    pub claim: Option<u64>,
    /// Steps this claim has taken.
    pub steps: u32,
    pub limits: Limits,
    /// The tools to offer the run's first model attempt, built by
    /// [`super::names::build_offer`]. Needed only while the run has none
    /// ([`frozen_offer`]): every later attempt offers the same tools.
    pub offer: Option<Offer>,
    /// The run's memory, resolved with [`Facts::offer`] for its first model
    /// attempt and read only with it: `None` without memory. Every later
    /// attempt sends the memory the first kept on the run
    /// ([`frozen_memory`]). A channel run's is its session's: the first run
    /// from the session's history start, or after a forget marked the
    /// session, reads its recall, from the session's type for its audience
    /// ([`SessionRecall::Unread`]), and every other run sends the one the
    /// session kept.
    pub memory: Option<FrozenMemory>,
    /// Whether the run's model can be called now, read with the offer for a
    /// run that names an organization's model.
    pub model_route: Option<RouteState>,
    pub model: Option<ModelAnswer>,
    /// The policy's decision on each call of the answer that needs one, by
    /// position ([`calls_to_decide`]).
    pub decisions: Vec<(u32, CallDecision)>,
    /// Fresh IDs for the answer's calls, one per position.
    pub call_ids: Vec<ToolCallId>,
    pub send_check: Option<SendCheck>,
    /// A fresh invocation ID for a send claim.
    pub invocation_id: Option<InvocationId>,
    /// Thread messages waiting for a channel run, to join it as one user
    /// turn before the next turn's first attempt. The store takes them only
    /// while they still wait.
    pub steer: Option<Steer>,
    /// The sender's outcome.
    pub sent: Option<SendResult>,
    /// An answer this worker holds to an attempt the run moved on from.
    pub late_answer: Option<LateAnswer>,
    /// Whether the job this worker holds is on its last attempt: a model
    /// that gives no answer then fails the run, as it always has, instead of
    /// leaving it for the sweep.
    pub last_attempt: bool,
}

impl Facts {
    /// Facts with nothing but the time and the default limits.
    pub fn at(now: Timestamp) -> Self {
        Self {
            now,
            claimant: None,
            claim: None,
            steps: 0,
            limits: Limits::default(),
            offer: None,
            memory: None,
            model_route: None,
            model: None,
            decisions: Vec::new(),
            call_ids: Vec::new(),
            send_check: None,
            invocation_id: None,
            steer: None,
            sent: None,
            late_answer: None,
            last_attempt: false,
        }
    }
}

/// One request to the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRequest {
    pub turn: u32,
    pub attempt: u32,
    /// The connection's key version the attempt was prepared with, recorded
    /// with it: the key is opened at this version, or not at all. `None`
    /// only for a run from before organizations had models, which is never
    /// asked. Not part of what the model is sent, nor of the digest.
    pub key_version: Option<u32>,
    pub model: String,
    pub instructions: String,
    /// The run's recall, framed: the first block of its first user message
    /// ([`Turn::memory`]). Frozen with the offer at the run's first attempt.
    pub memory: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    /// The run reached a limit and this is its last request: the
    /// conversation ends with [`WRAP_UP_NOTE`], and the model is sent the
    /// tools but may not call them ([`ToolChoice::None`]).
    pub wrap_up: bool,
}

/// What a run that reached a limit is told with its last request, when its
/// limits say to wrap up (`on_limit`): sent as the last user turn of that
/// request only, and kept nowhere, so a channel run's session reads on
/// without it.
pub const WRAP_UP_NOTE: &str = "This run has reached its limit and can't use its tools any more. Answer now, for the last time:      say what you did, what you found, and what is left to do.";

impl ModelRequest {
    /// The request as a provider takes it.
    pub fn as_turn(&self) -> Turn<'_> {
        Turn {
            tool_choice: if self.wrap_up {
                ToolChoice::None
            } else {
                ToolChoice::Auto
            },
            model: &self.model,
            instructions: &self.instructions,
            memory: self.memory.as_deref(),
            messages: &self.messages,
            tools: &self.tools,
            cache_key: None,
        }
    }

    /// The SHA-256 of what the model is sent: model, instructions, recall,
    /// conversation, tools, and that it may call none when it may not. A request without a recall leaves it out, so
    /// it digests as it did before runs had memory.
    pub fn digest(&self) -> Sha256Digest {
        let messages: Vec<Value> = self
            .messages
            .iter()
            .map(|message| match message {
                Message::User { text } => json!({ "role": "user", "text": text }),
                Message::Assistant { text, tool_calls } => json!({
                    "role": "assistant",
                    "text": text,
                    "tool_calls": tool_calls
                        .iter()
                        .map(|call| json!({ "id": call.id, "name": call.name, "arguments": call.arguments }))
                        .collect::<Vec<_>>(),
                }),
                Message::ToolResult {
                    call_id,
                    content,
                    is_error,
                } => json!({ "role": "tool", "call_id": call_id, "content": content, "is_error": is_error }),
            })
            .collect();
        let tools: Vec<Value> = self
            .tools
            .iter()
            .map(
                |tool| json!({ "name": tool.name, "description": tool.description, "input_schema": tool.input_schema }),
            )
            .collect();
        let mut request = json!({
            "model": self.model,
            "instructions": self.instructions,
            "messages": messages,
            "tools": tools,
        });
        if let (Some(memory), Value::Object(fields)) = (&self.memory, &mut request) {
            fields.insert("memory".to_owned(), json!(memory));
        }
        // Only a wrap-up says so: every other request digests as it did.
        if let (true, Value::Object(fields)) = (self.wrap_up, &mut request) {
            fields.insert("tool_choice".to_owned(), json!("none"));
        }
        digest_json(MODEL_REQUEST_DOMAIN, &request)
    }
}

/// One call to send, under its send claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendRequest {
    /// The run's scope: the installation is found in it, and only in it.
    pub organization_id: OrganizationId,
    pub workspace_id: WorkspaceId,
    pub call_id: ToolCallId,
    pub attempt: u32,
    pub invocation_id: InvocationId,
    /// Only this installation, with its own credential: never another.
    pub installation_id: InstallationId,
    /// The original MCP tool name.
    pub tool: String,
    pub arguments: Map<String, Value>,
}

/// One channel tool's call to make, under its send claim, through the
/// run's own connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelSendRequest {
    /// The run's scope: the connection, and everything the call names, is
    /// found in it, and only in it.
    pub organization_id: OrganizationId,
    pub workspace_id: WorkspaceId,
    pub run_id: RunId,
    pub call_id: ToolCallId,
    pub attempt: u32,
    pub invocation_id: InvocationId,
    /// Only the run's connection, with its own token: never another.
    pub connection_id: ChannelConnectionId,
    pub tool: String,
    pub arguments: Map<String, Value>,
    /// The digest the call was decided (and any approval given) on: the
    /// sender checks it again against what it is about to do.
    pub call_digest: Sha256Digest,
    pub definition_sha256: Sha256Digest,
    /// The provider's key, as the digest covers it.
    pub provider: String,
}

/// One memory tool's call to make, under its send claim, in the memory
/// type the run started with, through its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySendRequest {
    /// The run's scope: the memory is found in it, and only in it, with the
    /// run's own agent.
    pub organization_id: OrganizationId,
    pub workspace_id: WorkspaceId,
    pub run_id: RunId,
    pub call_id: ToolCallId,
    pub attempt: u32,
    pub invocation_id: InvocationId,
    /// Only the type the run's tools are of: never another.
    pub memory_type_id: MemoryTypeId,
    /// The kind's key, as the digest covers it.
    pub kind: String,
    pub tool: String,
    pub arguments: Map<String, Value>,
    /// The digest the call was decided (and any approval given) on: the
    /// sender checks it again against what it is about to do.
    pub call_digest: Sha256Digest,
    pub definition_sha256: Sha256Digest,
    /// Whether the model had read an app's tool result before it made the
    /// call ([`after_app_content`]): kept with what the call writes.
    pub after_app_content: bool,
    /// Who the call recalls and saves for ([`memory_audience`]).
    pub audience: Audience,
}

/// The I/O a plan allows once its transition commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Io {
    Nothing,
    CallModel(ModelRequest),
    SendCall(SendRequest),
    /// Boxed: a channel send is large beside the others.
    SendChannel(Box<ChannelSendRequest>),
    /// Boxed, as a channel send is.
    SendMemory(Box<MemorySendRequest>),
}

/// Why there's nothing to apply now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Idle {
    /// Completed, failed or cancelled.
    Finished,
    /// Waiting for a person's decision; the decision queues the run again.
    AwaitingApproval,
    /// Another worker's lease, or a call's send claim, holds the run until
    /// then.
    Busy { until: Timestamp },
    /// This worker's claim is gone: stop, write nothing.
    Lost,
    /// The sender's outcome, or a late answer's usage, is already recorded
    /// (or its attempt isn't one that keeps any): nothing to write.
    Recorded,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// Apply `request`; once it commits, do `then`.
    Apply {
        /// Boxed: a request is large beside an idle plan.
        request: Box<TransitionRequest>,
        then: Io,
    },
    Idle(Idle),
}

impl Plan {
    pub fn request(&self) -> Option<&TransitionRequest> {
        match self {
            Self::Apply { request, .. } => Some(request.as_ref()),
            Self::Idle(_) => None,
        }
    }

    pub fn io(&self) -> &Io {
        match self {
            Self::Apply { then, .. } => then,
            Self::Idle(_) => &Io::Nothing,
        }
    }
}

/// Why `advance` can't plan. Each is a bug or a missing input of the
/// driver's, or a run this build can't advance; none is a product outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AdvanceError {
    #[error("the run's execution version {0} isn't one this build advances")]
    UnsupportedVersion(u32),
    #[error("the step needs a fact the driver didn't give: {0}")]
    MissingFact(&'static str),
    #[error("a fact doesn't fit the run: {0}")]
    InvalidFact(&'static str),
    #[error("the run's committed state is inconsistent: {0}")]
    InvalidSnapshot(&'static str),
}

/// Why a control operation can't apply to the run as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ControlError {
    #[error("the run's execution version {0} isn't one this build advances")]
    UnsupportedVersion(u32),
    /// Completed, failed or cancelled.
    #[error("the run is finished")]
    Finished,
    /// Not waiting for a decision on that call.
    #[error("the run isn't waiting for that call")]
    NotWaiting,
    /// A worker's lease on the run is live.
    #[error("the run is claimed")]
    Claimed,
    /// Waiting for a person: no job is meant to take it forward.
    #[error("the run isn't one a job takes forward")]
    NotAbandoned,
    /// A call's send claim is live: its sender may still answer.
    #[error("a call of the run is being sent")]
    Sending,
    /// The snapshot isn't of the scope the caller acts in.
    #[error("run not found")]
    NotFound,
    #[error("the run's committed state is inconsistent: {0}")]
    InvalidSnapshot(&'static str),
}

/// One more than `n`, or an inconsistent snapshot: stored counters never
/// wrap.
fn next_u32(n: u32) -> Result<u32, AdvanceError> {
    n.checked_add(1)
        .ok_or(AdvanceError::InvalidSnapshot("a counter at its limit"))
}

impl From<AdvanceError> for ControlError {
    fn from(error: AdvanceError) -> Self {
        match error {
            AdvanceError::UnsupportedVersion(version) => Self::UnsupportedVersion(version),
            AdvanceError::MissingFact(why) | AdvanceError::InvalidFact(why) | AdvanceError::InvalidSnapshot(why) => {
                Self::InvalidSnapshot(why)
            }
        }
    }
}

/// The run's next step: one transition and at most one piece of I/O.
pub fn advance(snapshot: &Snapshot, facts: &Facts) -> Result<Plan, AdvanceError> {
    let control = &snapshot.control;
    if !supports(control.execution_version) {
        return Err(AdvanceError::UnsupportedVersion(control.execution_version));
    }
    check_shape(snapshot)?;
    // The sender's outcome is fenced by its send claim, not by the run's
    // owner or status: facts survive a cancel and a takeover.
    if let Some(sent) = &facts.sent {
        return record_outcome(snapshot, sent);
    }
    // So is a late answer's usage, by its attempt alone.
    if let Some(answer) = &facts.late_answer {
        return Ok(record_answer(snapshot, answer));
    }
    match control.continuation {
        Continuation::Done => return Ok(settle_lapsed(snapshot, facts.now)),
        Continuation::AwaitApproval { .. } => return Ok(Plan::Idle(Idle::AwaitingApproval)),
        _ => {}
    }
    let live = |until: Option<Timestamp>| until.filter(|until| *until > facts.now);
    let Some(epoch) = facts.claim else {
        if let Some(until) = live(control.lease_until) {
            return Ok(Plan::Idle(Idle::Busy { until }));
        }
        if let Continuation::AwaitCall { call_id, attempt } = control.continuation {
            let sending = snapshot.call(call_id).and_then(|call| call.attempt(attempt));
            if let Some(until) = live(sending.map(|sending| sending.send_lease_until)) {
                return Ok(Plan::Idle(Idle::Busy { until }));
            }
        }
        let claimant = facts.claimant.ok_or(AdvanceError::MissingFact("claimant"))?;
        let claim = Claim {
            epoch: control
                .owner_epoch
                .checked_add(1)
                .ok_or(AdvanceError::InvalidSnapshot("the owner epoch at its limit"))?,
            claimant,
            lease_ms: facts.limits.lease_ms,
            starts: control.status == RunStatus::Queued,
        };
        let guards = Guards {
            not_cancelled: true,
            no_live_claim: true,
            ..Guards::default()
        };
        return Ok(apply(snapshot, guards, Operation::Claim(claim), Io::Nothing));
    };
    let claimant = facts.claimant.ok_or(AdvanceError::MissingFact("claimant"))?;
    if epoch != control.owner_epoch || control.owner_claimant != Some(claimant) || live(control.lease_until).is_none() {
        return Ok(Plan::Idle(Idle::Lost));
    }
    let worker = Worker {
        snapshot,
        facts,
        epoch,
        claimant,
    };
    if let Some(failure) = reconnect_failure(snapshot) {
        return Ok(worker.finish(RunEnding::Failed { error: failure }));
    }
    if session_memory_gone(snapshot) {
        return Ok(worker.fail(SESSION_REMOVED, SESSION_REMOVED_MESSAGE));
    }
    match control.continuation {
        Continuation::NeedModel { turn } => worker.need_model(turn),
        Continuation::AwaitModel { turn, attempt } => worker.await_model(turn, attempt),
        Continuation::NeedCall { turn, position } => worker.need_call(turn, position),
        Continuation::AwaitCall { call_id, attempt } => worker.await_call(call_id, attempt),
        Continuation::AwaitApproval { .. } | Continuation::Done => Ok(Plan::Idle(Idle::Finished)),
    }
}

/// The status, continuation and turns must agree.
fn check_shape(snapshot: &Snapshot) -> Result<(), AdvanceError> {
    let control = &snapshot.control;
    if control.revision == 0 {
        return Err(AdvanceError::InvalidSnapshot("a run that was never admitted"));
    }
    if control.revision == u64::MAX {
        return Err(AdvanceError::InvalidSnapshot("the run's revisions are exhausted"));
    }
    let fits = match (control.status, control.continuation) {
        (RunStatus::Queued, Continuation::NeedModel { turn: 0 }) => snapshot.turns.is_empty(),
        (RunStatus::Queued, _) => false,
        (RunStatus::Running, continuation) => {
            continuation != Continuation::Done && !matches!(continuation, Continuation::AwaitApproval { .. })
        }
        (RunStatus::WaitingForApproval, continuation) => matches!(continuation, Continuation::AwaitApproval { .. }),
        (_, continuation) => continuation == Continuation::Done,
    };
    if !fits {
        return Err(AdvanceError::InvalidSnapshot(
            "the status and the continuation disagree",
        ));
    }
    if control.cancel_requested_at.is_some() && control.status != RunStatus::Cancelled {
        return Err(AdvanceError::InvalidSnapshot(
            "a cancel was asked for but the run isn't cancelled",
        ));
    }
    let in_order = snapshot
        .turns
        .iter()
        .enumerate()
        .all(|(index, turn)| u32::try_from(index).is_ok_and(|index| index == turn.turn));
    if !in_order {
        return Err(AdvanceError::InvalidSnapshot("turns out of order"));
    }
    Ok(())
}

fn apply(snapshot: &Snapshot, guards: Guards, operation: Operation, then: Io) -> Plan {
    Plan::Apply {
        request: Box::new(TransitionRequest::new(
            snapshot.organization_id,
            snapshot.workspace_id,
            snapshot.run_id,
            snapshot.control.revision,
            guards,
            operation,
        )),
        then,
    }
}

/// The first call, by turn and position, that failed for a reconnect.
fn reconnect_failure(snapshot: &Snapshot) -> Option<Failure> {
    let mut calls: Vec<&CallRecord> = snapshot.calls.iter().collect();
    calls.sort_by_key(|call| (call.turn, call.position));
    calls
        .into_iter()
        .filter_map(|call| call.failure.as_ref())
        .find(|failure| failure.code == RECONNECT_REQUIRED)
        .cloned()
}

/// The prepared model attempt the run is waiting on, if any: abandoned when
/// the run ends before its answer is committed.
fn prepared_attempt(snapshot: &Snapshot) -> Option<ModelAttemptRef> {
    match snapshot.control.continuation {
        Continuation::AwaitModel { turn, attempt } => Some(ModelAttemptRef { turn, attempt }),
        _ => None,
    }
}

/// Every call recorded as sent with its outcome not yet recorded, with its
/// latest send claim, by turn and position.
fn sends_in_flight(snapshot: &Snapshot) -> impl Iterator<Item = (&CallRecord, &CallAttempt)> {
    let mut calls: Vec<&CallRecord> = snapshot
        .calls
        .iter()
        .filter(|call| call.state == CallState::Started)
        .collect();
    calls.sort_by_key(|call| (call.turn, call.position));
    calls.into_iter().filter_map(|call| {
        call.attempts
            .iter()
            .max_by_key(|attempt| attempt.attempt)
            .filter(|attempt| !attempt.outcome_recorded)
            .map(|attempt| (call, attempt))
    })
}

/// A finished run whose sender died mid-send: once the send lease lapses,
/// the call is settled `unknown`, fenced by the send claim alone, and the
/// run stays as it is. Until then, wait.
fn settle_lapsed(snapshot: &Snapshot, now: Timestamp) -> Plan {
    let mut wait: Option<Timestamp> = None;
    for (call, attempt) in sends_in_flight(snapshot) {
        if attempt.send_lease_until > now {
            wait = Some(wait.map_or(attempt.send_lease_until, |until| until.min(attempt.send_lease_until)));
            continue;
        }
        let guards = Guards {
            send: Some(SendGuard {
                call_id: call.id,
                attempt: attempt.attempt,
                dispatch_epoch: attempt.dispatch_epoch,
                invocation_id: attempt.invocation_id,
                lease: SendLease::Lapsed,
            }),
            ..Guards::default()
        };
        let operation = Operation::SettleUnknown(SettleUnknown {
            call_id: call.id,
            attempt: attempt.attempt,
            outcome: refused(UNKNOWN.to_owned()),
            failure: unknown_failure(),
            next: None,
        });
        return apply(snapshot, guards, operation, Io::Nothing);
    }
    Plan::Idle(wait.map_or(Idle::Finished, |until| Idle::Busy { until }))
}

/// Where the run goes once `call` is settled: the next open call of its
/// turn, or the next turn.
fn next_after(snapshot: &Snapshot, call: &CallRecord) -> Result<Continuation, AdvanceError> {
    let next = snapshot
        .calls
        .iter()
        .filter(|other| other.turn == call.turn && other.id != call.id && other.is_open())
        .map(|other| other.position)
        .min();
    Ok(match next {
        Some(position) => Continuation::NeedCall {
            turn: call.turn,
            position,
        },
        None => Continuation::NeedModel {
            turn: next_u32(call.turn)?,
        },
    })
}

fn refused(content: String) -> CallOutcome {
    CallOutcome {
        content,
        is_error: true,
    }
}

/// Every open call, closed with `code` and `message`.
fn closing(snapshot: &Snapshot, code: &str, message: &str) -> Option<Closing> {
    let calls = snapshot.open_calls();
    (!calls.is_empty()).then(|| Closing {
        calls,
        outcome: refused(message.to_owned()),
        failure: Failure::new(code, message),
    })
}

/// The conversation so far, from what was committed. Every call of a
/// committed turn must have its outcome.
///
/// A channel run continues its session: the session's history comes first,
/// exactly as earlier runs sent it, and each steered turn sits before the
/// turn it was taken in for, so every request starts with the one before.
fn conversation(snapshot: &Snapshot) -> Result<Vec<Message>, AdvanceError> {
    let (mut messages, steers): (Vec<Message>, &[SteeredTurn]) = match &snapshot.session {
        Some(session) => (session.history.clone(), &session.steers),
        None => (Vec::new(), &[]),
    };
    messages.push(Message::User {
        text: snapshot.input.clone(),
    });
    let steered = |turn: u32, messages: &mut Vec<Message>| {
        for steer in steers.iter().filter(|steer| steer.turn == turn) {
            messages.push(Message::User {
                text: steer.text.clone(),
            });
        }
    };
    for turn in &snapshot.turns {
        steered(turn.turn, &mut messages);
        let mut calls: Vec<&CallRecord> = snapshot.calls.iter().filter(|call| call.turn == turn.turn).collect();
        calls.sort_by_key(|call| call.position);
        // An empty answer is never sent back: the nudge that followed it is.
        if blank(&turn.text, calls.len()) {
            messages.push(Message::User { text: NUDGE.to_owned() });
            continue;
        }
        messages.push(Message::Assistant {
            text: turn.text.clone(),
            tool_calls: calls
                .iter()
                .map(|call| ModelToolCall {
                    id: call.model_call_id.clone(),
                    name: call.model_tool_name.clone(),
                    arguments: call.arguments.clone(),
                })
                .collect(),
        });
        for call in calls {
            let Some(outcome) = &call.outcome else {
                return Err(AdvanceError::InvalidSnapshot(
                    "a call without an outcome before the next turn",
                ));
            };
            messages.push(Message::ToolResult {
                call_id: call.model_call_id.clone(),
                content: outcome.content.clone(),
                is_error: outcome.is_error,
            });
        }
    }
    let next = u32::try_from(snapshot.turns.len()).unwrap_or(u32::MAX);
    for steer in steers.iter().filter(|steer| steer.turn >= next) {
        messages.push(Message::User {
            text: steer.text.clone(),
        });
    }
    Ok(messages)
}

/// The tools the run offers its model, frozen at its first model attempt:
/// the offer its latest attempt recorded, which every attempt since the
/// first carried on. `None` before the first attempt, when the driver
/// builds one ([`Facts::offer`]).
///
/// A run's tools, their names, descriptions and schemas never change
/// mid-run, so every turn's request starts with the one before it and the
/// provider's prompt cache keeps it (the plan's cache rules). A tool denied,
/// gone or disconnected since stays offered, and a call to it is refused
/// when it would be made: the floor and the policy decide every call when
/// the model asks for it and again just before it's sent, on what holds
/// then, and a send checks its installation and the tool's pinned
/// definition again. A tool granted since waits for the next run.
///
/// A channel run offers its session's tools, fixed when the session began,
/// so every run in it sends the same tools too.
pub fn frozen_offer(snapshot: &Snapshot) -> Option<&Offer> {
    snapshot
        .model_attempts
        .iter()
        .max_by_key(|attempt| (attempt.turn, attempt.attempt))
        .map(|attempt| &attempt.offer)
        .or_else(|| snapshot.session.as_ref().map(|session| &session.offer))
}

/// The run's memory, frozen at its first model attempt with its offer and
/// kept on the run. `None` before the first attempt (the driver resolves it
/// then, [`Facts::memory`]), and for a run without memory.
///
/// Nothing reads the recall again during a run: a memory saved, changed or
/// forgotten mid-run (by the run itself, too) reaches the next run, and
/// this one's prompt keeps the bytes it started with.
///
/// A channel run's memory is its session's, fixed when the session began,
/// with the recall the session keeps for the run's history start: so every
/// run of the session sends the same tools and the same recall until a
/// trim moves the start, or a forget marks the session for its next run.
/// `None` until the first run from that start, or that next run, read it
/// ([`SessionRecall::Unread`]), and for a session without memory.
pub fn frozen_memory(snapshot: &Snapshot) -> Option<FrozenMemory> {
    let Some(session) = &snapshot.session else {
        return snapshot.frozen_memory.clone();
    };
    let memory = session.memory.as_ref()?;
    match &session.recall {
        SessionRecall::Read(recall) => Some(FrozenMemory {
            memory_type_id: memory.memory_type_id,
            recall: recall.clone(),
            read_again: false,
        }),
        SessionRecall::Unread => None,
    }
}

/// Who a run's memory is for: an API or Console run's, the workspace; a
/// channel run's, its session's audience. `None` for a channel run whose
/// session has no memory, or lost it with the session.
pub fn memory_audience(snapshot: &Snapshot) -> Option<Audience> {
    match &snapshot.session {
        None => Some(Audience::Workspace),
        Some(session) => session.memory.map(|memory| memory.audience),
    }
}

/// Whether a channel run's memory went with its session: the run froze its
/// session's memory, or offers its tools, and the session doesn't hold it
/// any more, removed with its agent's channel. A run in progress holds its
/// session, so nothing else changes the session's memory under it.
fn session_memory_gone(snapshot: &Snapshot) -> bool {
    let Some(session) = &snapshot.session else {
        return false;
    };
    let used = snapshot
        .frozen_memory
        .as_ref()
        .map(|frozen| frozen.memory_type_id)
        .or_else(|| session.offer.tools().iter().find_map(|tool| tool.memory_type_id));
    used.is_some_and(|memory_type_id| {
        session
            .memory
            .is_none_or(|memory| memory.memory_type_id != memory_type_id)
            || (snapshot.frozen_memory.is_some() && session.recall == SessionRecall::Unread)
    })
}

fn model_request(
    snapshot: &Snapshot,
    turn: u32,
    attempt: u32,
    key_version: Option<u32>,
    (offer, memory): (&Offer, Option<&FrozenMemory>),
    steer: Option<&Steer>,
    wrap_up: bool,
) -> Result<ModelRequest, AdvanceError> {
    let mut messages = conversation(snapshot)?;
    if let Some(steer) = steer {
        messages.push(Message::User {
            text: steer.text.clone(),
        });
    }
    if wrap_up {
        messages.push(Message::User {
            text: WRAP_UP_NOTE.to_owned(),
        });
    }
    let recall = memory.and_then(|memory| sent_recall(snapshot, memory));
    Ok(ModelRequest {
        turn,
        attempt,
        key_version,
        model: snapshot.model.clone(),
        instructions: snapshot.instructions.clone(),
        memory: recall,
        messages,
        tools: offer.specs(),
        wrap_up,
    })
}

/// The recall a run sends of `memory`: none for a run started with memory
/// off, whatever a driver resolved, and never an empty one.
fn sent_recall(snapshot: &Snapshot, memory: &FrozenMemory) -> Option<String> {
    memory
        .recall
        .clone()
        .filter(|recall| snapshot.memory == MemoryMode::Agent && !recall.is_empty())
}

/// Whether the model had read an app's (an installation's) tool result
/// before it made `call`: a result of a call of an earlier turn, the app's
/// own answer or its own error. What a memory tool writes then may come
/// from that content, and its origin says so. A channel run counts any
/// earlier run in the same thread too, even one before the session started
/// over, through the session's flag: once one read an app's result, every
/// later save in the thread says so, after a trim or in a new run session
/// too, since a new run session reads the thread again, the agent's
/// earlier replies included, and saying it of a save that didn't need it
/// is the safe side.
pub fn after_app_content(snapshot: &Snapshot, call: &CallRecord) -> bool {
    if snapshot
        .session
        .as_ref()
        .is_some_and(|session| session.app_content_read)
    {
        return true;
    }
    snapshot.calls.iter().any(|earlier| {
        earlier.turn < call.turn
            && earlier
                .target
                .as_ref()
                .is_some_and(|target| matches!(target.host(), ToolHost::Installation(_)))
            && (earlier.state == CallState::Completed
                || (earlier.state == CallState::Failed
                    && earlier
                        .failure
                        .as_ref()
                        .is_some_and(|failure| failure.code == TOOL_ERROR)))
    })
}

/// The failure code of a call whose tool answered with an error of its own.
pub const TOOL_ERROR: &str = "tool_error";

/// Where a call to `tool` goes; `None` for the run's own tool, which goes
/// nowhere.
fn bound(tool: &OfferedTool) -> Option<BoundTarget> {
    if tool.host() == ToolHost::Run {
        return None;
    }
    Some(BoundTarget {
        installation_id: tool.installation_id,
        channel_connection_id: tool.channel_connection_id,
        memory_type_id: tool.memory_type_id,
        installation_short_id: tool.installation_short_id.clone(),
        installation_label: tool.installation_label.clone(),
        app_key: tool.app_key.clone(),
        app_name: tool.app_name.clone(),
        tool: tool.tool.clone(),
        definition_sha256: tool.definition_sha256,
    })
}

/// The digest a call to `target` with `arguments` is bound by, against
/// `definition`: an installation's call's, or a channel tool's, which
/// covers where the run was started. `None` for a channel tool's call in a
/// run that has no channel, or one through another connection than the
/// run's: neither is ever offered.
pub fn target_digest(
    snapshot: &Snapshot,
    target: &BoundTarget,
    definition: &Sha256Digest,
    arguments: &Map<String, Value>,
) -> Option<Sha256Digest> {
    match target.host() {
        ToolHost::Installation(installation_id) => Some(call_digest(
            installation_id,
            &target.app_key,
            &target.tool,
            definition,
            arguments,
        )),
        ToolHost::Channel(connection_id) => {
            let origin = &snapshot.session.as_ref()?.origin;
            (origin.connection_id == connection_id).then(|| {
                channel_call_digest(
                    connection_id,
                    &target.app_key,
                    &target.tool,
                    definition,
                    arguments,
                    (origin.conversation_id, &origin.thread_key),
                )
            })
        }
        ToolHost::Memory(memory_type_id) => Some(memory_call_digest(
            memory_type_id,
            &target.app_key,
            &target.tool,
            definition,
            arguments,
        )),
        ToolHost::Run => None,
    }
}

fn position(index: usize) -> Result<u32, AdvanceError> {
    u32::try_from(index).map_err(|_| AdvanceError::InvalidFact("more calls than a turn can hold"))
}

/// The calls of `completion` that need a policy decision, by position, with
/// the offered tool each names: those whose name is in the prepared
/// attempt's frozen offer, within the turn's call limit. The driver decides
/// each (the floor, then the policy) and passes the decisions as
/// [`Facts::decisions`].
pub fn calls_to_decide<'a>(
    snapshot: &'a Snapshot,
    completion: &Completion,
    limits: &Limits,
) -> Result<Vec<(u32, &'a OfferedTool)>, AdvanceError> {
    let Continuation::AwaitModel { turn, attempt } = snapshot.control.continuation else {
        return Err(AdvanceError::InvalidFact("no model attempt is prepared"));
    };
    let prepared = snapshot
        .model_attempt(turn, attempt)
        .ok_or(AdvanceError::InvalidSnapshot(
            "the prepared model attempt isn't recorded",
        ))?;
    let Reply::ToolCalls { calls, .. } = &completion.reply else {
        return Ok(Vec::new());
    };
    let mut wanted = Vec::new();
    for (index, call) in calls.iter().enumerate() {
        let position = position(index)?;
        if position >= limits.max_calls_per_turn {
            break;
        }
        // The run's own tool (stay_silent) is nobody's to decide on.
        if let Some(tool) = prepared
            .offer
            .find(&call.name)
            .filter(|tool| tool.host() != ToolHost::Run)
        {
            wanted.push((position, tool));
        }
    }
    Ok(wanted)
}

/// How a sender's outcome settles a call.
fn settlement(outcome: &SendOutcome, label: &str) -> Settlement {
    let failed = |code: &str, message: &str| Settlement {
        state: CallState::Failed,
        outcome: refused(message.to_owned()),
        failure: Some(Failure::new(code, message)),
    };
    match outcome {
        SendOutcome::Completed { result } => Settlement {
            state: CallState::Completed,
            outcome: CallOutcome {
                content: Value::Object(result.clone()).to_string(),
                is_error: false,
            },
            failure: None,
        },
        // The tool's own report is for the model; the timeline says what happened.
        SendOutcome::ToolError { result } => Settlement {
            state: CallState::Failed,
            outcome: refused(Value::Object(result.clone()).to_string()),
            failure: Some(Failure::new(TOOL_ERROR, "The tool reported an error.")),
        },
        SendOutcome::NotSent => failed(
            "tool_unreachable",
            "The app's server couldn't be reached, so the call wasn't made.",
        ),
        SendOutcome::Rejected => failed("tool_rejected", "The app's server refused the call without acting."),
        SendOutcome::Withheld => failed(
            "result_withheld",
            "The app's answer repeated the installation's credential, so it was withheld.",
        ),
        SendOutcome::Unknown => unknown(),
        SendOutcome::Unauthorized => failed(
            RECONNECT_REQUIRED,
            &format!("{label} needs to be reconnected before its tools can run."),
        ),
        SendOutcome::Refused { code, message } => failed(code, message),
    }
}

fn unknown_failure() -> Failure {
    Failure::new(
        "outcome_unknown",
        "The call was sent, but its outcome is unknown. It wasn't repeated.",
    )
}

fn unknown() -> Settlement {
    Settlement {
        state: CallState::Unknown,
        outcome: refused(UNKNOWN.to_owned()),
        failure: Some(unknown_failure()),
    }
}

/// The sender's outcome, fenced by its send claim.
fn record_outcome(snapshot: &Snapshot, sent: &SendResult) -> Result<Plan, AdvanceError> {
    let call = snapshot
        .call(sent.call_id)
        .ok_or(AdvanceError::InvalidFact("an outcome for a call this run doesn't have"))?;
    let attempt = call
        .attempt(sent.attempt)
        .filter(|attempt| attempt.invocation_id == sent.invocation_id)
        .ok_or(AdvanceError::InvalidFact(
            "an outcome for a send claim this call doesn't have",
        ))?;
    if attempt.outcome_recorded {
        return Ok(Plan::Idle(Idle::Recorded));
    }
    let latest = call.attempts.iter().map(|attempt| attempt.attempt).max() == Some(sent.attempt);
    let (settle, next) = match call.state {
        CallState::Started if latest => {
            let label = call
                .target
                .as_ref()
                .map_or("The installation", |target| target.installation_label.as_str());
            let awaited = snapshot.control.continuation
                == Continuation::AwaitCall {
                    call_id: call.id,
                    attempt: sent.attempt,
                };
            let next = if awaited && !snapshot.control.status.is_terminal() {
                Some(next_after(snapshot, call)?)
            } else {
                None
            };
            (Some(settlement(&sent.outcome, label)), next)
        }
        // Settled unknown after its send lease lapsed: the call stays
        // unknown, and this is kept as late evidence for operators.
        CallState::Unknown => (None, None),
        _ => {
            return Err(AdvanceError::InvalidSnapshot(
                "an unrecorded send claim on a call that isn't being sent",
            ));
        }
    };
    let guards = Guards {
        send: Some(SendGuard {
            call_id: call.id,
            attempt: attempt.attempt,
            dispatch_epoch: attempt.dispatch_epoch,
            invocation_id: attempt.invocation_id,
            lease: SendLease::Any,
        }),
        ..Guards::default()
    };
    let operation = Operation::RecordOutcome(RecordOutcome {
        call_id: call.id,
        attempt: sent.attempt,
        invocation_id: sent.invocation_id,
        outcome: sent.outcome.clone(),
        settle,
        next,
    });
    Ok(apply(snapshot, guards, operation, Io::Nothing))
}

/// Records what the provider counted for an answer no turn is made of, on
/// its attempt, once: an attempt that has its usage, or that isn't the one
/// this request was sent as, is left alone.
fn record_answer(snapshot: &Snapshot, answer: &LateAnswer) -> Plan {
    let keeps = snapshot
        .model_attempt(answer.turn, answer.attempt)
        .is_some_and(|recorded| {
            recorded.usage.is_none()
                && recorded.request_digest == answer.request_digest
                && matches!(
                    recorded.state,
                    ModelAttemptState::Prepared | ModelAttemptState::Abandoned
                )
        });
    if !keeps {
        return Plan::Idle(Idle::Recorded);
    }
    apply(
        snapshot,
        Guards::default(),
        Operation::RecordAnswer(RecordAnswer {
            turn: answer.turn,
            attempt: answer.attempt,
            request_digest: answer.request_digest,
            usage: answer.usage,
        }),
        Io::Nothing,
    )
}

/// A claimed worker's steps.
struct Worker<'a> {
    snapshot: &'a Snapshot,
    facts: &'a Facts,
    epoch: u64,
    claimant: ClaimantId,
}

impl Worker<'_> {
    /// Guards of a step that keeps the claim, renewing its lease.
    fn keeps(&self) -> Guards {
        Guards {
            owner: Some(OwnerGuard {
                epoch: self.epoch,
                claimant: self.claimant,
                renew_lease_ms: Some(self.facts.limits.lease_ms),
            }),
            not_cancelled: true,
            ..Guards::default()
        }
    }

    /// Guards of a step that releases the claim.
    fn releases(&self) -> Guards {
        Guards {
            owner: Some(OwnerGuard {
                epoch: self.epoch,
                claimant: self.claimant,
                renew_lease_ms: None,
            }),
            not_cancelled: true,
            ..Guards::default()
        }
    }

    fn apply(&self, guards: Guards, operation: Operation, then: Io) -> Plan {
        apply(self.snapshot, guards, operation, then)
    }

    fn finish(&self, ending: RunEnding) -> Plan {
        let closing = closing(self.snapshot, "run_failed", "The run ended before this call was made.");
        self.apply(
            self.releases(),
            Operation::Finish(Finish {
                ending,
                closing,
                abandons: prepared_attempt(self.snapshot),
            }),
            Io::Nothing,
        )
    }

    fn fail(&self, code: &str, message: impl Into<String>) -> Plan {
        self.finish(RunEnding::Failed {
            error: Failure::new(code, message),
        })
    }

    fn over_budget(&self) -> Option<Plan> {
        (self.facts.steps >= self.facts.limits.max_steps_per_claim).then(|| {
            self.apply(
                self.releases(),
                Operation::Yield(Yield {
                    why: YieldReason::StepBudget,
                }),
                Io::Nothing,
            )
        })
    }

    fn turns(&self) -> u32 {
        // Turns are bounded by the turn limit, far below u32::MAX.
        u32::try_from(self.snapshot.turns.len()).unwrap_or(u32::MAX)
    }

    fn need_model(&self, turn: u32) -> Result<Plan, AdvanceError> {
        if turn != self.turns() {
            return Err(AdvanceError::InvalidSnapshot(
                "the next turn isn't the one after the last",
            ));
        }
        if self.snapshot.calls.iter().any(|call| !call.state.is_settled()) {
            return Err(AdvanceError::InvalidSnapshot(
                "a call left unsettled before the next turn",
            ));
        }
        if self
            .snapshot
            .model_attempts
            .iter()
            .any(|attempt| attempt.turn == turn && attempt.state == ModelAttemptState::Prepared)
        {
            return Err(AdvanceError::InvalidSnapshot(
                "a prepared model attempt outside `AwaitModel`",
            ));
        }
        // It stayed silent, and every call it asked for with that is
        // settled: it ends here, with what it said, and nothing is posted.
        if self.snapshot.silent_reason.is_some() {
            let output = self
                .snapshot
                .turns
                .last()
                .and_then(|turn| turn.text.clone())
                .unwrap_or_default();
            return Ok(self.finish(RunEnding::Completed { output }));
        }
        if let Some(plan) = self.over_budget() {
            return Ok(plan);
        }
        // The run's own limits, and the deployment's for the counts it
        // doesn't set, against what its answers took so far. Checked here,
        // between requests: the one that crosses a limit was answered, and
        // is counted.
        if let Some((code, message)) = self.limit_reached(turn) {
            // A run told to wrap up asks once more, for its last answer.
            // Once it has, it asks for nothing: an answer that wasn't the
            // last (a channel run's empty one) leaves the limit to fail it.
            let wraps_up = self.facts.limits.of(self.snapshot).on_limit == Some(OnLimit::WrapUp);
            if wraps_up && self.snapshot.wrap_up_turn.is_none() {
                return self.prepare(turn, None, true);
            }
            return Ok(self.fail(code, message));
        }
        self.prepare(turn, None, false)
    }

    /// The limit the run has reached before asking for `turn`, if any, as
    /// the failure it ends with: its turns, then its tokens.
    fn limit_reached(&self, turn: u32) -> Option<(&'static str, String)> {
        let limits = self.facts.limits.of(self.snapshot);
        let limit = limits.max_turns.unwrap_or(self.facts.limits.max_turns);
        if turn >= limit {
            return Some((
                TOO_MANY_TURNS,
                format!("The agent took {limit} turns without finishing. Start a run with a narrower request."),
            ));
        }
        token_limit_reached(&limits, &self.snapshot.usage).map(|message| (TOKEN_LIMIT, message))
    }

    /// `wrap_up`: the run reached a limit, and `turn` is the one it asks
    /// for its last answer with. A turn's later attempts are what its
    /// first was.
    fn prepare(&self, turn: u32, abandons: Option<u32>, wrap_up: bool) -> Result<Plan, AdvanceError> {
        let wrap_up = wrap_up || self.snapshot.wrap_up_turn == Some(turn);
        // Frozen at the first attempt: a fresh offer, and the memory read
        // with it, are for that one only. What's frozen is what's sent.
        let (offer, memory) = match frozen_offer(self.snapshot) {
            Some(frozen) => (frozen, self.memory_frozen_or_read()?),
            None => (
                self.facts.offer.as_ref().ok_or(AdvanceError::MissingFact("offer"))?,
                self.facts.memory.clone(),
            ),
        };
        let memory = memory.map(|memory| FrozenMemory {
            memory_type_id: memory.memory_type_id,
            recall: sent_recall(self.snapshot, &memory),
            read_again: memory.read_again,
        });
        // A run of an organization's model calls it only while the model and
        // its connection are there and the provider takes the key.
        let key_version = match self.snapshot.model_id {
            // Admitted before organizations had models (migration 0031): it
            // names only a deployment's model, which nothing serves now.
            None => {
                return Ok(self.fail(
                    MODEL_UNAVAILABLE,
                    "The run was admitted before organizations had models, so it has none to call. Start it again.",
                ));
            }
            Some(_) => match self.facts.model_route.as_ref() {
                None => return Err(AdvanceError::MissingFact("model_route")),
                Some(RouteState::Usable { key_version }) => Some(*key_version),
                Some(RouteState::Removed) => {
                    let message = if self.snapshot.turns.is_empty() && self.snapshot.model_attempts.is_empty() {
                        "The run's model was removed before it started."
                    } else {
                        "The run's model was removed while the run was under way."
                    };
                    return Ok(self.fail(MODEL_UNAVAILABLE, message));
                }
                Some(RouteState::KeyInvalid { connection_label }) => {
                    return Ok(self.fail(
                        MODEL_KEY_INVALID,
                        format!(
                            "The model provider refused {connection_label}'s key. Replace it under Model providers."
                        ),
                    ));
                }
            },
        };
        let attempt = next_u32(
            self.snapshot
                .model_attempts
                .iter()
                .filter(|attempt| attempt.turn == turn)
                .map(|attempt| attempt.attempt)
                .max()
                .unwrap_or(0),
        )?;
        // Waiting thread messages join a channel run only before a turn's
        // first attempt: a retry asks exactly what its first attempt asked.
        let steer = self
            .facts
            .steer
            .as_ref()
            .filter(|_| self.snapshot.session.is_some() && attempt == 1 && abandons.is_none());
        let request = model_request(
            self.snapshot,
            turn,
            attempt,
            key_version,
            (offer, memory.as_ref()),
            steer,
            wrap_up,
        )?;
        validate_turn(&request.as_turn()).map_err(|_| AdvanceError::InvalidFact("a model request no model takes"))?;
        let operation = Operation::PrepareModel(PrepareModel {
            turn,
            attempt,
            abandons,
            request_digest: request.digest(),
            offer: offer.clone(),
            memory,
            key_version,
            steer: steer.cloned(),
            wrap_up,
        });
        Ok(self.apply(self.keeps(), operation, Io::CallModel(request)))
    }

    /// The memory a run whose offer is frozen sends: its own, or a channel
    /// run's session's. A channel run that's the first from its session's
    /// history start sends the recall the driver read now, from the
    /// session's type: it's kept on the session with this attempt, for this
    /// run alone when the type couldn't give one
    /// ([`FrozenMemory::read_again`]).
    fn memory_frozen_or_read(&self) -> Result<Option<FrozenMemory>, AdvanceError> {
        if let Some(frozen) = frozen_memory(self.snapshot) {
            return Ok(Some(frozen));
        }
        let Some(memory) = self.snapshot.session.as_ref().and_then(|session| session.memory) else {
            return Ok(None);
        };
        let read = self.facts.memory.as_ref().ok_or(AdvanceError::MissingFact("memory"))?;
        if read.memory_type_id != memory.memory_type_id {
            return Err(AdvanceError::InvalidFact(
                "a recall read from another type than the session's",
            ));
        }
        Ok(Some(read.clone()))
    }

    /// Whether an earlier attempt of `turn` than `attempt` timed out.
    fn timed_out_before(&self, turn: u32, attempt: u32) -> bool {
        self.snapshot
            .model_attempts
            .iter()
            .any(|earlier| earlier.turn == turn && earlier.attempt < attempt && earlier.timed_out)
    }

    fn await_model(&self, turn: u32, attempt: u32) -> Result<Plan, AdvanceError> {
        if turn != self.turns() {
            return Err(AdvanceError::InvalidSnapshot(
                "the awaited turn isn't the one after the last",
            ));
        }
        let prepared = self
            .snapshot
            .model_attempt(turn, attempt)
            .filter(|prepared| prepared.state == ModelAttemptState::Prepared)
            .ok_or(AdvanceError::InvalidSnapshot(
                "the awaited model attempt isn't prepared",
            ))?;
        let Some(answer) = &self.facts.model else {
            // Its worker stopped before committing an answer: ask again,
            // under a new attempt, and mark this one abandoned.
            return self.prepare(turn, Some(attempt), false);
        };
        if (answer.turn, answer.attempt) != (turn, attempt) {
            return Err(AdvanceError::InvalidFact("an answer to another model attempt"));
        }
        // Only its digest is compared: the key version isn't in it.
        let request = model_request(
            self.snapshot,
            turn,
            attempt,
            None,
            (&prepared.offer, frozen_memory(self.snapshot).as_ref()),
            None,
            self.snapshot.wrap_up_turn == Some(turn),
        )?;
        if request.digest() != prepared.request_digest {
            return Err(AdvanceError::InvalidSnapshot(
                "the conversation changed under a prepared model attempt",
            ));
        }
        let completion = match &answer.result {
            // A second timeout of the same turn fails the run: each may
            // have been billed.
            ModelResult::Unavailable(Unanswered {
                why: UnansweredWhy::TimedOut,
                ..
            }) if self.timed_out_before(turn, attempt) => {
                return Ok(self.fail(
                    MODEL_FAILED,
                    "The model provider took too long to answer twice in a row, so the run stopped rather than \
                     pay for a third try. Start it again, or choose a faster model.",
                ));
            }
            // On the job's last attempt the run fails now, with why.
            ModelResult::Unavailable(unanswered) if self.facts.last_attempt => {
                let (code, message) = match unanswered.why {
                    UnansweredWhy::NoAnswer | UnansweredWhy::TimedOut => {
                        (MODEL_UNAVAILABLE, "The model provider did not respond in time.")
                    }
                    UnansweredWhy::KeyReplaced => (
                        MODEL_UNAVAILABLE,
                        "The model provider's key was replaced on every try while the run waited. Start it again.",
                    ),
                    UnansweredWhy::Internal => (
                        RUN_UNAVAILABLE,
                        "The model provider's key couldn't be read on any try. Start the run again.",
                    ),
                };
                return Ok(self.fail(code, message));
            }
            // Release the claim at once, so the retry doesn't wait out the
            // lease, and record that nothing answered.
            ModelResult::Unavailable(unanswered) => {
                return Ok(self.apply(
                    self.releases(),
                    Operation::Yield(Yield {
                        why: YieldReason::ModelUnavailable {
                            turn,
                            attempt,
                            timed_out: unanswered.why == UnansweredWhy::TimedOut,
                            retry_after_secs: unanswered
                                .retry_after
                                .map(|after| u32::try_from(after.as_secs()).unwrap_or(u32::MAX)),
                        },
                    }),
                    Io::Nothing,
                ));
            }
            ModelResult::Failed(failure) => {
                return Ok(self.finish(RunEnding::Failed { error: failure.clone() }));
            }
            ModelResult::Answered(completion) => completion,
        };
        // The last answer of a run that reached a limit calls no tool: one
        // that does, from a provider that didn't hold it to that, is no
        // answer, and the limit fails the run.
        let past_limit = request.wrap_up && matches!(completion.reply, Reply::ToolCalls { .. });
        if past_limit || validate_completion(&request.as_turn(), completion).is_err() {
            // The provider answered, and counted it: its tokens are kept
            // with the attempt before the run fails.
            if prepared.usage.is_none() {
                return Ok(record_answer(
                    self.snapshot,
                    &LateAnswer {
                        turn,
                        attempt,
                        request_digest: prepared.request_digest,
                        usage: Usage::from(completion.usage),
                    },
                ));
            }
            if let (true, Some((code, message))) = (past_limit, self.limit_reached(turn)) {
                return Ok(self.fail(code, message));
            }
            return Ok(self.fail(
                MODEL_FAILED,
                "The model provider couldn't answer this run. Start it again.",
            ));
        }
        let usage = Usage::from(completion.usage);
        let commit = match &completion.reply {
            // A channel run that answers with nothing, and hasn't posted
            // anything with its tools, is told so once; a second empty
            // answer fails it. It never falls back to a text of its own.
            Reply::Text(text) if self.snapshot.session.is_some() && blank(&Some(text.clone()), 0) && !self.posted() => {
                if self.nudged() {
                    CommitTurn {
                        turn,
                        attempt,
                        text: Some(text.clone()),
                        usage,
                        calls: Vec::new(),
                        next: Continuation::Done,
                        ending: Some(RunEnding::Failed {
                            error: Failure::new(
                                EMPTY_OUTPUT,
                                "The agent answered with nothing twice and didn't say why it stayed silent, so \
                                 nothing was posted.",
                            ),
                        }),
                        silent: None,
                    }
                } else {
                    CommitTurn {
                        turn,
                        attempt,
                        text: Some(text.clone()),
                        usage,
                        calls: Vec::new(),
                        next: Continuation::NeedModel { turn: next_u32(turn)? },
                        ending: None,
                        silent: None,
                    }
                }
            }
            Reply::Text(text) => CommitTurn {
                turn,
                attempt,
                text: Some(text.clone()),
                usage,
                calls: Vec::new(),
                next: Continuation::Done,
                ending: Some(RunEnding::Completed { output: text.clone() }),
                silent: None,
            },
            Reply::ToolCalls { text, calls } => {
                let (calls, silent) = self.new_calls(&prepared.offer, calls)?;
                let open = calls
                    .iter()
                    .find(|call| matches!(call.state, CallState::Allowed | CallState::AwaitingApproval));
                let (next, ending) = match (open, &silent) {
                    (Some(call), _) => (
                        Continuation::NeedCall {
                            turn,
                            position: call.position,
                        },
                        None,
                    ),
                    // Stayed silent, with nothing left to send: it ends now.
                    (None, Some(_)) => (
                        Continuation::Done,
                        Some(RunEnding::Completed {
                            output: text.clone().unwrap_or_default(),
                        }),
                    ),
                    (None, None) => (Continuation::NeedModel { turn: next_u32(turn)? }, None),
                };
                CommitTurn {
                    turn,
                    attempt,
                    text: text.clone(),
                    usage,
                    calls,
                    next,
                    ending,
                    silent,
                }
            }
        };
        let guards = if commit.ending.is_some() {
            self.releases()
        } else {
            self.keeps()
        };
        Ok(self.apply(guards, Operation::CommitTurn(commit), Io::Nothing))
    }

    /// Whether an earlier turn of the run answered with nothing: it was
    /// told so once already.
    fn nudged(&self) -> bool {
        self.snapshot.turns.iter().any(|turn| {
            let calls = self.snapshot.calls.iter().filter(|call| call.turn == turn.turn).count();
            blank(&turn.text, calls)
        })
    }

    /// Whether the run posted a message with a channel tool, or may have
    /// (its outcome unknown): it answered the thread, whatever its last
    /// answer says.
    fn posted(&self) -> bool {
        self.snapshot.calls.iter().any(|call| {
            matches!(
                call.state,
                CallState::Started | CallState::Completed | CallState::Unknown
            ) && is_post(call.target.as_ref())
        })
    }

    /// Whether the run posted, or is to post once its calls are sent or
    /// approved: then it can't stay silent.
    fn posting(&self) -> bool {
        self.snapshot.calls.iter().any(|call| {
            matches!(
                call.state,
                CallState::Allowed
                    | CallState::AwaitingApproval
                    | CallState::Approved
                    | CallState::Started
                    | CallState::Completed
                    | CallState::Unknown
            ) && is_post(call.target.as_ref())
        })
    }

    /// Each call of the answer, looked up in the frozen offer and decided,
    /// and the reason the first `stay_silent` among them gave.
    fn new_calls(
        &self,
        offer: &Offer,
        asked: &[ModelToolCall],
    ) -> Result<(Vec<NewCall>, Option<String>), AdvanceError> {
        let limit = self.facts.limits.max_calls_per_turn;
        if self.facts.call_ids.len() < asked.len() {
            return Err(AdvanceError::MissingFact("call_ids"));
        }
        let ids = &self.facts.call_ids[..asked.len()];
        let fresh = ids
            .iter()
            .enumerate()
            .all(|(index, id)| !ids[..index].contains(id) && self.snapshot.call(*id).is_none());
        if !fresh {
            return Err(AdvanceError::InvalidFact("a call ID given twice or already used"));
        }
        let mut calls = Vec::with_capacity(asked.len());
        let mut silent: Option<String> = None;
        // A run either posts or stays silent, whichever it asks for first.
        let mut posting = self.posting();
        for (index, (call, id)) in asked.iter().zip(ids).enumerate() {
            let position = position(index)?;
            let mut new = NewCall {
                id: *id,
                position,
                model_call_id: call.id.clone(),
                model_tool_name: call.name.clone(),
                target: None,
                arguments: call.arguments.clone(),
                state: CallState::Refused,
                decision: None,
                call_digest: None,
                outcome: None,
                failure: None,
            };
            // Looked up, never parsed: a name not in the offer has no target.
            let Some(tool) = offer.find(&call.name) else {
                new.outcome = Some(refused(format!(
                    "There's no tool named {} available to you.",
                    call.name
                )));
                calls.push(new);
                continue;
            };
            // The run's own: settled as it's recorded, and nothing is sent.
            let Some(target) = bound(tool) else {
                match tools::silent_reason(&call.arguments) {
                    Some(_) if posting => {
                        new.outcome = Some(refused(POSTED_SO_NOT_SILENT.to_owned()));
                    }
                    Some(reason) => {
                        new.state = CallState::Completed;
                        new.outcome = Some(CallOutcome {
                            content: STAYED_SILENT.to_owned(),
                            is_error: false,
                        });
                        silent.get_or_insert(reason);
                    }
                    None => new.outcome = Some(refused(SILENT_WITHOUT_REASON.to_owned())),
                }
                calls.push(new);
                continue;
            };
            new.call_digest = Some(
                target_digest(self.snapshot, &target, &tool.definition_sha256, &call.arguments).ok_or(
                    AdvanceError::InvalidSnapshot("a channel tool offered outside its run's connection"),
                )?,
            );
            let posts = is_post(Some(&target));
            new.target = Some(target);
            if posts && silent.is_some() {
                new.failure = Some(Failure::new(TOOL_REFUSED, SILENT_SO_NOT_POSTED));
                new.outcome = Some(refused(SILENT_SO_NOT_POSTED.to_owned()));
                calls.push(new);
                continue;
            }
            if position >= limit {
                let reason = format!("Only {limit} calls can be made in one turn.");
                new.failure = Some(Failure::new(TOOL_REFUSED, reason.clone()));
                new.outcome = Some(refused(reason));
                calls.push(new);
                continue;
            }
            let decision = self
                .facts
                .decisions
                .iter()
                .find(|(decided, _)| *decided == position)
                .map(|(_, decision)| decision.clone())
                .ok_or(AdvanceError::MissingFact("decisions"))?;
            match &decision.verdict {
                CallVerdict::Allow => {
                    new.state = CallState::Allowed;
                    posting |= posts;
                }
                CallVerdict::RequireApproval { .. } => {
                    new.state = CallState::AwaitingApproval;
                    posting |= posts;
                }
                CallVerdict::Deny { reason } => {
                    new.failure = Some(Failure::new(refusal_code(&decision), reason.clone()));
                    new.outcome = Some(refused(reason.clone()));
                }
            }
            new.decision = Some(decision);
            calls.push(new);
        }
        Ok((calls, silent))
    }

    fn need_call(&self, turn: u32, position: u32) -> Result<Plan, AdvanceError> {
        if next_u32(turn)? != self.turns() {
            return Err(AdvanceError::InvalidSnapshot("the next call isn't of the last turn"));
        }
        let call = self
            .snapshot
            .call_at(turn, position)
            .ok_or(AdvanceError::InvalidSnapshot("the next call isn't recorded"))?;
        if let Some(plan) = self.over_budget() {
            return Ok(plan);
        }
        match call.state {
            CallState::AwaitingApproval => self.park_waiting(call),
            CallState::Allowed | CallState::Approved => self.authorize(call),
            _ => Err(AdvanceError::InvalidSnapshot("the next call isn't open")),
        }
    }

    /// The send check for `call`, which the driver must give.
    fn send_check(&self, call: &CallRecord) -> Result<&SendCheck, AdvanceError> {
        let check = self
            .facts
            .send_check
            .as_ref()
            .ok_or(AdvanceError::MissingFact("send_check"))?;
        if check.call_id != call.id {
            return Err(AdvanceError::InvalidFact("a send check for another call"));
        }
        Ok(check)
    }

    /// Refuses `call` at this step, never sent, with `code` and `message`.
    fn refuse(
        &self,
        call: &CallRecord,
        decision: &CallDecision,
        code: &str,
        message: String,
    ) -> Result<Plan, AdvanceError> {
        let operation = Operation::AuthorizeCall(AuthorizeCall {
            call_id: call.id,
            decision: decision.clone(),
            authorization: Authorization::Refuse {
                outcome: refused(message.clone()),
                failure: Failure::new(code, message),
            },
            next: next_after(self.snapshot, call)?,
        });
        Ok(self.apply(self.keeps(), operation, Io::Nothing))
    }

    /// Parks the run on a call waiting for approval, unless its installation
    /// went away (decision 0047): then nobody is asked, and the call is
    /// refused with why. Checked here as well as by the job the deletion or
    /// disconnection queued, which only finds runs already parked.
    fn park_waiting(&self, call: &CallRecord) -> Result<Plan, AdvanceError> {
        let target = call
            .target
            .as_ref()
            .ok_or(AdvanceError::InvalidSnapshot("an open call without a target"))?;
        let check = self.send_check(call)?;
        match check.installation.gone() {
            Some(gone) => {
                let (code, message) = gone_refusal(gone, target);
                self.refuse(call, &check.decision, code, message)
            }
            None => Ok(self.park(call, None)),
        }
    }

    fn park(&self, call: &CallRecord, decision: Option<CallDecision>) -> Plan {
        self.apply(
            self.releases(),
            Operation::Park(Park {
                call_id: call.id,
                decision,
            }),
            Io::Nothing,
        )
    }

    fn authorize(&self, call: &CallRecord) -> Result<Plan, AdvanceError> {
        let target = call
            .target
            .as_ref()
            .ok_or(AdvanceError::InvalidSnapshot("an open call without a target"))?;
        let check = self.send_check(call)?;
        let label = &target.installation_label;
        let refuse = |code: &str, message: String| self.refuse(call, &check.decision, code, message);
        if let Some(gone) = check.installation.gone() {
            let (code, message) = gone_refusal(gone, target);
            return refuse(code, message);
        }
        match check.installation {
            InstallationCheck::Usable | InstallationCheck::Removed | InstallationCheck::Disconnected => {}
            InstallationCheck::Unusable if target.channel().is_some() => {
                return refuse(
                    CONNECTION_UNUSABLE,
                    format!(
                        "{label} can't reach {} until it's reconnected, so this call wasn't made.",
                        target.app_name
                    ),
                );
            }
            InstallationCheck::Unusable => {
                return refuse(
                    TOOL_REFUSED,
                    format!("{label} can't be used as it's set up: check its app's configuration, or reconnect it."),
                );
            }
            // The call is refused; the next step fails the run.
            InstallationCheck::ReconnectRequired => {
                return refuse(
                    RECONNECT_REQUIRED,
                    format!("{label} needs to be reconnected before its tools can run."),
                );
            }
        }
        if let CallVerdict::Deny { reason } = &check.decision.verdict {
            return refuse(refusal_code(&check.decision), reason.clone());
        }
        // The digest binds the call, and any approval of it, to the pinned
        // definition it was decided against (and a channel tool's call to
        // where its run was started).
        let still = check
            .definition_sha256
            .and_then(|definition| target_digest(self.snapshot, target, &definition, &call.arguments));
        // The run offers the definition it started with: one gone or
        // changed since (a change accepted mid-run, say) is no longer
        // there for it to call, whenever the change came.
        if check.definition_sha256 != Some(target.definition_sha256) {
            return refuse(
                "tool_changed",
                format!("{} is no longer available in this run.", target.tool),
            );
        }
        if still != call.call_digest {
            return refuse(
                "tool_changed",
                format!(
                    "{}'s definition changed since this call was decided, so it wasn't made.",
                    target.tool
                ),
            );
        }
        // A call allowed then may need approval now. A person's approval
        // stands for what needed it.
        if matches!(check.decision.verdict, CallVerdict::RequireApproval { .. }) && call.state == CallState::Allowed {
            return Ok(self.park(call, Some(check.decision.clone())));
        }
        let invocation_id = self
            .facts
            .invocation_id
            .ok_or(AdvanceError::MissingFact("invocation_id"))?;
        let attempt = next_u32(call.attempts.iter().map(|attempt| attempt.attempt).max().unwrap_or(0))?;
        let operation = Operation::AuthorizeCall(AuthorizeCall {
            call_id: call.id,
            decision: check.decision.clone(),
            authorization: Authorization::Send {
                attempt,
                dispatch_epoch: self.epoch,
                invocation_id,
                send_lease_ms: self.facts.limits.send_lease_ms,
            },
            next: Continuation::AwaitCall {
                call_id: call.id,
                attempt,
            },
        });
        let io = match target.host() {
            ToolHost::Installation(installation_id) => Io::SendCall(SendRequest {
                organization_id: self.snapshot.organization_id,
                workspace_id: self.snapshot.workspace_id,
                call_id: call.id,
                attempt,
                invocation_id,
                installation_id,
                tool: target.tool.clone(),
                arguments: call.arguments.clone(),
            }),
            ToolHost::Channel(connection_id) => Io::SendChannel(Box::new(ChannelSendRequest {
                organization_id: self.snapshot.organization_id,
                workspace_id: self.snapshot.workspace_id,
                run_id: self.snapshot.run_id,
                call_id: call.id,
                attempt,
                invocation_id,
                connection_id,
                tool: target.tool.clone(),
                arguments: call.arguments.clone(),
                call_digest: call
                    .call_digest
                    .ok_or(AdvanceError::InvalidSnapshot("a channel call without its digest"))?,
                definition_sha256: target.definition_sha256,
                provider: target.app_key.clone(),
            })),
            ToolHost::Memory(memory_type_id) => Io::SendMemory(Box::new(MemorySendRequest {
                organization_id: self.snapshot.organization_id,
                workspace_id: self.snapshot.workspace_id,
                run_id: self.snapshot.run_id,
                call_id: call.id,
                attempt,
                invocation_id,
                memory_type_id,
                kind: target.app_key.clone(),
                tool: target.tool.clone(),
                arguments: call.arguments.clone(),
                call_digest: call
                    .call_digest
                    .ok_or(AdvanceError::InvalidSnapshot("a memory call without its digest"))?,
                definition_sha256: target.definition_sha256,
                after_app_content: after_app_content(self.snapshot, call),
                audience: memory_audience(self.snapshot).ok_or(AdvanceError::InvalidSnapshot(
                    "a memory call without its session's memory",
                ))?,
            })),
            ToolHost::Run => return Err(AdvanceError::InvalidSnapshot("the run's own tool sent")),
        };
        Ok(self.apply(self.keeps(), operation, io))
    }

    fn await_call(&self, call_id: ToolCallId, attempt: u32) -> Result<Plan, AdvanceError> {
        let call = self
            .snapshot
            .call(call_id)
            .filter(|call| call.state == CallState::Started)
            .ok_or(AdvanceError::InvalidSnapshot("the awaited call isn't being sent"))?;
        let sending = call
            .attempt(attempt)
            .ok_or(AdvanceError::InvalidSnapshot("the awaited send claim isn't recorded"))?;
        if sending.send_lease_until > self.facts.now {
            // Never settled unknown while its sender may still answer.
            return Ok(self.apply(
                self.releases(),
                Operation::Yield(Yield {
                    why: YieldReason::SendInFlight { call_id, attempt },
                }),
                Io::Nothing,
            ));
        }
        let guards = Guards {
            send: Some(SendGuard {
                call_id,
                attempt,
                dispatch_epoch: sending.dispatch_epoch,
                invocation_id: sending.invocation_id,
                lease: SendLease::Lapsed,
            }),
            ..self.keeps()
        };
        let operation = Operation::SettleUnknown(SettleUnknown {
            call_id,
            attempt,
            outcome: refused(UNKNOWN.to_owned()),
            failure: unknown_failure(),
            next: Some(next_after(self.snapshot, call)?),
        });
        Ok(self.apply(guards, operation, Io::Nothing))
    }
}

/// The API's admission of a new run: queued, `run.queued`, its first job.
pub fn admit(
    organization_id: OrganizationId,
    workspace_id: WorkspaceId,
    run_id: RunId,
    run: &NewRun,
) -> TransitionRequest {
    TransitionRequest::new(
        organization_id,
        workspace_id,
        run_id,
        0,
        Guards::default(),
        Operation::Admit(Admit {
            agent_id: run.agent_id,
            session_id: run.session_id,
            trigger: run.trigger,
            input: run.input.clone(),
            memory: run.memory,
            model: run.model.provider_model_id.clone(),
            model_id: run.model.model_id,
            connection_id: run.model.connection_id,
            instructions: run.instructions.clone(),
            execution_version: EXECUTION_VERSION,
            limits: run.limits,
            channel: run.channel.clone(),
        }),
    )
}

/// The snapshot, as long as it is of the scope the caller acts in.
fn in_scope(
    organization_id: OrganizationId,
    workspace_id: WorkspaceId,
    snapshot: &Snapshot,
) -> Result<&Snapshot, ControlError> {
    if snapshot.organization_id == organization_id && snapshot.workspace_id == workspace_id {
        if snapshot.control.revision == u64::MAX {
            return Err(ControlError::InvalidSnapshot("the run's revisions are exhausted"));
        }
        Ok(snapshot)
    } else {
        Err(ControlError::NotFound)
    }
}

/// A person's decision on a call, as an API key sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Approval<'a> {
    pub call_id: ToolCallId,
    pub decision: ApprovalDecision,
    pub api_key_id: ApiKeyId,
    /// The key's name, as the audit log records it.
    pub api_key_name: &'a str,
    /// For a denial, what the model reads back.
    pub reason: Option<&'a str>,
}

fn request(snapshot: &Snapshot, guards: Guards, operation: Operation) -> TransitionRequest {
    TransitionRequest::new(
        snapshot.organization_id,
        snapshot.workspace_id,
        snapshot.run_id,
        snapshot.control.revision,
        guards,
        operation,
    )
}

/// An API key's decision on the call the run waits for, bound to the call's
/// recorded digest. `request_id` is fresh for each caller's request.
pub fn resolve_approval(
    organization_id: OrganizationId,
    workspace_id: WorkspaceId,
    snapshot: &Snapshot,
    request_id: RequestId,
    approval: Approval<'_>,
) -> Result<TransitionRequest, ControlError> {
    let Approval {
        call_id,
        decision,
        api_key_id,
        api_key_name,
        reason,
    } = approval;
    let snapshot = in_scope(organization_id, workspace_id, snapshot)?;
    let control = &snapshot.control;
    if !supports(control.execution_version) {
        return Err(ControlError::UnsupportedVersion(control.execution_version));
    }
    let waiting = control.status == RunStatus::WaitingForApproval
        && control.continuation == Continuation::AwaitApproval { call_id };
    let call = snapshot
        .call(call_id)
        .filter(|call| waiting && call.state == CallState::AwaitingApproval)
        .ok_or(ControlError::NotWaiting)?;
    let (outcome, next) = match decision {
        ApprovalDecision::Approved => (
            None,
            Continuation::NeedCall {
                turn: call.turn,
                position: call.position,
            },
        ),
        ApprovalDecision::Denied => (
            Some(refused(match reason {
                Some(reason) => format!("A person denied this call, so it wasn't made. Their reason: {reason}"),
                None => DENIED.to_owned(),
            })),
            next_after(snapshot, call)?,
        ),
    };
    Ok(request(
        snapshot,
        Guards::default(),
        Operation::ResolveApproval(ResolveApproval {
            request_id,
            call_id,
            call_digest: call.call_digest,
            decision,
            api_key_id,
            api_key_name: api_key_name.to_owned(),
            reason: reason.map(str::to_owned),
            outcome,
            next,
        }),
    ))
}

/// Refuses the call the run waits on for approval because what it goes to,
/// `went`, went away: its installation (decision 0047), or the memory type
/// its run remembers in, only ever deleted. The call is never sent, and the
/// run goes on without asking anyone. The job the deletion or disconnection
/// queued builds it; `request_id` is fresh for each of its requests.
/// [`ControlError::NotWaiting`] unless the run waits for a decision on a
/// call to it.
pub fn refuse_waiting(
    organization_id: OrganizationId,
    workspace_id: WorkspaceId,
    snapshot: &Snapshot,
    request_id: RequestId,
    went: WentAway,
    gone: Gone,
) -> Result<TransitionRequest, ControlError> {
    let snapshot = in_scope(organization_id, workspace_id, snapshot)?;
    let control = &snapshot.control;
    if !supports(control.execution_version) {
        return Err(ControlError::UnsupportedVersion(control.execution_version));
    }
    let Continuation::AwaitApproval { call_id } = control.continuation else {
        return Err(ControlError::NotWaiting);
    };
    let call = snapshot
        .call(call_id)
        .filter(|call| control.status == RunStatus::WaitingForApproval && call.state == CallState::AwaitingApproval)
        .ok_or(ControlError::NotWaiting)?;
    let target = call
        .target
        .as_ref()
        .filter(|target| went.binds(target))
        .ok_or(ControlError::NotWaiting)?;
    let (code, message) = gone_refusal(gone, target);
    Ok(request(
        snapshot,
        Guards::default(),
        Operation::RefuseWaiting(RefuseWaiting {
            request_id,
            call_id,
            went,
            outcome: refused(message.clone()),
            failure: Failure::new(code, message),
            next: next_after(snapshot, call)?,
        }),
    ))
}

/// Whether a worker may be about to park the run on a call waiting for
/// approval on what `went`: the run is at that call and hasn't parked. The
/// worker read the installation or the type before parking, perhaps before
/// it went, so the job that refuses such calls waits for the park rather
/// than miss it.
pub fn may_park_on(snapshot: &Snapshot, went: WentAway) -> bool {
    let control = &snapshot.control;
    let Continuation::NeedCall { turn, position } = control.continuation else {
        return false;
    };
    control.status == RunStatus::Running
        && snapshot.call_at(turn, position).is_some_and(|call| {
            call.state == CallState::AwaitingApproval && call.target.as_ref().is_some_and(|target| went.binds(target))
        })
}

/// Cancels a run that isn't finished: every open call closed with
/// `run_cancelled`, no claim or send after it. A send already authorized
/// may still complete; its outcome is recorded. `request_id` is fresh for
/// each caller's request; `actor` is who asked, as the timeline and the
/// audit log name them.
pub fn cancel(
    organization_id: OrganizationId,
    workspace_id: WorkspaceId,
    snapshot: &Snapshot,
    request_id: RequestId,
    source: RunTrigger,
    actor: AuditActor,
) -> Result<TransitionRequest, ControlError> {
    let snapshot = in_scope(organization_id, workspace_id, snapshot)?;
    if snapshot.control.status.is_terminal() {
        return Err(ControlError::Finished);
    }
    let message = "The run was cancelled, so this call wasn't made.";
    let closing = Closing {
        calls: snapshot.open_calls(),
        outcome: refused(message.to_owned()),
        failure: Failure::new("run_cancelled", message),
    };
    Ok(request(
        snapshot,
        Guards::default(),
        Operation::Cancel(Cancel {
            request_id,
            source,
            actor,
            closing,
            abandons: prepared_attempt(snapshot),
        }),
    ))
}

/// The sweep's failure of a run no job takes forward: `run_unavailable`,
/// unless a worker's lease on it, or a call's send lease, is still live at
/// `now`. A call being sent stays `started`; once its send lease lapses,
/// [`advance`] settles it `unknown`. `request_id` is fresh for each sweep.
pub fn fail_abandoned(
    organization_id: OrganizationId,
    workspace_id: WorkspaceId,
    snapshot: &Snapshot,
    request_id: RequestId,
    now: Timestamp,
) -> Result<TransitionRequest, ControlError> {
    let snapshot = in_scope(organization_id, workspace_id, snapshot)?;
    let control = &snapshot.control;
    match control.status {
        RunStatus::Queued | RunStatus::Running => {}
        RunStatus::WaitingForApproval => return Err(ControlError::NotAbandoned),
        RunStatus::Completed | RunStatus::Failed | RunStatus::Cancelled => return Err(ControlError::Finished),
    }
    if control.lease_until.is_some_and(|until| until > now) {
        return Err(ControlError::Claimed);
    }
    if !sends_in_flight(snapshot).all(|(_, attempt)| attempt.send_lease_until <= now) {
        return Err(ControlError::Sending);
    }
    Ok(request(
        snapshot,
        Guards {
            no_live_claim: true,
            no_live_send: true,
            ..Guards::default()
        },
        Operation::FailAbandoned(FailAbandoned {
            request_id,
            error: Failure::new(RUN_UNAVAILABLE, "The run couldn't continue. Start it again."),
            closing: closing(snapshot, "run_failed", "The run ended before this call was made."),
            abandons: prepared_attempt(snapshot),
        }),
    ))
}

#[cfg(test)]
mod tests;
