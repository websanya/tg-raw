//! Thin raw client for Telegram Bot API 9.2-10.5 features that `teloxide 0.17.0`
//! does not cover yet (ephemeral messages, styled inline buttons, member tags).
//!
//! Reusable across Rust bots (`slovobot-pro`, `dndbot`): zero dependencies on DB,
//! `AppState`, or user-facing strings.

#![forbid(unsafe_code)]

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use reqwest::redirect::Policy;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use teloxide::types::{ChatId, InlineKeyboardButton, InlineKeyboardMarkup, Seconds};
use teloxide::{ApiError, RequestError};

/// Builds the shared `reqwest::ClientBuilder` for Telegram Bot API calls:
/// redirects disabled (bot tokens in URLs are never forwarded), TCP nodelay,
/// bounded connection pool, HTTP/2 keep-alive pings, and an optional proxy.
pub fn telegram_http_client_builder(
    proxy_url: Option<&str>,
) -> anyhow::Result<reqwest::ClientBuilder> {
    let mut builder = teloxide::net::default_reqwest_settings()
        .redirect(Policy::none())
        .tcp_nodelay(true)
        .connect_timeout(Duration::from_secs(5))
        .pool_idle_timeout(Duration::from_secs(60))
        .pool_max_idle_per_host(8)
        .http2_keep_alive_interval(Some(Duration::from_secs(30)))
        .http2_keep_alive_while_idle(true);

    if let Some(proxy_url) = proxy_url {
        builder = builder.proxy(reqwest::Proxy::all(proxy_url).context("invalid proxy URL")?);
    }

    Ok(builder)
}

/// Ready-to-use HTTP client for Telegram Bot API calls.
pub fn build_telegram_http_client(proxy_url: Option<&str>) -> anyhow::Result<reqwest::Client> {
    telegram_http_client_builder(proxy_url)?
        .build()
        .context("failed to build Telegram HTTP client")
}

/// Bot API token wrapper that never leaks through `Debug` or `Display`.
#[derive(Clone)]
pub struct RedactedToken(Arc<str>);

impl fmt::Debug for RedactedToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for RedactedToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl RedactedToken {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Hook for metrics/logging observers that want to record every failed raw Bot API call.
pub trait RawObserver: Send + Sync {
    fn on_error(&self, method: &str, err: &RequestError);
}

/// Default no-op observer (for tests or bots without custom metrics).
#[derive(Debug, Default)]
pub struct NoopObserver;

impl RawObserver for NoopObserver {
    fn on_error(&self, _method: &str, _err: &RequestError) {}
}

#[cfg(all(feature = "local-api", unix))]
mod local_files;
#[cfg(all(feature = "local-api", unix))]
pub use local_files::LocalFileMapping;

pub mod adaptor;
pub mod buttons;
pub mod errors;
pub mod payloads;
pub mod requests;
pub mod types;

pub use adaptor::{ButtonPolicy, NoopButtonPolicy, StyledBot, StyledRequest};
pub use buttons::{
    ButtonAppearance, ButtonRole, ButtonStyle, ButtonStylePreset, ButtonTheme, DecorateOptions,
    DisabledButton, decorate_inline_keyboard, decorate_inline_keyboard_value,
    decorate_inline_query_result_value, decorate_reply_keyboard_value, strip_leading_emoji,
};
pub use errors::RawTelegramError;
pub use payloads::{
    AnswerGuestQuery, AnswerGuestQuerySetters, DeleteEphemeralMessage,
    DeleteEphemeralMessageSetters, EditEphemeralMessageCaption, EditEphemeralMessageCaptionSetters,
    EditEphemeralMessageReplyMarkup, EditEphemeralMessageReplyMarkupSetters,
    EditEphemeralMessageText, EditEphemeralMessageTextSetters, GetChatMemberExt,
    GetChatMemberExtSetters, GetMeFullInfo, GetMeFullInfoSetters, SendEphemeralMessage,
    SendEphemeralMessageSetters, SendMessageDraft, SendMessageDraftSetters, SendPollExt,
    SendPollExtSetters, SetChatMemberTag, SetChatMemberTagSetters, SetMyCommandsExt,
    SetMyCommandsExtSetters, SetMySettings, SetMySettingsSetters,
};
#[cfg(feature = "rich")]
pub use payloads::{
    EditRichMessageText, EditRichMessageTextSetters, SendRichMessage, SendRichMessageSetters,
};
pub use requests::{BotApi10Ext, RawRequest};
pub use types::{
    BotCommandExt, BotFullInfo, ChatMemberExt, ChatMemberTagInfo, DraftId, EphemeralMessageId,
    EphemeralMessageParameters, GuestMessage, InputPollOptionExt, MessageGenerationStopped,
    SentEphemeralMessage, SentGuestMessage, extract_guest_message,
    extract_guest_message_from_value, extract_stopped_message_generation,
    extract_stopped_message_generation_from_value,
};
#[cfg(feature = "rich")]
pub use types::{
    InputRichBlock, InputRichMessage, RichBlockTableCell, RichMessageButton, RichText,
    RichTextNode, TableAlign, TableColumn, TableSpec, TableValign,
};

/// Serializes a `teloxide` [`InlineKeyboardMarkup`] to JSON and attaches `"style"`
/// to every button for which `rule` returns `Some(ButtonStyle)`.
pub fn style_keyboard(
    kb: &InlineKeyboardMarkup,
    rule: impl Fn(&InlineKeyboardButton) -> Option<ButtonStyle>,
) -> Value {
    decorate_inline_keyboard(kb, DecorateOptions::default(), |button| {
        ButtonAppearance::default().with_style(rule(button))
    })
}

#[derive(Debug, Deserialize)]
struct RawTelegramEnvelope<R> {
    ok: bool,
    result: Option<R>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    parameters: Option<RawTelegramErrorParameters>,
}

#[derive(Debug, Deserialize)]
struct RawTelegramErrorParameters {
    #[serde(default)]
    retry_after: Option<u32>,
    #[serde(default)]
    migrate_to_chat_id: Option<i64>,
}

fn body_snippet(bytes: &[u8]) -> Box<str> {
    let end = bytes.len().min(256);
    String::from_utf8_lossy(&bytes[..end])
        .into_owned()
        .into_boxed_str()
}

/// Thin raw Bot API client sharing the bot's HTTP/2 + proxy pool.
#[derive(Clone)]
pub struct TgRaw {
    http: reqwest::Client,
    api_base: Arc<str>,
    token: RedactedToken,
    obs: Arc<dyn RawObserver>,
}

impl fmt::Debug for TgRaw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TgRaw")
            .field("api_base", &self.api_base)
            .field("token", &self.token)
            .finish()
    }
}

impl TgRaw {
    pub fn new(
        http: reqwest::Client,
        api_base: impl Into<String>,
        token: impl Into<String>,
        obs: Arc<dyn RawObserver>,
    ) -> Self {
        let base = api_base.into();
        let trimmed = base.trim_end_matches('/');
        Self {
            http,
            api_base: Arc::from(trimmed),
            token: RedactedToken(Arc::from(token.into())),
            obs,
        }
    }

    pub(crate) fn notify_observer(&self, method: &str, err: &RequestError) {
        self.obs.on_error(method, err);
    }

    fn make_error(
        &self,
        method: &str,
        http_status: Option<u16>,
        request_error: RequestError,
        observe: bool,
    ) -> RawTelegramError {
        if observe {
            self.obs.on_error(method, &request_error);
        }
        RawTelegramError {
            http_status,
            request_error,
        }
    }

    /// Calls `<api_base>/bot<token>/<method>` with JSON body and per-request timeout.
    ///
    /// - Transport errors -> `RequestError::Network` (URL stripped via `without_url()`).
    /// - Non-JSON responses -> `RequestError::InvalidJson` (<=256-byte snippet, no URL).
    /// - HTTP 429 / `parameters.retry_after` -> `RequestError::RetryAfter` (defaults to 5s).
    /// - `parameters.migrate_to_chat_id` -> `RequestError::MigrateToChatId`.
    /// - Other failures -> `RequestError::Api(ApiError::Unknown(description))`.
    pub async fn call<P, R>(
        &self,
        method: &str,
        payload: &P,
        timeout: Duration,
    ) -> Result<R, RawTelegramError>
    where
        P: Serialize,
        R: DeserializeOwned,
    {
        self.call_inner(method, payload, timeout, true).await
    }

    /// Same as [`Self::call`], but does NOT notify [`RawObserver`]. Used by [`StyledBot`]
    /// so callers that already record `RequestError` into metrics do not double-count.
    pub async fn call_unobserved<P, R>(
        &self,
        method: &str,
        payload: &P,
        timeout: Duration,
    ) -> Result<R, RawTelegramError>
    where
        P: Serialize,
        R: DeserializeOwned,
    {
        self.call_inner(method, payload, timeout, false).await
    }

    async fn call_inner<P, R>(
        &self,
        method: &str,
        payload: &P,
        timeout: Duration,
        observe: bool,
    ) -> Result<R, RawTelegramError>
    where
        P: Serialize,
        R: DeserializeOwned,
    {
        let url = format!("{}/bot{}/{method}", self.api_base, self.token.as_str());
        let resp = match self
            .http
            .post(&url)
            .timeout(timeout)
            .json(payload)
            .send()
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                return Err(self.make_error(
                    method,
                    None,
                    RequestError::Network(Arc::new(err.without_url())),
                    observe,
                ));
            }
        };

        let status = resp.status();
        let http_status = status.as_u16();
        let raw_bytes = match resp.bytes().await {
            Ok(bytes) => bytes,
            Err(err) => {
                return Err(self.make_error(
                    method,
                    Some(http_status),
                    RequestError::Network(Arc::new(err.without_url())),
                    observe,
                ));
            }
        };

        let body = match serde_json::from_slice::<RawTelegramEnvelope<R>>(&raw_bytes) {
            Ok(body) => body,
            Err(source) => {
                return Err(self.make_error(
                    method,
                    Some(http_status),
                    RequestError::InvalidJson {
                        source: Arc::new(source),
                        raw: body_snippet(&raw_bytes),
                    },
                    observe,
                ));
            }
        };

        if body.ok && status.is_success() {
            if let Some(result) = body.result {
                return Ok(result);
            }
            let desc = body
                .description
                .unwrap_or_else(|| "Telegram returned ok=true without a result".to_owned());
            return Err(self.make_error(
                method,
                Some(http_status),
                RequestError::Api(ApiError::Unknown(desc)),
                observe,
            ));
        }

        let retry_after = body.parameters.as_ref().and_then(|p| p.retry_after);
        let request_error = if retry_after.is_some() || http_status == 429 {
            RequestError::RetryAfter(Seconds::from_seconds(retry_after.unwrap_or(5)))
        } else if let Some(chat_id) = body.parameters.as_ref().and_then(|p| p.migrate_to_chat_id) {
            RequestError::MigrateToChatId(ChatId(chat_id))
        } else {
            let desc = body.description.unwrap_or_else(|| {
                format!("Telegram API rejected the request (HTTP {http_status})")
            });
            let api_err = serde_json::from_value::<ApiError>(Value::String(desc.clone()))
                .unwrap_or(ApiError::Unknown(desc));
            RequestError::Api(api_err)
        };

        Err(self.make_error(method, Some(http_status), request_error, observe))
    }
}

const KNOWN_TELOXIDE_017_ENTITY_TYPES: &[&str] = &[
    "mention",
    "hashtag",
    "cashtag",
    "bot_command",
    "url",
    "email",
    "phone_number",
    "bold",
    "italic",
    "underline",
    "strikethrough",
    "spoiler",
    "blockquote",
    "expandable_blockquote",
    "code",
    "pre",
    "text_link",
    "text_mention",
    "custom_emoji",
];

/// Recursively sanitizes raw Telegram update JSON so `teloxide 0.17.0` does not drop
/// entire updates when Telegram sends newer Bot API 9.2+ entities (`bank_card_number`,
/// `ton_address`, `date_time`) or omits optional `mime_type` on media objects (#1490).
pub fn sanitize_update_json(val: &mut Value) {
    sanitize_update_json_inner(val, 0);
}

fn sanitize_update_json_inner(val: &mut Value, depth: usize) {
    if depth >= 32 {
        return;
    }
    match val {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if matches!(
                    k.as_str(),
                    "entities"
                        | "caption_entities"
                        | "question_entities"
                        | "explanation_entities"
                        | "text_entities"
                ) && let Value::Array(items) = v
                {
                    items.retain(|item| {
                        item.get("type")
                            .and_then(Value::as_str)
                            .is_some_and(|t| KNOWN_TELOXIDE_017_ENTITY_TYPES.contains(&t))
                    });
                }
                if matches!(k.as_str(), "video" | "animation" | "audio" | "voice")
                    && let Value::Object(media) = v
                    && !media.contains_key("mime_type")
                {
                    media.insert("mime_type".to_owned(), Value::Null);
                }
                sanitize_update_json_inner(v, depth + 1);
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                sanitize_update_json_inner(item, depth + 1);
            }
        }
        _ => {}
    }
}

fn deserialize_update_value(val: &Value) -> Result<teloxide::types::Update, serde_json::Error> {
    let bytes = serde_json::to_vec(val)?;
    serde_json::from_slice(&bytes)
}

/// Parses a raw Telegram webhook JSON payload into [`teloxide::types::Update`],
/// sanitizing unknown Bot API 9.2+ entities and omitted optional `mime_type` fields
/// before teloxide deserializes them. Other unsupported fields can still produce
/// `UpdateKind::Error` or `MessageKind::Empty`.
pub fn parse_update_tolerant(mut raw: Value) -> Result<teloxide::types::Update, serde_json::Error> {
    sanitize_update_json(&mut raw);
    deserialize_update_value(&raw)
}

/// Attempts to recover a `teloxide 0.17` [`teloxide::types::Update`] that fell into
/// [`teloxide::types::UpdateKind::Error`] during polling due to newer Bot API 9.2+ fields.
/// Teloxide does not retain the raw payload when a message becomes
/// `MessageKind::Empty`; this function cannot recover that content.
pub fn recover_update(update: teloxide::types::Update) -> teloxide::types::Update {
    let teloxide::types::UpdateKind::Error(raw) = update.kind else {
        return update;
    };
    if !raw.is_object() || raw.as_object().is_none_or(|m| m.is_empty()) {
        return teloxide::types::Update {
            id: update.id,
            kind: teloxide::types::UpdateKind::Error(raw),
        };
    }
    let mut sanitized = raw.clone();
    if let Some(obj) = sanitized.as_object_mut() {
        obj.entry("update_id").or_insert_with(|| json!(update.id.0));
    }
    sanitize_update_json(&mut sanitized);
    match deserialize_update_value(&sanitized) {
        Ok(recovered) if !matches!(recovered.kind, teloxide::types::UpdateKind::Error(_)) => {
            recovered
        }
        _ => teloxide::types::Update {
            id: update.id,
            kind: teloxide::types::UpdateKind::Error(raw),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const TOKEN: &str = "123456789:AAH-test-token-SECRET";

    #[derive(Default)]
    struct RecordingObserver {
        hits: AtomicUsize,
        last_method: Mutex<Option<String>>,
    }

    impl RawObserver for RecordingObserver {
        fn on_error(&self, method: &str, _err: &RequestError) {
            self.hits.fetch_add(1, Ordering::SeqCst);
            *self.last_method.lock().unwrap() = Some(method.to_owned());
        }
    }

    fn http_response(status_line: &str, extra_headers: &str, body: &str) -> String {
        format!(
            "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra_headers}\r\n{body}",
            body.len()
        )
    }

    async fn spawn_mock_server(response: String) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_bg = Arc::clone(&hits);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                hits_bg.fetch_add(1, Ordering::SeqCst);
                let mut req_buf = Vec::with_capacity(1024);
                let mut tmp = [0u8; 1024];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    match stream.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            req_buf.extend_from_slice(&tmp[..n]);
                            if header_end.is_none()
                                && let Some(pos) = req_buf.windows(4).position(|w| w == b"\r\n\r\n")
                            {
                                header_end = Some(pos + 4);
                                let headers = String::from_utf8_lossy(&req_buf[..pos]);
                                for line in headers.lines() {
                                    if let Some((k, v)) = line.split_once(':')
                                        && k.trim().eq_ignore_ascii_case("content-length")
                                    {
                                        content_len = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                            if let Some(end) = header_end
                                && req_buf.len() >= end + content_len
                            {
                                break;
                            }
                        }
                    }
                }
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        (format!("http://{addr}"), hits)
    }

    fn test_http_client() -> reqwest::Client {
        telegram_http_client_builder(None)
            .unwrap()
            .no_proxy()
            .build()
            .unwrap()
    }

    #[tokio::test]
    async fn retry_after_429_is_retryable_observed_and_redacted() {
        let body = r#"{"ok":false,"error_code":429,"description":"Too Many Requests: retry after 12","parameters":{"retry_after":12}}"#;
        let (base_url, _hits) =
            spawn_mock_server(http_response("HTTP/1.1 429 Too Many Requests", "", body)).await;
        let observer = Arc::new(RecordingObserver::default());
        let tg = TgRaw::new(test_http_client(), base_url, TOKEN, observer.clone());

        let err = tg
            .call::<_, Value>(
                "sendMessage",
                &json!({ "chat_id": -1001, "text": "hi" }),
                Duration::from_secs(2),
            )
            .await
            .expect_err("expected 429 error");

        assert_eq!(err.http_status, Some(429));
        assert!(matches!(
            err.request_error,
            RequestError::RetryAfter(secs) if secs.seconds() == 12
        ));
        assert!(err.is_retryable());
        assert_eq!(observer.hits.load(Ordering::SeqCst), 1);
        assert_eq!(
            observer.last_method.lock().unwrap().as_deref(),
            Some("sendMessage")
        );
        let shown = format!("{err} {err:?}");
        assert!(!shown.contains(TOKEN), "token leaked: {shown}");
    }

    #[tokio::test]
    async fn redirect_is_not_followed_and_maps_to_non_retryable_invalid_json() {
        let resp = http_response(
            "HTTP/1.1 302 Found",
            "Location: /leaked\r\n",
            "Redirecting to /leaked",
        );
        let (base_url, hits) = spawn_mock_server(resp).await;
        let tg = TgRaw::new(test_http_client(), base_url, TOKEN, Arc::new(NoopObserver));

        let err = tg
            .call::<_, Value>(
                "sendMessage",
                &json!({ "chat_id": -1001, "text": "hi" }),
                Duration::from_secs(2),
            )
            .await
            .expect_err("302 must fail without following redirect");

        assert_eq!(err.http_status, Some(302));
        assert!(matches!(
            err.request_error,
            RequestError::InvalidJson { .. }
        ));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(!err.is_retryable());
        let shown = format!("{err} {err:?}");
        assert!(!shown.contains(TOKEN), "token leaked: {shown}");
    }

    #[tokio::test]
    async fn connection_refused_maps_to_network_error_and_redacts_token() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_addr = listener.local_addr().unwrap();
        drop(listener);
        let tg = TgRaw::new(
            test_http_client(),
            format!("http://{closed_addr}"),
            TOKEN,
            Arc::new(NoopObserver),
        );

        let err = tg
            .call::<_, Value>("getMe", &json!({}), Duration::from_secs(2))
            .await
            .expect_err("closed port must fail");

        assert_eq!(err.http_status, None);
        assert!(matches!(err.request_error, RequestError::Network(_)));
        assert!(err.is_retryable());
        let shown = format!("{err} {err:?}");
        assert!(!shown.contains(TOKEN), "token leaked: {shown}");
    }

    #[test]
    fn style_keyboard_styles_only_matched_buttons() {
        let markup = InlineKeyboardMarkup::new(vec![
            vec![
                InlineKeyboardButton::callback("За", "tagv:1:yes"),
                InlineKeyboardButton::callback("Против", "tagv:1:no"),
            ],
            vec![
                InlineKeyboardButton::callback("Показать", "sh:abcd1234"),
                InlineKeyboardButton::callback("Обычная", "noop:1"),
            ],
        ]);

        let value = style_keyboard(&markup, |btn| {
            let data = match &btn.kind {
                teloxide::types::InlineKeyboardButtonKind::CallbackData(d) => d.as_str(),
                _ => return None,
            };
            if data.ends_with(":yes") {
                Some(ButtonStyle::Success)
            } else if data.ends_with(":no") {
                Some(ButtonStyle::Danger)
            } else if data.starts_with("sh:") {
                Some(ButtonStyle::Primary)
            } else {
                None
            }
        });

        let rows = value["inline_keyboard"].as_array().expect("rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0]["style"].as_str(), Some("success"));
        assert_eq!(rows[0][1]["style"].as_str(), Some("danger"));
        assert_eq!(rows[1][0]["style"].as_str(), Some("primary"));
        assert!(rows[1][1].get("style").is_none());
    }

    #[test]
    fn tolerant_update_parser_recovers_unknown_10x_entities_and_omitted_mime_type() {
        let raw_entity = json!({
            "update_id": 1001,
            "message": {
                "message_id": 42,
                "date": 1795500000,
                "chat": { "id": -1001234567890_i64, "type": "supergroup", "title": "Test" },
                "text": "490154203237518 hi",
                "entities": [
                    { "offset": 0, "length": 15, "type": "bank_card_number" },
                    { "offset": 16, "length": 2, "type": "bold" }
                ]
            }
        });
        let parsed = parse_update_tolerant(raw_entity).expect("must recover bank_card_number");
        match parsed.kind {
            teloxide::types::UpdateKind::Message(msg) => {
                assert_eq!(msg.text(), Some("490154203237518 hi"));
                assert_eq!(msg.entities().unwrap().len(), 1);
            }
            other => panic!("expected Message, got {other:?}"),
        }

        let raw_video = json!({
            "update_id": 1002,
            "message": {
                "message_id": 43,
                "date": 1795500001,
                "chat": { "id": -1001234567890_i64, "type": "supergroup", "title": "Test" },
                "video": {
                    "file_id": "vid123",
                    "file_unique_id": "u123",
                    "width": 640,
                    "height": 480,
                    "duration": 5
                }
            }
        });
        let parsed_vid = parse_update_tolerant(raw_video).expect("must recover omitted mime_type");
        assert!(matches!(
            parsed_vid.kind,
            teloxide::types::UpdateKind::Message(_)
        ));

        let error_update = teloxide::types::Update {
            id: teloxide::types::UpdateId(2002),
            kind: teloxide::types::UpdateKind::Error(json!({
                "message": {
                    "message_id": 44,
                    "date": 1795500002,
                    "chat": { "id": -1001234567890_i64, "type": "supergroup", "title": "Test" },
                    "text": "490154203237518",
                    "entities": [
                        { "offset": 0, "length": 15, "type": "bank_card_number" }
                    ]
                }
            })),
        };
        let recovered = recover_update(error_update);
        assert_eq!(recovered.id.0, 2002);
        assert!(matches!(
            recovered.kind,
            teloxide::types::UpdateKind::Message(_)
        ));
    }

    #[tokio::test]
    async fn send_message_draft_serializes_empty_placeholder_and_omits_none_fields() {
        let payload = SendMessageDraft::new(ChatId(123456), DraftId::new(42).unwrap()).text("");
        let serialized = serde_json::to_value(&payload).unwrap();
        assert_eq!(serialized["chat_id"], 123456);
        assert_eq!(serialized["draft_id"], 42);
        assert_eq!(serialized["text"], "");
        assert!(serialized.get("message_thread_id").is_none());
        assert!(serialized.get("parse_mode").is_none());
        assert!(serialized.get("can_stop").is_none());
        assert!(serialized.get("keep_on_stop").is_none());

        let (base_url, hits) = spawn_mock_server(http_response(
            "HTTP/1.1 200 OK",
            "",
            r#"{"ok":true,"result":true}"#,
        ))
        .await;
        let raw = TgRaw::new(
            test_http_client(),
            base_url,
            "123456:FAKE_TOKEN".to_owned(),
            Arc::new(NoopObserver),
        );
        let _ok = raw
            .send_message_draft(ChatId(123456), DraftId::new(42).unwrap())
            .text("")
            .timeout(Duration::from_secs(5))
            .await
            .expect("send_message_draft should succeed");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn sent_ephemeral_message_detects_ephemeral_by_id() {
        let eph: SentEphemeralMessage = serde_json::from_value(json!({
            "message_id": 0,
            "ephemeral_message_id": 77,
            "receiver_user": { "id": 1001, "is_bot": false, "first_name": "Alex" }
        }))
        .unwrap();
        assert!(eph.is_ephemeral());
        assert_eq!(eph.ephemeral_message_id, Some(EphemeralMessageId(77)));
        assert_eq!(eph.message_id, teloxide::types::MessageId(0));

        let regular: SentEphemeralMessage = serde_json::from_value(json!({
            "message_id": 55
        }))
        .unwrap();
        assert!(!regular.is_ephemeral());
        assert_eq!(regular.message_id, teloxide::types::MessageId(55));
    }

    #[test]
    fn chat_member_ext_deserializes_tag_and_can_manage_tags() {
        let member: ChatMemberExt = serde_json::from_value(json!({
            "status": "member",
            "tag": "  токсик  ",
            "user": { "id": 42, "is_bot": false, "first_name": "Bob" }
        }))
        .unwrap();
        assert_eq!(member.tag(), Some("токсик"));
        assert!(!member.is_privileged());
        assert!(member.is_present());
        assert!(!member.can_manage_tags());

        let admin: ChatMemberExt = serde_json::from_value(json!({
            "status": "administrator",
            "can_be_edited": true,
            "is_anonymous": false,
            "can_manage_chat": true,
            "can_delete_messages": true,
            "can_manage_video_chats": false,
            "can_restrict_members": false,
            "can_promote_members": false,
            "can_change_info": false,
            "can_invite_users": true,
            "can_post_stories": false,
            "can_edit_stories": false,
            "can_delete_stories": false,
            "can_manage_tags": true,
            "custom_title": "Модератор",
            "user": { "id": 7, "is_bot": false, "first_name": "Admin" }
        }))
        .unwrap();
        assert!(admin.is_privileged());
        assert!(admin.can_manage_tags());
        assert_eq!(admin.can_be_edited(), Some(true));
        assert_eq!(admin.custom_title(), Some("Модератор"));
    }

    #[test]
    fn bot_command_ext_serializes_is_ephemeral_and_strips_on_fallback() {
        let cmd = BotCommandExt::new("help", "Справка").ephemeral(true);
        let val = serde_json::to_value(&cmd).unwrap();
        assert_eq!(val["command"], "help");
        assert_eq!(val["is_ephemeral"], true);
        let stripped = serde_json::to_value(cmd.without_ephemeral()).unwrap();
        assert!(stripped.get("is_ephemeral").is_none());
    }

    #[test]
    fn bot_full_info_deserializes_with_defaults_for_older_servers() {
        let info: BotFullInfo = serde_json::from_value(json!({
            "id": 123456,
            "is_bot": true,
            "first_name": "Slovobot",
            "username": "slovobot",
            "can_join_groups": true,
            "can_read_all_group_messages": true,
            "supports_guest_queries": true
        }))
        .unwrap();
        assert_eq!(info.id, teloxide::types::UserId(123456));
        assert!(info.can_read_all_group_messages);
        assert!(info.supports_guest_queries);
        assert!(!info.has_topics_enabled);
    }

    #[test]
    fn extracts_guest_message_and_stopped_generation_from_raw_update() {
        let guest_raw = json!({
            "update_id": 100,
            "guest_message": {
                "message_id": 5,
                "guest_query_id": "gq_42",
                "text": "@slovobot anek",
                "from": { "id": 77, "is_bot": false, "first_name": "Alice" }
            }
        });
        let gm = extract_guest_message_from_value(&guest_raw).unwrap();
        assert_eq!(gm.guest_query_id, "gq_42");
        assert_eq!(gm.query_text(), "@slovobot anek");
        assert_eq!(gm.from.as_ref().map(|u| u.id.0), Some(77));

        let stop_raw = json!({
            "update_id": 101,
            "stopped_message_generation": {
                "chat": { "id": 77, "type": "private", "first_name": "Alice" },
                "draft_id": 9001
            }
        });
        let stopped = extract_stopped_message_generation_from_value(&stop_raw).unwrap();
        assert_eq!(stopped.draft_id, 9001);
        assert_eq!(stopped.draft_id(), DraftId::new(9001));
    }

    #[test]
    fn send_poll_ext_serializes_bot_api_10_fields() {
        use crate::payloads::setters::*;
        let payload = SendPollExt::new(
            ChatId(-100123),
            "Кто главный сапожник недели?",
            [
                InputPollOptionExt::from("Вася"),
                InputPollOptionExt::from("Петя"),
            ],
        )
        .type_(teloxide::types::PollType::Quiz)
        .shuffle_options(true)
        .hide_results_until_closes(true)
        .correct_option_ids([0_u8])
        .description("Итоги за последние 7 дней");
        let val = serde_json::to_value(&payload).unwrap();
        assert_eq!(val["type"], "quiz");
        assert_eq!(val["shuffle_options"], true);
        assert_eq!(val["hide_results_until_closes"], true);
        assert_eq!(val["correct_option_ids"], json!([0]));
        assert_eq!(val["description"], "Итоги за последние 7 дней");
    }

    #[cfg(feature = "rich")]
    #[test]
    fn table_spec_renders_both_rich_message_and_html_fallback() {
        let spec = TableSpec {
            title: Some("Рейтинг матершинников".to_owned()),
            subtitle: Some("За 7 дней".to_owned()),
            columns: vec![
                TableColumn::right("#", 2),
                TableColumn::left("Участник", 10),
                TableColumn::right("%", 5),
            ],
            rows: vec![
                vec![
                    "1".to_owned(),
                    "Вася <script>".to_owned(),
                    "4.2%".to_owned(),
                ],
                vec!["2".to_owned(), "Петя".to_owned(), "1.1%".to_owned()],
            ],
            details_summary: Some("Как считаем".to_owned()),
            details_body: Some("Минимум 50 слов".to_owned()),
            footer: Some("Святой чата: Маша".to_owned()),
            is_striped: true,
            is_compact: true,
        };

        let rich = spec.to_rich_message();
        let val = serde_json::to_value(&rich).unwrap();
        let blocks = val["blocks"].as_array().unwrap();
        assert_eq!(blocks[0]["type"], "heading");
        assert_eq!(blocks[0]["size"], 3);
        assert_eq!(blocks[2]["type"], "table");
        assert_eq!(blocks[2]["cells"][0][0]["is_header"], true);
        assert_eq!(blocks[2]["cells"][0][0]["align"], "right");
        assert_eq!(blocks[2]["cells"][0][0]["valign"], "middle");
        assert_eq!(blocks[3]["type"], "details");
        assert_eq!(blocks[4]["type"], "footer");

        let html = spec.to_html_fallback();
        assert!(html.contains("<b>Рейтинг матершинников</b>"));
        assert!(html.contains("<pre>"));
        assert!(html.contains("&lt;scr"));
        assert!(html.contains("<blockquote expandable>"));
        assert!(html.contains("<i>Святой чата: Маша</i>"));
    }
}
