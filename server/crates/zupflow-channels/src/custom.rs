//! The custom channel provider: a chat an organization's own product runs.
//!
//! A `custom` connection is registered through the API for one agent, with
//! a delivery URL; the product tells Zupflow what happens in its chat
//! through the API too (`POST …/channel-connections/{connection}/events`),
//! so nothing reaches this provider's inbound methods, which refuse
//! everything. What it does is the other way: each change the agent makes
//! (a post, an edit, a deletion, a reaction) is one JSON `POST` to the
//! connection's delivery URL through [`OutboundHttp`], signed as webhooks
//! are (`Zupflow-Signature: t=<unix seconds>,v1=<hex HMAC-SHA256 of
//! "<t>.<raw body>">`, [`zupflow_core::webhooks::signature`]) with the
//! connection's signing secret:
//!
//! ```json
//! { "type": "message.post", "conversation_id": "…", "thread_id": "…" | null,
//!   "message_id": "…", "text": "…", "emoji": "…", "send_id": "…" }
//! ```
//!
//! `message_id` is there for an edit, a deletion or a reaction, `text` for a
//! post or an edit, `emoji` for a reaction. `send_id` names the send: the
//! same on every attempt, so the product treats a repeat as the first. A
//! post's answer is read for its `message_id` (and nothing else, within
//! [`MAX_ANSWER_BYTES`]); any other `2xx` is done. `429` waits
//! (`Retry-After`), `5xx` and no connection are tried again, a timeout or a
//! connection that broke partway is an unknown outcome, `401` and `403`
//! refuse the credential, `404` deletes what's already gone, and anything
//! else is refused. The other side's words go nowhere.
//!
//! A post whose answer was lost is settled by posting it again with the
//! same `send_id` ([`ChannelProvider::find_sent`]): the product must answer
//! a repeated `send_id` with the message it made the first time, not a new
//! one. People, history, DMs and typing aren't asked for: those are the
//! trait's defaults (unsupported).
//!
//! The connection's credential is JSON, `{ "delivery_url", "signing_secret" }`
//! ([`credential`]), sealed like any connection's token and read only here.

use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};
use zeroize::Zeroizing;
use zupflow_core::channels::ChannelProviderKind;
use zupflow_core::channels::provider::{
    ChannelProvider, InboundDelivery, InboundRefusal, InboundRequest, MessageRef, OutgoingPost, ProviderCallError,
    SignatureHeaders,
};
use zupflow_core::outbound::{Limits, Method, OutboundError, OutboundHttp, OutboundRequest, Refusal};
use zupflow_core::time::Timestamp;

/// The longest text a post carries, in characters: longer is cut, and
/// marked; an edit that long is refused.
pub const MAX_TEXT: usize = 40_000;

/// The most of an answer that is read.
pub const MAX_ANSWER_BYTES: usize = 64 << 10;

/// How long a delivery may take.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// The longest message ID an answer gives that Zupflow keeps.
const MAX_MESSAGE_ID: usize = 100;

/// How long a `Retry-After` may ask for: longer is read as an hour.
const MAX_RETRY_AFTER_SECS: u64 = 60 * 60;

/// What a `429` without a usable `Retry-After` waits.
const DEFAULT_RETRY_AFTER_SECS: u64 = 5;

/// What the headers would be if anything came in this way: nothing does.
const HEADERS: SignatureHeaders = SignatureHeaders {
    timestamp: "Zupflow-Timestamp",
    signature: "Zupflow-Signature",
};

/// A connection's credential, as sealed: its delivery URL and signing
/// secret together, in the form [`CustomChannelProvider`] reads back.
pub fn credential(delivery_url: &str, signing_secret: &str) -> Zeroizing<String> {
    Zeroizing::new(json!({ "delivery_url": delivery_url, "signing_secret": signing_secret }).to_string())
}

/// A credential, opened: wiped when dropped.
#[derive(serde::Deserialize, zeroize::Zeroize, zeroize::ZeroizeOnDrop)]
struct Opened {
    delivery_url: String,
    signing_secret: String,
}

fn open(token: &str) -> Result<Opened, ProviderCallError> {
    let unreadable = ProviderCallError::Refused("credential_unreadable");
    let opened: Opened = serde_json::from_str(token).map_err(|_| unreadable)?;
    if opened.delivery_url.is_empty() || opened.signing_secret.is_empty() {
        return Err(unreadable);
    }
    Ok(opened)
}

/// `text`, cut to [`MAX_TEXT`] characters with the cut marked.
fn cut(text: &str) -> String {
    if text.chars().count() <= MAX_TEXT {
        return text.to_owned();
    }
    let kept: String = text.chars().take(MAX_TEXT - 1).collect();
    format!("{kept}…")
}

fn thread(thread_key: &str) -> Value {
    if thread_key.is_empty() {
        Value::Null
    } else {
        Value::String(thread_key.to_owned())
    }
}

fn retry_after(headers: &[(String, String)]) -> u64 {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("retry-after"))
        .and_then(|(_, value)| value.trim().parse::<u64>().ok())
        .map_or(DEFAULT_RETRY_AFTER_SECS, |seconds| {
            seconds.clamp(1, MAX_RETRY_AFTER_SECS)
        })
}

/// What the product's chat answers, as far as Zupflow reads it.
enum Answer {
    Done(Vec<u8>),
    NotFound,
}

/// The custom provider: see the module's notes. Holds no credential: each
/// call carries its connection's.
#[derive(Debug, Clone, Copy, Default)]
pub struct CustomChannelProvider;

impl CustomChannelProvider {
    /// Sends one change, signed, and classifies what came back.
    async fn deliver(&self, http: &dyn OutboundHttp, token: &str, body: &Value) -> Result<Answer, ProviderCallError> {
        let opened = open(token)?;
        let bytes = serde_json::to_vec(body).map_err(|_| ProviderCallError::Refused("unserializable"))?;
        let now = Timestamp::now().millis().div_euclid(1000);
        let signature = zupflow_core::webhooks::signature(opened.signing_secret.as_bytes(), now, &bytes);
        let request = OutboundRequest {
            method: Method::Post,
            url: opened.delivery_url.clone(),
            headers: vec![
                ("Content-Type".to_owned(), "application/json".to_owned()),
                ("User-Agent".to_owned(), "Zupflow-Channels/1".to_owned()),
                ("Zupflow-Signature".to_owned(), signature),
            ],
            body: Some(bytes),
            credential: None,
        };
        let limits = Limits {
            timeout: TIMEOUT,
            max_response_bytes: MAX_ANSWER_BYTES,
        };
        let response = match http.send(request, limits).await {
            Ok(response) => response,
            // It may have arrived and been acted on: find it before sending again.
            Err(OutboundError::TimedOut | OutboundError::Failed | OutboundError::TooLarge) => {
                return Err(ProviderCallError::OutcomeUnknown);
            }
            Err(OutboundError::Unreachable | OutboundError::Refused(Refusal::Unresolvable)) => {
                return Err(ProviderCallError::Unavailable);
            }
            Err(OutboundError::Redirected) => return Err(ProviderCallError::Refused("delivery_redirected")),
            Err(OutboundError::Refused(_)) => return Err(ProviderCallError::Refused("delivery_url_refused")),
        };
        // The secret never comes back through here, should the chat echo it.
        let mut body = response.body;
        zupflow_core::outbound::scrub(&mut body, opened.signing_secret.as_bytes());
        match response.status {
            200..=299 => Ok(Answer::Done(body)),
            404 => Ok(Answer::NotFound),
            429 => Err(ProviderCallError::RateLimited {
                retry_after_secs: retry_after(&response.headers),
            }),
            401 | 403 => Err(ProviderCallError::TokenRefused),
            408 | 500..=599 => Err(ProviderCallError::Unavailable),
            _ => Err(ProviderCallError::Refused("delivery_refused")),
        }
    }

    /// A post, as the product's chat receives it; its message's ID.
    async fn post_once(
        &self,
        http: &dyn OutboundHttp,
        token: &str,
        post: &OutgoingPost<'_>,
    ) -> Result<String, ProviderCallError> {
        let body = json!({
            "type": "message.post",
            "conversation_id": post.conversation_external_id,
            "thread_id": thread(post.thread_key),
            "text": cut(post.text),
            "send_id": post.send_id,
        });
        match self.deliver(http, token, &body).await? {
            Answer::Done(answer) => {
                let answer: Value =
                    serde_json::from_slice(&answer).map_err(|_| ProviderCallError::Refused("no_message_id"))?;
                answer
                    .get("message_id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty() && id.chars().count() <= MAX_MESSAGE_ID)
                    .map(str::to_owned)
                    .ok_or(ProviderCallError::Refused("no_message_id"))
            }
            Answer::NotFound => Err(ProviderCallError::Refused("conversation_not_found")),
        }
    }

    /// A change to a message, as the product's chat receives it.
    async fn change(
        &self,
        http: &dyn OutboundHttp,
        token: &str,
        kind: &str,
        message: &MessageRef<'_>,
        extra: (&str, Option<&str>),
    ) -> Result<Answer, ProviderCallError> {
        let (field, value) = extra;
        let mut body = json!({
            "type": kind,
            "conversation_id": message.conversation_external_id,
            "thread_id": Value::Null,
            "message_id": message.external_id,
            "send_id": message.send_id,
        });
        if let (Some(value), Some(object)) = (value, body.as_object_mut()) {
            object.insert(field.to_owned(), Value::String(value.to_owned()));
        }
        self.deliver(http, token, &body).await
    }
}

#[async_trait]
impl ChannelProvider for CustomChannelProvider {
    fn kind(&self) -> ChannelProviderKind {
        ChannelProviderKind::Custom
    }

    fn signature_headers(&self) -> SignatureHeaders {
        HEADERS
    }

    /// Nothing is delivered to a custom connection this way.
    fn check_timestamp(&self, _request: &InboundRequest<'_>, _now: Timestamp) -> Result<(), InboundRefusal> {
        Err(InboundRefusal::Stale)
    }

    fn verify(
        &self,
        _request: &InboundRequest<'_>,
        _signing_secret: &[u8],
        _now: Timestamp,
    ) -> Result<(), InboundRefusal> {
        Err(InboundRefusal::InvalidSignature)
    }

    fn read(&self, _body: &[u8], _now: Timestamp) -> Result<InboundDelivery, InboundRefusal> {
        Err(InboundRefusal::Unreadable)
    }

    async fn post(
        &self,
        http: &dyn OutboundHttp,
        token: &str,
        post: &OutgoingPost<'_>,
    ) -> Result<String, ProviderCallError> {
        self.post_once(http, token, post).await
    }

    /// Posts it again with the same `send_id`, which the product answers
    /// with the message it made the first time.
    async fn find_sent(
        &self,
        http: &dyn OutboundHttp,
        token: &str,
        post: &OutgoingPost<'_>,
        _attempted_at: Timestamp,
    ) -> Result<Option<String>, ProviderCallError> {
        self.post_once(http, token, post).await.map(Some)
    }

    async fn edit(
        &self,
        http: &dyn OutboundHttp,
        token: &str,
        message: &MessageRef<'_>,
        text: &str,
    ) -> Result<(), ProviderCallError> {
        if text.chars().count() > MAX_TEXT {
            return Err(ProviderCallError::Refused("too_long"));
        }
        match self
            .change(http, token, "message.edit", message, ("text", Some(text)))
            .await?
        {
            Answer::Done(_) => Ok(()),
            Answer::NotFound => Err(ProviderCallError::Refused("message_not_found")),
        }
    }

    async fn delete(
        &self,
        http: &dyn OutboundHttp,
        token: &str,
        message: &MessageRef<'_>,
    ) -> Result<(), ProviderCallError> {
        // Gone already is deleted.
        self.change(http, token, "message.delete", message, ("text", None))
            .await
            .map(|_| ())
    }

    async fn react(
        &self,
        http: &dyn OutboundHttp,
        token: &str,
        message: &MessageRef<'_>,
        emoji: &str,
        remove: bool,
    ) -> Result<(), ProviderCallError> {
        let kind = if remove { "reaction.remove" } else { "reaction.add" };
        match self.change(http, token, kind, message, ("emoji", Some(emoji))).await? {
            Answer::Done(_) => Ok(()),
            Answer::NotFound => Err(ProviderCallError::Refused("message_not_found")),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::sync::Mutex;

    use zupflow_core::outbound::OutboundResponse;

    use super::*;

    /// One request the chat received: its URL, headers, body and limits.
    type Received = (String, Vec<(String, String)>, Vec<u8>, Limits);

    /// The product's chat: answers each request as told, and keeps what it received.
    #[derive(Default)]
    struct Chat {
        answers: Mutex<Vec<Result<OutboundResponse, OutboundError>>>,
        received: Mutex<Vec<Received>>,
    }

    impl Chat {
        fn answering(answers: Vec<Result<OutboundResponse, OutboundError>>) -> Self {
            Self {
                answers: Mutex::new(answers),
                received: Mutex::default(),
            }
        }

        fn last(&self) -> (String, Vec<(String, String)>, Value, Limits) {
            let received = self.received.lock().unwrap();
            let (url, headers, body, limits) = received.last().expect("a request").clone();
            (url, headers, serde_json::from_slice(&body).unwrap(), limits)
        }
    }

    #[async_trait]
    impl OutboundHttp for Chat {
        async fn send(&self, request: OutboundRequest, limits: Limits) -> Result<OutboundResponse, OutboundError> {
            assert_eq!(request.method, Method::Post);
            assert!(request.credential.is_none(), "the secret never leaves");
            self.received.lock().unwrap().push((
                request.url,
                request.headers,
                request.body.unwrap_or_default(),
                limits,
            ));
            let mut answers = self.answers.lock().unwrap();
            if answers.is_empty() {
                Ok(answer(200, br#"{}"#))
            } else {
                answers.remove(0)
            }
        }
    }

    fn answer(status: u16, body: &[u8]) -> OutboundResponse {
        OutboundResponse {
            status,
            headers: vec![("Retry-After".to_owned(), "7".to_owned())],
            body: body.to_vec(),
        }
    }

    const SECRET: &str = "chsec_test_abcdefghijklmnopqrstuvwxyz012345";

    fn token() -> Zeroizing<String> {
        credential("https://chat.northwind.example/zupflow", SECRET)
    }

    fn post<'a>(thread_key: &'a str, text: &'a str) -> OutgoingPost<'a> {
        OutgoingPost {
            conversation_external_id: "dm-ana",
            thread_key,
            text,
            send_id: "run_034HXHH2LZFzvoaSAhfGVD",
        }
    }

    const MESSAGE: MessageRef<'static> = MessageRef {
        conversation_external_id: "general",
        external_id: "m-9",
        send_id: "call_034HXHH2LZFzvoaSAhfGVE",
    };

    #[tokio::test]
    async fn posts_signed_json_and_reads_the_messages_id() {
        let chat = Chat::answering(vec![Ok(answer(201, br#"{"message_id":"m-42","ignored":"x"}"#))]);
        let posted = CustomChannelProvider.post(&chat, &token(), &post("", "On it.")).await;
        assert_eq!(posted, Ok("m-42".to_owned()));
        let (url, headers, body, limits) = chat.last();
        assert_eq!(url, "https://chat.northwind.example/zupflow");
        assert_eq!(
            body,
            json!({
                "type": "message.post",
                "conversation_id": "dm-ana",
                "thread_id": null,
                "text": "On it.",
                "send_id": "run_034HXHH2LZFzvoaSAhfGVD",
            })
        );
        assert_eq!(limits.max_response_bytes, MAX_ANSWER_BYTES);
        let header = |name: &str| {
            headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(header("Content-Type").as_deref(), Some("application/json"));
        // Signed as a webhook is: the same function the SDK's verifier checks.
        let signature = header("Zupflow-Signature").expect("signed");
        let t: i64 = signature
            .strip_prefix("t=")
            .and_then(|rest| rest.split(',').next())
            .and_then(|t| t.parse().ok())
            .expect("a timestamp");
        let raw = chat.received.lock().unwrap().last().unwrap().2.clone();
        assert_eq!(signature, zupflow_core::webhooks::signature(SECRET.as_bytes(), t, &raw));
        assert!((Timestamp::now().millis() / 1000 - t).abs() < 60);
        // Nothing the request carries is the secret itself.
        assert!(!headers.iter().any(|(_, value)| value.contains(SECRET)));
        assert!(!String::from_utf8_lossy(&raw).contains(SECRET));
    }

    #[tokio::test]
    async fn never_reads_the_secret_back() {
        let echoed = format!(r#"{{"message_id":"{SECRET}"}}"#);
        let chat = Chat::answering(vec![Ok(answer(200, echoed.as_bytes()))]);
        let posted = CustomChannelProvider.post(&chat, &token(), &post("", "hi")).await;
        assert!(!posted.unwrap_or_default().contains(SECRET));
    }

    #[tokio::test]
    async fn posts_in_a_thread_and_cuts_text_too_long() {
        let chat = Chat::answering(vec![Ok(answer(200, br#"{"message_id":"m-1"}"#))]);
        let long = "x".repeat(MAX_TEXT + 10);
        CustomChannelProvider
            .post(&chat, &token(), &post("m-0", &long))
            .await
            .unwrap();
        let (_, _, body, _) = chat.last();
        assert_eq!(body["thread_id"], "m-0");
        let text = body["text"].as_str().unwrap();
        assert_eq!(text.chars().count(), MAX_TEXT);
        assert!(text.ends_with('…'));
    }

    #[tokio::test]
    async fn classifies_what_comes_back_by_status_and_kind() {
        let cases: Vec<(
            Result<OutboundResponse, OutboundError>,
            Result<String, ProviderCallError>,
        )> = vec![
            (
                Ok(answer(429, b"slow down")),
                Err(ProviderCallError::RateLimited { retry_after_secs: 7 }),
            ),
            (Ok(answer(503, b"")), Err(ProviderCallError::Unavailable)),
            (Ok(answer(500, b"")), Err(ProviderCallError::Unavailable)),
            (Ok(answer(401, b"")), Err(ProviderCallError::TokenRefused)),
            (Ok(answer(403, b"")), Err(ProviderCallError::TokenRefused)),
            (
                Ok(answer(400, b"")),
                Err(ProviderCallError::Refused("delivery_refused")),
            ),
            (
                Ok(answer(200, b"not json")),
                Err(ProviderCallError::Refused("no_message_id")),
            ),
            (
                Ok(answer(200, br#"{"message_id":""}"#)),
                Err(ProviderCallError::Refused("no_message_id")),
            ),
            (Err(OutboundError::TimedOut), Err(ProviderCallError::OutcomeUnknown)),
            (Err(OutboundError::Failed), Err(ProviderCallError::OutcomeUnknown)),
            (Err(OutboundError::Unreachable), Err(ProviderCallError::Unavailable)),
            (
                Err(OutboundError::Refused(Refusal::NotHttps)),
                Err(ProviderCallError::Refused("delivery_url_refused")),
            ),
            (
                Err(OutboundError::Redirected),
                Err(ProviderCallError::Refused("delivery_redirected")),
            ),
        ];
        for (sent, expected) in cases {
            let chat = Chat::answering(vec![sent]);
            assert_eq!(
                CustomChannelProvider.post(&chat, &token(), &post("", "hi")).await,
                expected
            );
        }
    }

    #[tokio::test]
    async fn settles_a_lost_post_by_sending_it_again_with_its_send_id() {
        let chat = Chat::answering(vec![
            Err(OutboundError::TimedOut),
            Ok(answer(200, br#"{"message_id":"m-7"}"#)),
        ]);
        let provider = CustomChannelProvider;
        let sent = post("", "Done.");
        assert_eq!(
            provider.post(&chat, &token(), &sent).await,
            Err(ProviderCallError::OutcomeUnknown)
        );
        assert_eq!(
            provider.find_sent(&chat, &token(), &sent, Timestamp::now()).await,
            Ok(Some("m-7".to_owned()))
        );
        let received = chat.received.lock().unwrap();
        let ids: Vec<Value> = received
            .iter()
            .map(|(_, _, body, _)| serde_json::from_slice::<Value>(body).unwrap()["send_id"].clone())
            .collect();
        assert_eq!(
            ids,
            [json!("run_034HXHH2LZFzvoaSAhfGVD"), json!("run_034HXHH2LZFzvoaSAhfGVD")]
        );
    }

    #[tokio::test]
    async fn edits_deletes_and_reacts_with_the_calls_send_id() {
        let chat = Chat::default();
        let provider = CustomChannelProvider;
        provider.edit(&chat, &token(), &MESSAGE, "New text").await.unwrap();
        let (_, _, edit, _) = chat.last();
        assert_eq!(edit["type"], "message.edit");
        assert_eq!(edit["message_id"], "m-9");
        assert_eq!(edit["conversation_id"], "general");
        assert_eq!(edit["text"], "New text");
        assert_eq!(edit["thread_id"], Value::Null);
        assert_eq!(edit["send_id"], "call_034HXHH2LZFzvoaSAhfGVE", "the call's own ID");
        provider.react(&chat, &token(), &MESSAGE, "eyes", false).await.unwrap();
        let (_, _, react, _) = chat.last();
        assert_eq!(
            (react["type"].as_str(), react["emoji"].as_str()),
            (Some("reaction.add"), Some("eyes"))
        );
        // The same reaction again, by another call, is another send.
        let again = MessageRef {
            send_id: "call_034HXHH2LZFzvoaSAhfGVF",
            ..MESSAGE
        };
        provider.react(&chat, &token(), &again, "eyes", true).await.unwrap();
        assert_eq!(chat.last().2["type"], "reaction.remove");
        assert_eq!(chat.last().2["send_id"], "call_034HXHH2LZFzvoaSAhfGVF");
        provider.delete(&chat, &token(), &MESSAGE).await.unwrap();
        let (_, _, delete, _) = chat.last();
        assert_eq!(delete["type"], "message.delete");
        assert!(delete.get("text").is_none());
        // A message gone already is deleted; one to edit or react to isn't there.
        let gone = Chat::answering(vec![Ok(answer(404, b"")), Ok(answer(404, b"")), Ok(answer(404, b""))]);
        assert_eq!(provider.delete(&gone, &token(), &MESSAGE).await, Ok(()));
        assert_eq!(
            provider.edit(&gone, &token(), &MESSAGE, "x").await,
            Err(ProviderCallError::Refused("message_not_found"))
        );
        assert_eq!(
            provider.react(&gone, &token(), &MESSAGE, "x", false).await,
            Err(ProviderCallError::Refused("message_not_found"))
        );
        let long = "x".repeat(MAX_TEXT + 1);
        assert_eq!(
            provider.edit(&chat, &token(), &MESSAGE, &long).await,
            Err(ProviderCallError::Refused("too_long"))
        );
    }

    #[tokio::test]
    async fn refuses_an_unreadable_credential_and_anything_inbound() {
        let chat = Chat::default();
        let provider = CustomChannelProvider;
        for token in ["", "{}", r#"{"delivery_url":"https://x.example"}"#, "not json"] {
            assert_eq!(
                provider.post(&chat, token, &post("", "hi")).await,
                Err(ProviderCallError::Refused("credential_unreadable"))
            );
        }
        assert!(chat.received.lock().unwrap().is_empty());
        let request = InboundRequest {
            timestamp: Some("1"),
            signature: Some("x"),
            body: b"{}",
        };
        assert!(provider.check_timestamp(&request, Timestamp::now()).is_err());
        assert!(provider.verify(&request, b"secret", Timestamp::now()).is_err());
        assert!(provider.read(b"{}", Timestamp::now()).is_err());
        assert_eq!(
            provider.person(&chat, &token(), "u-1").await,
            Err(ProviderCallError::Unsupported)
        );
        assert_eq!(
            provider.open_direct(&chat, &token(), "u-1").await,
            Err(ProviderCallError::Unsupported)
        );
        assert!(!provider.show_working(&chat, &token(), "c", "", true).await);
    }
}
