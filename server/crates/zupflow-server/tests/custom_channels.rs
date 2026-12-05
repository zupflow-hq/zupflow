//! Custom chats end to end: an organization's own chat registered for an
//! agent through the API, told of its messages by the organization's
//! backend with an API key, answered through the agent's thread sessions,
//! and the answers delivered to the chat's own URL, signed with the
//! connection's secret, through the outbound path.

#![allow(clippy::unwrap_used)]

mod common;
#[path = "common/faults.rs"]
mod faults;
#[path = "common/run_setup.rs"]
mod run_setup;

use axum::http::{Method, StatusCode};
use common::{call, code};
use faults::Worker;
use run_setup::{Setup, id, setup};
use serde_json::{Value, json};

const URL: &str = "https://chat.northwind.example/zupflow/deliveries";

/// The setup, its agent's custom chat and a Sandbox key: the connection, its
/// signing secret and the key's secret.
struct Chat {
    setup: Setup,
    connection: String,
    signing_secret: String,
    key: String,
}

async fn chat() -> Chat {
    let setup = setup(&[("Main", "tk_main")]).await;
    setup
        .server
        .providers
        .script(URL, 200, json!({ "message_id": "m-answer", "ignored": "x" }));
    let (status, created) = setup
        .kit
        .send(
            call(
                "alice",
                Method::POST,
                format!("/v1/workspaces/{}/channel-connections", setup.ws),
            )
            .naming(&setup.org)
            .body(json!({
                "provider": "custom",
                "agent_id": setup.agent,
                "delivery_url": URL,
                "team": { "id": "nw-chat", "name": "Northwind chat" },
                "identity": { "external_id": "u-helper", "handle": "helper" },
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let (status, key) = setup
        .kit
        .send(
            call(
                "alice",
                Method::POST,
                format!("/v1/organizations/{}/api-keys", setup.org),
            )
            .body(json!({ "name": "Chat backend", "environment": "sandbox" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{key}");
    Chat {
        connection: id(&created["data"]["connection"]).to_owned(),
        signing_secret: created["data"]["signing_secret"].as_str().unwrap().to_owned(),
        key: key["data"]["secret"].as_str().unwrap().to_owned(),
        setup,
    }
}

impl Chat {
    /// Tells the connection of an event, with the key: the status and answer.
    async fn tell(&self, event: Value) -> (StatusCode, Value) {
        self.setup
            .kit
            .send(
                call(
                    &self.key,
                    Method::POST,
                    format!(
                        "/v1/workspaces/{}/channel-connections/{}/events",
                        self.setup.ws, self.connection
                    ),
                )
                .body(event),
            )
            .await
    }

    /// The inbound jobs, the runs and the replies, worked as far as they go.
    async fn work(&self) {
        let state = self.setup.kit.state(Worker::A);
        while zupflow_server::channel_inbound::work_once(&state).await {}
        self.setup.kit.drain(Worker::A).await;
        while zupflow_server::channel_reply::work_once(&state).await {}
    }

    async fn runs(&self) -> Vec<Value> {
        let (status, body) = self
            .setup
            .kit
            .send(
                call(
                    "alice",
                    Method::GET,
                    format!(
                        "/v1/workspaces/{}/runs?agent_id={}&limit=100",
                        self.setup.ws, self.setup.agent
                    ),
                )
                .naming(&self.setup.org),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let mut runs: Vec<Value> = body["data"].as_array().unwrap().clone();
        runs.sort_by(|a, b| a["created_at"].as_str().cmp(&b["created_at"].as_str()));
        runs
    }

    /// What the chat received at its URL, each body with its signature checked.
    fn deliveries(&self) -> Vec<Value> {
        self.setup
            .server
            .providers
            .requests_to(URL)
            .iter()
            .map(|request| {
                let header = request.header("Zupflow-Signature").expect("signed");
                let t: i64 = header
                    .strip_prefix("t=")
                    .and_then(|rest| rest.split(',').next())
                    .and_then(|t| t.parse().ok())
                    .expect("a timestamp");
                assert_eq!(
                    header,
                    zupflow_core::webhooks::signature(self.signing_secret.as_bytes(), t, &request.body),
                    "signed with the connection's secret, over the raw body"
                );
                assert_eq!(request.header("Content-Type"), Some("application/json"));
                serde_json::from_slice(&request.body).unwrap()
            })
            .collect()
    }
}

fn message(id: &str, conversation: Value, text: &str, mentions_agent: bool) -> Value {
    json!({
        "type": "message.created",
        "event_id": format!("ev-{id}"),
        "conversation": conversation,
        "message": { "id": id, "text": text, "sent_at": "2026-10-20T10:00:00Z" },
        "sender": { "id": "u-ana", "name": "Ana Souza", "handle": "ana" },
        "mentions_agent": mentions_agent,
    })
}

#[tokio::test]
async fn answers_every_dm_and_delivers_the_answer_signed() {
    let chat = chat().await;
    let dm = json!({ "id": "dm-ana", "kind": "dm" });
    let (status, answer) = chat.tell(message("d-1", dm.clone(), "hello there", false)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
    assert_eq!(
        (&answer["data"]["recorded"], &answer["data"]["duplicate"]),
        (&json!(true), &json!(false))
    );
    // The answer names the message: what the run that takes it in is found by.
    let heard = answer["data"]["message_id"]
        .as_str()
        .expect("the message's ID")
        .to_owned();
    assert!(heard.starts_with("chmsg_"), "{heard}");
    let found = |message_id: String, ws: String| {
        let setup = &chat.setup;
        async move {
            let (status, body) = setup
                .kit
                .send(
                    call(
                        "alice",
                        Method::GET,
                        format!("/v1/workspaces/{ws}/runs?channel_message_id={message_id}"),
                    )
                    .naming(&setup.org),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["data"].as_array().unwrap().clone()
        }
    };
    // Heard, and not yet taken in by any run.
    assert!(found(heard.clone(), chat.setup.ws.clone()).await.is_empty());
    // Told again, by the same event or another, it is the same message.
    for again in [
        message("d-1", dm.clone(), "hello there", false),
        json!({
            "type": "message.created",
            "event_id": "ev-d-1-again",
            "conversation": dm.clone(),
            "message": { "id": "d-1", "text": "hello there", "sent_at": "2026-10-20T10:00:00Z" },
            "sender": { "id": "u-ana", "name": "Ana Souza", "handle": "ana" },
            "mentions_agent": false,
        }),
    ] {
        let (status, answer) = chat.tell(again).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
        assert_eq!(
            answer["data"],
            json!({ "recorded": false, "duplicate": true, "message_id": heard })
        );
    }
    chat.work().await;
    let runs = chat.runs().await;
    assert_eq!(runs.len(), 1, "{runs:?}");
    let run = &runs[0];
    // The run names the message as the one that started it, and the message finds the run.
    assert_eq!(
        run["channel"]["messages"],
        json!([{ "message_id": heard, "outcome": "started" }])
    );
    assert_eq!(run["channel"]["origin_message_id"], heard.as_str());
    let taken = found(heard.clone(), chat.setup.ws.clone()).await;
    assert_eq!(taken.len(), 1, "{taken:?}");
    assert_eq!(taken[0]["id"], run["id"]);
    // From another workspace of the organization, the message finds nothing;
    // nor does an ID that isn't a message's.
    let elsewhere = id(&chat
        .setup
        .server
        .workspace("alice", &chat.setup.org, "elsewhere", "sandbox")
        .await)
    .to_owned();
    assert!(found(heard.clone(), elsewhere).await.is_empty());
    assert!(
        found("not-a-message".to_owned(), chat.setup.ws.clone())
            .await
            .is_empty()
    );
    assert!(found(id(run).to_owned(), chat.setup.ws.clone()).await.is_empty());
    assert_eq!(run["status"], "completed", "{run}");
    assert_eq!(run["trigger"], "channel");
    assert_eq!(run["channel"]["reason"], "direct_message");
    assert_eq!(run["channel"]["thread_key"], "");
    assert_eq!(run["input"], "[Ana Souza] hello there");
    let output = run["output"].as_str().unwrap().to_owned();
    assert_eq!(
        chat.deliveries(),
        [json!({
            "type": "message.post",
            "conversation_id": "dm-ana",
            "thread_id": null,
            "text": output,
            "send_id": id(run),
        })]
    );

    // A second DM, without a mention, continues the same session.
    chat.setup
        .server
        .providers
        .script(URL, 200, json!({ "message_id": "m-answer-2" }));
    chat.tell(message("d-2", dm, "and the deploy?", false)).await;
    chat.work().await;
    let runs = chat.runs().await;
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[1]["session_id"], runs[0]["session_id"]);
    assert_eq!(chat.deliveries().len(), 2);

    // The answers are kept as the connection's own messages, by the chat's IDs.
    let (status, conversations) = chat
        .setup
        .kit
        .send(
            call(
                "alice",
                Method::GET,
                format!(
                    "/v1/workspaces/{}/channel-connections/{}/conversations",
                    chat.setup.ws, chat.connection
                ),
            )
            .naming(&chat.setup.org),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{conversations}");
    let conversation = id(&conversations["data"][0]).to_owned();
    let (_, messages) = chat
        .setup
        .kit
        .send(
            call(
                "alice",
                Method::GET,
                format!(
                    "/v1/workspaces/{}/channel-connections/{}/conversations/{conversation}/messages",
                    chat.setup.ws, chat.connection
                ),
            )
            .naming(&chat.setup.org),
        )
        .await;
    let mut outbound: Vec<(&str, &str)> = messages["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["direction"] == "outbound")
        .map(|message| {
            (
                message["external_id"].as_str().unwrap(),
                message["run_id"].as_str().unwrap(),
            )
        })
        .collect();
    outbound.sort_unstable();
    assert_eq!(outbound, [("m-answer", id(&runs[0])), ("m-answer-2", id(&runs[1]))]);
}

#[tokio::test]
async fn starts_a_chats_run_with_its_agents_limits_as_they_are_then() {
    let chat = chat().await;
    let limit = |limits: Value| {
        let setup = &chat.setup;
        async move {
            let (status, body) = setup
                .kit
                .send(
                    call(
                        "alice",
                        Method::PATCH,
                        format!("/v1/workspaces/{}/agents/{}", setup.ws, setup.agent),
                    )
                    .naming(&setup.org)
                    .body(json!({ "limits": limits })),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    };
    let dm = json!({ "id": "dm-ana", "kind": "dm" });
    limit(json!({ "max_turns": 7, "max_output_tokens": 50_000, "on_limit": "wrap_up" })).await;
    chat.tell(message("d-1", dm.clone(), "hello there", false)).await;
    chat.work().await;
    // Loosened before the next message: the first run keeps what it
    // started with, and the next one takes the agent's as they are now.
    limit(json!({ "max_turns": 9 })).await;
    chat.setup
        .server
        .providers
        .script(URL, 200, json!({ "message_id": "m-answer-2" }));
    chat.tell(message("d-2", dm, "and the deploy?", false)).await;
    chat.work().await;
    let runs = chat.runs().await;
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(
        runs[0]["limits"],
        json!({
            "max_turns": 7,
            "max_output_tokens": 50_000,
            "max_uncached_input_tokens": null,
            "max_cache_read_input_tokens": null,
            "on_limit": "wrap_up",
        })
    );
    assert_eq!(
        runs[1]["limits"],
        json!({
            "max_turns": 9,
            "max_output_tokens": null,
            "max_uncached_input_tokens": null,
            "max_cache_read_input_tokens": null,
            "on_limit": null,
        })
    );
    assert_eq!(
        runs[1]["session_id"], runs[0]["session_id"],
        "limits start no new session"
    );
}

#[tokio::test]
async fn answers_a_mention_in_a_channel_in_its_thread_and_ignores_the_rest() {
    let chat = chat().await;
    let general = json!({ "id": "general", "kind": "channel", "name": "general" });
    chat.tell(message("c-1", general.clone(), "morning all", false)).await;
    chat.work().await;
    assert!(chat.runs().await.is_empty(), "a message to nobody wakes no one");
    assert!(chat.deliveries().is_empty());

    chat.tell(message("c-2", general, "@helper is the build green?", true))
        .await;
    chat.work().await;
    let runs = chat.runs().await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["channel"]["reason"], "mentioned");
    assert_eq!(runs[0]["channel"]["thread_key"], "c-2");
    let deliveries = chat.deliveries();
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0]["conversation_id"], "general");
    assert_eq!(deliveries[0]["thread_id"], "c-2", "answered in the message's thread");
}

#[tokio::test]
async fn hears_each_message_once_and_only_from_the_backends_key() {
    let chat = chat().await;
    let dm = json!({ "id": "dm-ana", "kind": "dm" });
    let event = message("d-1", dm, "hello there", false);
    let first = chat.tell(event.clone()).await.1;
    assert_eq!(first["data"]["duplicate"], false);
    let mut again = event.clone();
    again["event_id"] = json!("ev-retried");
    let (status, answer) = chat.tell(again).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(
        answer["data"],
        json!({ "recorded": false, "duplicate": true, "message_id": first["data"]["message_id"] })
    );
    chat.work().await;
    assert_eq!(chat.runs().await.len(), 1, "answered once");

    // The Console observes: it can't tell a connection anything.
    let (status, refused) = chat
        .setup
        .kit
        .send(
            call(
                "alice",
                Method::POST,
                format!(
                    "/v1/workspaces/{}/channel-connections/{}/events",
                    chat.setup.ws, chat.connection
                ),
            )
            .naming(&chat.setup.org)
            .body(event),
        )
        .await;
    assert_eq!((status, code(&refused)), (StatusCode::FORBIDDEN, "api_key_required"));

    // A body that isn't an event, field by field.
    let (status, invalid) = chat
        .tell(json!({ "type": "message.created", "event_id": "ev-x", "mentions_agent": "yes" }))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    for field in ["conversation", "message", "sender", "mentions_agent"] {
        assert!(invalid["error"]["fields"][field].is_string(), "{field}: {invalid}");
    }
    let (status, _) = chat
        .tell(json!({
            "type": "message.created",
            "event_id": "ev-y",
            "conversation": { "id": "dm-ana", "kind": "dm" },
            "message": { "id": "d-9", "text": "hi", "sent_at": "yesterday" },
            "sender": { "id": "u-ana", "name": "Ana" },
            "mentions_agent": false,
        }))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn keeps_the_secret_write_only_and_delivers_only_to_public_https() {
    let setup = setup(&[("Main", "tk_main")]).await;
    let register = |url: &'static str| {
        call(
            "alice",
            Method::POST,
            format!("/v1/workspaces/{}/channel-connections", setup.ws),
        )
        .naming(&setup.org)
        .body(json!({
            "provider": "custom",
            "agent_id": setup.agent,
            "delivery_url": url,
            "team": { "id": "nw-chat" },
            "identity": { "external_id": "u-helper", "handle": "helper" },
        }))
    };
    for (url, expected) in [
        ("http://chat.northwind.example/in", "insecure_url"),
        ("http://127.0.0.1:8787/in", "insecure_url"),
        ("https://chat.northwind.example/in#frag", "insecure_url"),
        ("https://10.0.0.1/in", "destination_not_allowed"),
        ("https://localhost/in", "destination_not_allowed"),
    ] {
        let (status, refused) = setup.kit.send(register(url)).await;
        assert_eq!(
            (status, code(&refused)),
            (StatusCode::UNPROCESSABLE_ENTITY, expected),
            "{url}"
        );
    }
    let (status, created) = setup.kit.send(register(URL)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let secret = created["data"]["signing_secret"].as_str().unwrap().to_owned();
    assert!(secret.starts_with("chsec_test_"));
    let connection = id(&created["data"]["connection"]).to_owned();
    let (_, read) = setup
        .kit
        .send(
            call(
                "alice",
                Method::GET,
                format!("/v1/workspaces/{}/channel-connections/{connection}", setup.ws),
            )
            .naming(&setup.org),
        )
        .await;
    assert_eq!(read["data"]["delivery_url"], URL);
    assert_eq!(read["data"]["provider"], "custom");
    let (_, audit) = setup
        .kit
        .send(call(
            "alice",
            Method::GET,
            format!("/v1/organizations/{}/audit-events", setup.org),
        ))
        .await;
    let shown = format!("{read}{audit}");
    assert!(!shown.contains(&secret), "the secret is shown once");
    assert!(
        audit["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["action"] == "channel_connection.connected")
    );
    // Removed, it isn't told anything any more, and its secret isn't kept.
    let (status, _) = setup
        .kit
        .send(
            call(
                "alice",
                Method::DELETE,
                format!("/v1/workspaces/{}/channel-connections/{connection}", setup.ws),
            )
            .naming(&setup.org),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(
        setup.server.providers.requests_to(URL).is_empty(),
        "nothing is revoked at a custom chat"
    );
}
