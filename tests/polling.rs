use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant},
};

use futures_util::StreamExt as _;
use serde_json::{Value, json};
use teloxide::{
    ApiError, Bot, RequestError,
    payloads::GetUpdatesSetters as _,
    requests::{HasPayload as _, Request as _, Requester as _},
    types::{AllowedUpdate, MessageEntityKind, Update, UpdateKind},
    update_listeners::{AsUpdateStream, Polling, UpdateListener},
};
use tg_raw::{
    NoopButtonPolicy, NoopObserver, StyledBot, TgRaw, extract_guest_message,
    extract_stopped_message_generation, parse_update_tolerant, recover_update,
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
    payload: Value,
}

async fn mock_api(responses: Vec<Value>) -> (StyledBot, JoinHandle<Vec<PollRequest>>) {
    mock_http(
        responses
            .into_iter()
            .map(|updates| ("200 OK", json!({"ok": true, "result": updates}).to_string()))
            .collect(),
    )
    .await
}

async fn mock_http(
    responses: Vec<(&'static str, String)>,
) -> (StyledBot, JoinHandle<Vec<PollRequest>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for (status, response_body) in responses {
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
                offset: payload["offset"].as_i64().unwrap_or(0),
                at,
                payload,
            });
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                        response_body.len()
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
    // Deliberately separate the raw client endpoint. Polling must keep using
    // the inner Bot configuration, even when the button client differs.
    let raw = TgRaw::new(client, "http://127.0.0.1:1", TOKEN, Arc::new(NoopObserver));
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
        invalid["update_id"] = json!("private-fixture-do-not-log");
        let good = message(202, json!({"text": "after error"}));
        let (bot, server) = mock_api(vec![
            json!([message(200, json!({"text": "before error"}))]),
            json!([
                message(201, json!({"text":"not partially delivered"})),
                missing,
                good.clone()
            ]),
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
            let Err(error) = stream.next().await.unwrap() else {
                panic!("malformed batch unexpectedly yielded an update");
            };
            assert_redacted(error);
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
async fn polling_preserves_text_entities_and_video_before_deserialization() {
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
        #[cfg(feature = "throttle")]
        let bot = {
            let (bot, worker) = teloxide::adaptors::Throttle::new(bot, Default::default());
            tokio::spawn(worker);
            bot
        };
        let mut polling = Polling::builder(bot)
            .timeout(Duration::from_secs(1))
            .build();
        let stop = polling.stop_token();
        let mut stream = Box::pin(polling.as_stream());
        let entity = stream.next().await.unwrap().unwrap();
        let video = stream.next().await.unwrap().unwrap();
        assert_eq!(entity.id.0, 300);
        assert_eq!(video.id.0, 301);
        let UpdateKind::Message(msg) = entity.kind else {
            panic!("expected text message")
        };
        assert_eq!(msg.text(), Some("test hi"));
        let entities = msg.entities().unwrap();
        assert_eq!(entities.len(), 1);
        assert_eq!(entities[0].kind, MessageEntityKind::Bold);
        let UpdateKind::Message(msg) = video.kind else {
            panic!("expected video message")
        };
        let media = msg
            .video()
            .expect("video must survive polling deserialization");
        assert_eq!(media.file.id.0, "vid123");
        assert!(media.mime_type.is_none());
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

// Top-level Poll entities are sanitized before teloxide deserializes them.
#[tokio::test]
async fn polling_sanitizes_top_level_poll_before_deserialization() {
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
        let UpdateKind::Poll(poll) = update.kind else {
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

fn assert_redacted(error: RequestError) {
    assert!(
        matches!(&error, RequestError::InvalidJson { raw, .. } if raw.as_ref() == "[REDACTED]")
    );
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains("private-fixture-do-not-log"));
    assert!(!shown.contains(TOKEN));
}

#[tokio::test]
async fn request_setters_send_ref_and_typed_api_errors_are_preserved() {
    timeout(DEADLINE, async {
        let (bot, server) = mock_http(vec![
            ("200 OK", json!({"ok": true, "result": [message(0, json!({"text":"zero"}))]}).to_string()),
            ("200 OK", json!({"ok": true, "result": [message(1, json!({"text":"one"}))]}).to_string()),
            ("429 Too Many Requests", json!({"ok": false, "error_code":429, "description":"Too Many Requests: retry after 2", "parameters":{"retry_after":2}}).to_string()),
            ("409 Conflict", json!({"ok":false, "error_code":409, "description":"Conflict: terminated by other getUpdates request; make sure that only one bot instance is running"}).to_string()),
            ("200 OK", "{private-fixture-do-not-log".to_owned()),
            ("200 OK", json!({"ok":true, "result":{"private-fixture-do-not-log": true}}).to_string()),
        ]).await;
        // The StyledBot outgoing request timeout didn't previously affect its
        // native getUpdates; preserve the inner client's timeout contract.
        let bot = bot.with_timeout(Duration::ZERO);
        let mut req = bot.get_updates().offset(-1).limit(2).timeout(60).allowed_updates([AllowedUpdate::Message]);
        let result = req.send_ref().await.unwrap();
        assert_eq!(result[0].id.0, 0);
        req.payload_mut().offset = Some(1);
        let result = req.clone().await.unwrap();
        assert_eq!(result[0].id.0, 1);
        assert!(matches!(req.send_ref().await, Err(RequestError::RetryAfter(seconds)) if seconds.seconds() == 2));
        assert!(matches!(req.send_ref().await, Err(RequestError::Api(ApiError::TerminatedByOtherGetUpdates))));
        assert_redacted(req.send_ref().await.unwrap_err());
        assert_redacted(req.send().await.unwrap_err());
        let requests = server.await.unwrap();
        assert_eq!(requests.iter().map(|r| r.offset).collect::<Vec<_>>(), [-1, 1, 1, 1, 1, 1]);
        for r in requests {
            assert_eq!(r.payload, json!({"offset":r.offset, "limit":2, "timeout":60, "allowed_updates":["message"]}));
        }
    }).await.expect("getUpdates request test did not finish in time");
}

#[tokio::test]
async fn polling_keeps_raw_extensions_and_rejects_offset_overflow() {
    timeout(DEADLINE, async {
        let guest = json!({"update_id": 500, "guest_message": {
            "guest_query_id":"test-query", "text":"guest",
            "entities":[{"type":"future_entity","offset":0,"length":5}]
        }});
        let stopped = json!({"update_id":501,"stopped_message_generation":{
            "chat":{"id":123,"type":"private","first_name":"Test"}, "draft_id":42
        }});
        let overflow = json!({"update_id":i32::MAX, "future_event":{}});
        let negative = json!({"update_id":-1, "future_event":{}});
        let fractional = json!({"update_id":1.5, "future_event":{}});
        let max_safe = unknown((i32::MAX - 1) as u32);
        let (bot, server) = mock_api(vec![
            json!([guest.clone(), stopped.clone()]),
            json!([overflow]),
            json!([negative]),
            json!([fractional]),
            json!([max_safe.clone()]),
            json!([]),
        ])
        .await;
        let mut polling = Polling::builder(bot)
            .timeout(Duration::from_secs(1))
            .backoff_strategy(|_| BACKOFF)
            .build();
        let stop = polling.stop_token();
        let mut stream = Box::pin(polling.as_stream());
        let update = stream.next().await.unwrap().unwrap();
        assert!(matches!(&update.kind, UpdateKind::Error(raw) if raw == &guest));
        assert_eq!(
            extract_guest_message(&update).unwrap().query_text(),
            "guest"
        );
        let update = stream.next().await.unwrap().unwrap();
        assert!(matches!(&update.kind, UpdateKind::Error(raw) if raw == &stopped));
        assert_eq!(
            extract_stopped_message_generation(&update)
                .unwrap()
                .draft_id,
            42
        );
        for _ in 0..3 {
            assert_redacted(stream.next().await.unwrap().unwrap_err());
        }
        let update = stream.next().await.unwrap().unwrap();
        assert_eq!(update.id.0, (i32::MAX - 1) as u32);
        assert!(matches!(update.kind, UpdateKind::Error(raw) if raw == max_safe));
        stop.stop();
        assert!(stream.next().await.is_none());
        let requests = server.await.unwrap();
        assert_eq!(
            requests.iter().map(|r| r.offset).collect::<Vec<_>>(),
            [0, 502, 502, 502, 502, i32::MAX as i64]
        );
    })
    .await
    .expect("extensions/offset test did not finish in time");
}

fn assert_no_token_in_error_chain(error: &RequestError) {
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains(TOKEN), "token leaked in error: {shown}");
    let mut source = std::error::Error::source(error);
    while let Some(err) = source {
        let s = format!("{err} {err:?}");
        assert!(!s.contains(TOKEN), "token leaked in error source: {s}");
        source = err.source();
    }
}

#[tokio::test]
async fn duplicate_update_id_and_proxy_html_fail_redacted_without_advancing_offset() {
    timeout(DEADLINE, async {
        let dup_json =
            r#"{"ok":true,"result":[{"update_id":201,"update_id":900,"future_event":{}}]}"#
                .to_owned();
        let proxy_html =
            "<html><body>502 Bad Gateway private-fixture-do-not-log</body></html>".to_owned();
        let (bot, server) = mock_http(vec![
            ("200 OK", dup_json),
            ("200 OK", proxy_html),
            (
                "200 OK",
                json!({"ok": true, "result": [message(202, json!({"text": "ok"}))]}).to_string(),
            ),
            ("200 OK", json!({"ok": true, "result": []}).to_string()),
        ])
        .await;
        let mut polling = Polling::builder(bot)
            .timeout(Duration::from_secs(1))
            .backoff_strategy(|_| BACKOFF)
            .build();
        let stop = polling.stop_token();
        let mut stream = Box::pin(polling.as_stream());

        let dup_err = stream.next().await.unwrap().unwrap_err();
        assert_redacted(dup_err);
        let html_err = stream.next().await.unwrap().unwrap_err();
        assert_redacted(html_err);

        let update = stream.next().await.unwrap().unwrap();
        assert_eq!(update.id.0, 202);
        assert_text(update, "ok");

        stop.stop();
        assert!(stream.next().await.is_none());
        let requests = server.await.unwrap();
        assert_eq!(
            requests.iter().map(|r| r.offset).collect::<Vec<_>>(),
            [0, 0, 0, 203]
        );
    })
    .await
    .expect("duplicate id / proxy html test did not finish in time");
}

#[tokio::test]
async fn malformed_known_event_and_unrecognized_message_content_preserve_raw_json() {
    timeout(DEADLINE, async {
        let malformed_msg = json!({
            "update_id": 600,
            "message": {
                "message_id": "bad-id",
                "date": 1795500000,
                "chat": {"id": 123, "type": "private", "first_name": "Test"}
            }
        });
        let empty_msg = json!({
            "update_id": 601,
            "message": {
                "message_id": 601,
                "date": 1795500000,
                "chat": {"id": 123, "type": "private", "first_name": "Test"},
                "future_media": {"file_id": "future-1"}
            }
        });
        let neighbor = message(602, json!({"text": "neighbor"}));
        let (bot, server) = mock_api(vec![
            json!([malformed_msg.clone(), empty_msg.clone(), neighbor]),
            json!([]),
        ])
        .await;
        let mut polling = Polling::builder(bot)
            .timeout(Duration::from_secs(1))
            .build();
        let stop = polling.stop_token();
        let mut stream = Box::pin(polling.as_stream());

        let u1 = stream.next().await.unwrap().unwrap();
        assert_eq!(u1.id.0, 600);
        assert!(matches!(u1.kind, UpdateKind::Error(raw) if raw == malformed_msg));

        let u2 = stream.next().await.unwrap().unwrap();
        assert_eq!(u2.id.0, 601);
        assert!(matches!(u2.kind, UpdateKind::Error(raw) if raw == empty_msg));

        let u3 = stream.next().await.unwrap().unwrap();
        assert_eq!(u3.id.0, 602);
        assert_text(u3, "neighbor");

        stop.stop();
        assert!(stream.next().await.is_none());
        let requests = server.await.unwrap();
        assert_eq!(
            requests.iter().map(|r| r.offset).collect::<Vec<_>>(),
            [0, 603]
        );
    })
    .await
    .expect("malformed/empty message test did not finish in time");
}

#[tokio::test]
async fn transport_errors_return_network_error_without_leaking_token() {
    timeout(DEADLINE, async {
        // 1. Connection refused on closed loopback port.
        let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_addr = closed.local_addr().unwrap();
        drop(closed);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let bot = Bot::with_client(TOKEN, client.clone())
            .set_api_url(format!("http://{closed_addr}").parse().unwrap());
        let raw = TgRaw::new(client.clone(), "http://127.0.0.1:1", TOKEN, Arc::new(NoopObserver));
        let styled = StyledBot::new(bot, raw, Arc::new(NoopButtonPolicy));
        let err = styled.get_updates().await.unwrap_err();
        assert!(matches!(err, RequestError::Network(_)), "got {err:?}");
        assert_no_token_in_error_chain(&err);

        // 2. Truncated HTTP body (server declares Content-Length: 500 then closes early).
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf).await;
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 500\r\nConnection: close\r\n\r\n{\"ok\":true")
                .await;
            let _ = stream.shutdown().await;
        });
        let bot = Bot::with_client(TOKEN, client.clone())
            .set_api_url(format!("http://{addr}").parse().unwrap());
        let raw = TgRaw::new(client, "http://127.0.0.1:1", TOKEN, Arc::new(NoopObserver));
        let styled = StyledBot::new(bot, raw, Arc::new(NoopButtonPolicy));
        let err = styled.get_updates().await.unwrap_err();
        assert!(matches!(err, RequestError::Network(_)), "got {err:?}");
        assert_no_token_in_error_chain(&err);
        server.await.unwrap();
    })
    .await
    .expect("transport error redaction test did not finish in time");
}
