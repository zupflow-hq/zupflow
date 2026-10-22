//! Channel providers ([`zupflow_core::channels::provider::ChannelProvider`]).
//!
//! [`custom`] delivers an agent's messages to a chat an organization's own
//! product runs, signed with the connection's secret, through the outbound
//! path. [`fake`] reads deliveries in Slack's
//! wire format, signed as Slack signs them, and its [`fake::FakeChat`]
//! keeps a team's chat in memory, for development and tests. It calls no
//! one and holds no credential.

pub mod custom;
#[cfg(feature = "fake")]
pub mod fake;
