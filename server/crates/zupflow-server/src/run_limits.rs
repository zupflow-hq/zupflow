//! Run limits as the API takes and shows them: an agent's own
//! (`agents.rs`), what a run is started with (`runs.rs`), and the
//! deployment's defaults for the counts neither sets
//! ([`crate::config::Config::run_limits`]).
//!
//! `limits` is an object of up to four counts, each a whole number in its
//! range or `null`, and `on_limit`, what a run does at one (`fail`, which
//! `null` means too, or `wrap_up`); a field left out is `null`. One out of range, or of
//! another shape, is refused where it is (`fields["limits.max_turns"]`),
//! and anything but an object as `limits` itself.

use serde_json::Value;
use zupflow_core::runs::reducer::Limits;
use zupflow_core::runs::{LimitField, OnLimit, RunLimits};

use crate::input::{Fields, Object};

/// `limits` as a body sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SentLimits {
    /// Left out.
    Absent,
    /// `null`.
    Null,
    /// An object: its counts, a count left out or `null` being unset.
    Set(RunLimits),
}

/// Reads `limits` from `body`, noting what's wrong with it in `fields`.
pub(crate) fn sent_limits(body: &Object, fields: &mut Fields) -> SentLimits {
    let object = match body.0.get("limits") {
        None => return SentLimits::Absent,
        Some(Value::Null) => return SentLimits::Null,
        Some(Value::Object(object)) => object,
        Some(_) => {
            fields.invalid("limits", "Send the limits as an object.");
            return SentLimits::Absent;
        }
    };
    let mut limits = RunLimits::default();
    for field in LimitField::ALL {
        let value = match object.get(field.as_str()) {
            None | Some(Value::Null) => continue,
            Some(value) => value.as_u64().filter(|value| RunLimits::in_range(field, *value)),
        };
        match value {
            Some(value) => limits.set(field, Some(value)),
            None => fields.invalid(
                &format!("limits.{}", field.as_str()),
                match field {
                    LimitField::MaxTurns => "Use a whole number from 1 to 500.",
                    _ => "Use a whole number of tokens, 1 or more.",
                },
            ),
        }
    }
    match object.get("on_limit") {
        None | Some(Value::Null) => {}
        Some(value) => match value.as_str().and_then(OnLimit::parse) {
            Some(on_limit) => limits.on_limit = Some(on_limit),
            None => fields.invalid("limits.on_limit", "Use `fail` or `wrap_up`."),
        },
    }
    SentLimits::Set(limits)
}

/// The deployment's defaults as limits: what a run follows for each count
/// neither it nor its agent sets.
pub(crate) fn defaults(limits: &Limits) -> RunLimits {
    RunLimits {
        max_turns: Some(limits.max_turns),
        max_output_tokens: limits.max_output_tokens,
        max_uncached_input_tokens: limits.max_uncached_input_tokens,
        max_cache_read_input_tokens: limits.max_cache_read_input_tokens,
        on_limit: None,
    }
}

/// An agent's limits as the contract shows them: `null` when it sets none.
pub(crate) fn shown(limits: RunLimits) -> Option<RunLimits> {
    (!limits.is_unset()).then_some(limits)
}
