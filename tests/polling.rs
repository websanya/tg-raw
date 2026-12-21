use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant},
};

use futures_util::StreamExt as _;
use serde_json::{Value, json};
use teloxide::{
    Bot, RequestError,
    types::{MessageEntityKind, MessageKind, Update, UpdateKind},
    update_listeners::{AsUpdateStream, Polling, UpdateListener},
};
use tg_raw::{
    NoopButtonPolicy, NoopObserver, StyledBot, TgRaw, parse_update_tolerant, recover_update,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
    time::timeout,
};

const DEADLINE: Duration = Duration::from_secs(10);
const BACKOFF: Duration = Duration::from_millis(100);
const TOKEN: &str = "test-only";

struct PollRequest {
    offset: i64,
    at: Instant,
}

async fn mock_api(responses: Vec<Value>) -> (StyledBot, JoinHandle<Vec<PollRequest>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for updates in responses {
            let (mut stream, _) = listener.accept().await.unwrap();
            let at = Instant::now();
            let mut reader = tokio::io::BufReader::new(&mut stream);
            use tokio::io::AsyncBufReadExt as _;
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            assert_eq!(line.trim_end(), "POST /bottest-only/GetUpdates HTTP/1.1");
            let mut length = None;
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((key, value)) = line.split_once(':')
                    && key.eq_ignore_ascii_case("content-length")
                {
                    length = Some(value.trim().parse::<usize>().unwrap());
                }
            }
            let mut body = vec![0; length.expect("JSON content length")];
            reader.read_exact(&mut body).await.unwrap();
            let payload: Value = serde_json::from_slice(&body).unwrap();
            requests.push(PollRequest {
                offset: payload["offset"].as_i64().unwrap(),
                at,
            });
            let body = json!({"ok": true, "result": updates}).to_string();
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            stream.shutdown().await.unwrap();
        }
        requests
    });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let bot = Bot::with_client(TOKEN, client.clone()).set_api_url(url.parse().unwrap());
    let raw = TgRaw::new(client, url, TOKEN, Arc::new(NoopObserver));
    (StyledBot::new(bot, raw, Arc::new(NoopButtonPolicy)), server)
}

fn message(id: u32, content: Value) -> Value {
    let mut msg = json!({
        "message_id": id,
        "date": 1795500000,
        "chat": {"id": 123, "type": "private", "first_name": "Test"}
    });
    msg.as_object_mut()
        .unwrap()
        .extend(content.as_object().unwrap().clone());
    json!({"update_id": id, "message": msg})
}

fn unknown(id: u32) -> Value {
    json!({"update_id": id, "future_event": {"private_fixture": "do-not-log"}})
}

fn text_with_entity(id: u32) -> Value {
    message(
        id,
        json!({
            "text": "test hi",
            "entities": [
                {"offset": 0, "length": 4, "type": "bank_card_number"},
                {"offset": 5, "length": 2, "type": "bold"}
            ]
        }),
    )
}

fn video_without_mime(id: u32) -> Value {
    message(
        id,
        json!({
            "video": {
                "file_id": "vid123", "file_unique_id": "u123",
                "width": 640, "height": 480, "duration": 5
            }
        }),
    )
}

fn assert_text(update: Update, expected: &str) {
    let UpdateKind::Message(msg) = update.kind else {
        panic!("expected message for update {}", update.id.0);
    };
    assert_eq!(msg.text(), Some(expected));
}

#[tokio::test]
async fn polling_delivers_neighbors_and_advances_offset_even_on_replay() {
    timeout(DEADLINE, async {
        let batch = json!([
            message(100, json!({"text": "first"})),
            unknown(101),
            message(102, json!({"text": "last"}))
        ]);
        let (bot, server) = mock_api(vec![
            batch.clone(),
            batch,
            json!([message(103, json!({"text": "next"})), unknown(104)]),
            json!([]),
        ])
        .await;
        let mut polling = Polling::builder(bot)
            .timeout(Duration::from_secs(1))
            .build();
        let stop = polling.stop_token();
        let mut stream = Box::pin(polling.as_stream());
        let mut seen = HashSet::new();
        let mut actions = Vec::new();
        let mut rejected = Vec::new();
        let mut ids = Vec::new();
        for _ in 0..8 {
            let update = recover_update(stream.next().await.unwrap().unwrap());
            ids.push(update.id.0);
            match update.kind {
                UpdateKind::Message(msg) if seen.insert(update.id) => {
                    actions.push(msg.text().unwrap().to_owned());
                }
                UpdateKind::Error(raw) => {
                    assert_eq!(raw["future_event"]["private_fixture"], "do-not-log");
                    rejected.push(format!("unsupported update {}", update.id.0));
                }
                _ => {}
            }
        }
        assert_eq!(ids, [100, 101, 102, 100, 101, 102, 103, 104]);
        assert_eq!(actions, ["first", "last", "next"]);
        assert_eq!(
            rejected,
            [
                "unsupported update 101",
                "unsupported update 101",
                "unsupported update 104"
            ]
        );
        stop.stop();
        assert!(stream.next().await.is_none());
        let requests = server.await.unwrap();
        assert_eq!(
            requests.iter().map(|r| r.offset).collect::<Vec<_>>(),
            [0, 103, 103, 105]
        );
    })
    .await
    .expect("polling did not finish in time");
}

#[tokio::test]
async fn malformed_ids_retry_with_backoff_without_advancing_offset() {
    timeout(DEADLINE, async {
        let mut missing = unknown(201);
        missing.as_object_mut().unwrap().remove("update_id");
        let mut invalid = unknown(201);
        invalid["update_id"] = json!("broken");
        let good = message(202, json!({"text": "after error"}));
        let (bot, server) = mock_api(vec![
            json!([message(200, json!({"text": "before error"}))]),
            json!([missing, good.clone()]),
            json!([invalid, good.clone()]),
            json!([good]),
            json!([]),
        ])
        .await;
        let mut polling = Polling::builder(bot)
            .timeout(Duration::from_secs(1))
            .backoff_strategy(|_| BACKOFF)
            .build();
        let stop = polling.stop_token();
        let mut stream = Box::pin(polling.as_stream());
        let first = stream.next().await.unwrap().unwrap();
        assert_eq!(first.id.0, 200);
        assert_text(first, "before error");
        for _ in 0..2 {
            assert!(matches!(
                stream.next().await.unwrap(),
                Err(RequestError::InvalidJson { .. })
            ));
        }
        let update = stream.next().await.unwrap().unwrap();
        assert_eq!(update.id.0, 202);
        assert_text(update, "after error");
        stop.stop();
        assert!(stream.next().await.is_none());
        let requests = server.await.unwrap();
        assert_eq!(
            requests.iter().map(|r| r.offset).collect::<Vec<_>>(),
            [0, 201, 201, 201, 203]
        );
        for pair in requests[1..4].windows(2) {
            assert!(pair[1].at.duration_since(pair[0].at) >= BACKOFF);
        }
    })
    .await
    .expect("polling did not finish in time");
}

#[tokio::test]
async fn polling_characterizes_teloxide_empty_message_loss() {
    timeout(DEADLINE, async {
        let (bot, server) = mock_api(vec![
            json!([
                text_with_entity(300),
                video_without_mime(301),
                message(302, json!({"text":"tail"}))
            ]),
            json!([]),
        ])
        .await;
        let mut polling = Polling::builder(bot)
            .timeout(Duration::from_secs(1))
            .build();
        let stop = polling.stop_token();
        let mut stream = Box::pin(polling.as_stream());
        let entity = recover_update(stream.next().await.unwrap().unwrap());
        let video = recover_update(stream.next().await.unwrap().unwrap());
        assert_eq!(entity.id.0, 300);
        assert_eq!(video.id.0, 301);
        let UpdateKind::Message(msg) = entity.kind else {
            panic!("expected text message")
        };
        // Teloxide has already discarded the original JSON before recover_update.
        assert!(matches!(msg.kind, MessageKind::Empty {}));
        assert_eq!(msg.text(), None);
        let UpdateKind::Message(msg) = video.kind else {
            panic!("expected video message")
        };
        assert!(matches!(msg.kind, MessageKind::Empty {}));
        assert!(msg.video().is_none());
        assert_text(stream.next().await.unwrap().unwrap(), "tail");
        stop.stop();
        assert!(stream.next().await.is_none());
        let requests = server.await.unwrap();
        assert_eq!(
            requests.iter().map(|r| r.offset).collect::<Vec<_>>(),
            [0, 303]
        );
    })
    .await
    .expect("polling did not finish in time");
}

// A top-level Poll has no MessageKind::Empty fallback: teloxide retains the
// raw update in Error, so recover_update can actually recover its contents.
#[tokio::test]
async fn polling_recovers_top_level_poll_from_raw_error() {
    timeout(DEADLINE, async {
        let poll = json!({
            "update_id": 350,
            "poll": {
                "id": "test-poll",
                "question": "Which?",
                "options": [
                    {"text": "A", "voter_count": 1},
                    {"text": "B", "voter_count": 0}
                ],
                "total_voter_count": 1,
                "is_closed": true,
                "is_anonymous": true,
                "type": "quiz",
                "allows_multiple_answers": false,
                "explanation": "test hi",
                "explanation_entities": [
                    {"offset": 0, "length": 4, "type": "future_entity"},
                    {"offset": 5, "length": 2, "type": "bold"}
                ]
            }
        });
        let webhook = parse_update_tolerant(poll.clone()).unwrap();
        assert_eq!(webhook.id.0, 350);
        let UpdateKind::Poll(raw_webhook_poll) = webhook.kind else {
            panic!("expected poll from raw webhook");
        };
        assert_eq!(raw_webhook_poll.explanation.as_deref(), Some("test hi"));
        let webhook_entities = raw_webhook_poll.explanation_entities.unwrap();
        assert_eq!(webhook_entities.len(), 1);
        assert_eq!(webhook_entities[0].kind, MessageEntityKind::Bold);
        let (bot, server) = mock_api(vec![json!([poll]), json!([])]).await;
        let mut polling = Polling::builder(bot)
            .timeout(Duration::from_secs(1))
            .build();
        let stop = polling.stop_token();
        let mut stream = Box::pin(polling.as_stream());
        let update = stream.next().await.unwrap().unwrap();
        assert_eq!(update.id.0, 350);
        assert!(
            matches!(&update.kind, UpdateKind::Error(raw) if raw["poll"]["question"] == "Which?")
        );
        let recovered = recover_update(update);
        assert_eq!(recovered.id.0, 350);
        let UpdateKind::Poll(poll) = recovered.kind else {
            panic!("expected recovered poll")
        };
        assert_eq!(poll.question, "Which?");
        assert_eq!(poll.explanation.as_deref(), Some("test hi"));
        let entities = poll.explanation_entities.unwrap();
        assert_eq!(entities.len(), 1);
        assert_eq!(entities[0].kind, MessageEntityKind::Bold);
        stop.stop();
        assert!(stream.next().await.is_none());
        let requests = server.await.unwrap();
        assert_eq!(
            requests.iter().map(|r| r.offset).collect::<Vec<_>>(),
            [0, 351]
        );
    })
    .await
    .expect("polling did not finish in time");
}

#[test]
fn raw_webhook_preserves_known_content_and_rejects_bad_ids() {
    let parsed = parse_update_tolerant(text_with_entity(400)).unwrap();
    assert_eq!(parsed.id.0, 400);
    let UpdateKind::Message(msg) = parsed.kind else {
        panic!("expected text message")
    };
    assert_eq!(msg.text(), Some("test hi"));
    assert_eq!(msg.entities().unwrap().len(), 1);
    assert_eq!(msg.entities().unwrap()[0].kind, MessageEntityKind::Bold);
    let parsed = parse_update_tolerant(unknown(401)).unwrap();
    assert_eq!(parsed.id.0, 401);
    assert!(matches!(parsed.kind, UpdateKind::Error(_)));
    let parsed = parse_update_tolerant(video_without_mime(402)).unwrap();
    assert_eq!(parsed.id.0, 402);
    let UpdateKind::Message(msg) = parsed.kind else {
        panic!("expected video message")
    };
    assert_eq!(msg.video().unwrap().file.id.0, "vid123");
    assert!(parse_update_tolerant(json!({"future_event": {}})).is_err());
    assert!(parse_update_tolerant(json!({"update_id": "invalid", "future_event": {}})).is_err());
}
