//! `teloxide` [`Requester`] and [`Download`] adaptor that transparently applies
//! Telegram Bot API 10.5 button styling (`style`, `icon_custom_emoji_id`, `disabled`)
//! to outgoing messages, edits, media-by-file-id, inline queries, and prepared inline
//! messages while preserving outer `Throttle<StyledBot>` rate limiting.

use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use teloxide::net::Download;
use teloxide::payloads;
use teloxide::requests::{
    HasPayload, JsonRequest, MultipartRequest, Output, Payload, Request, Requester,
};
use teloxide::types::*;
use teloxide::{ApiError, Bot, RequestError};
use tokio::io::AsyncWrite;
use url::Url;

use crate::TgRaw;
use crate::buttons::{
    ButtonAppearance, DecorateOptions, decorate_inline_keyboard, decorate_inline_keyboard_value,
    decorate_inline_query_result_value, decorate_reply_keyboard_value,
};

const DEFAULT_STYLED_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Bot-specific policy that maps a serialized button JSON object to a [`ButtonAppearance`].
///
/// Implemented once per bot (`slovobot-pro`, `dndbot`) and shared across [`StyledBot`]
/// and ephemeral `TgRaw::send_message_html` calls.
pub trait ButtonPolicy: Send + Sync {
    /// Returns the visual appearance for a serialized button JSON object (`InlineKeyboardButton`
    /// or `KeyboardButton`). `is_group` is `true` for negative chat IDs (groups/supergroups).
    fn button_appearance(&self, button: &Value, is_group: bool) -> ButtonAppearance;

    /// Whether custom-emoji button icons (`icon_custom_emoji_id`) are enabled in config.
    fn icons_enabled(&self) -> bool {
        false
    }

    /// Whether to strip a leading Unicode emoji from `text` when `icon_custom_emoji_id` is applied.
    fn strip_leading_emoji_with_icon(&self) -> bool {
        true
    }
}

/// No-op button policy (leaves every keyboard untouched).
#[derive(Debug, Default)]
pub struct NoopButtonPolicy;

impl ButtonPolicy for NoopButtonPolicy {
    fn button_appearance(&self, _button: &Value, _is_group: bool) -> ButtonAppearance {
        ButtonAppearance::default()
    }
}

/// `teloxide::Bot` adaptor that injects Bot API 10.5 button fields on outgoing requests.
///
/// Incoming getUpdates responses are sanitized before teloxide deserializes updates.
/// Wrap with `Throttle::new(styled_bot, limits)` (i.e. `Throttle<StyledBot>`) so all
/// Telegram rate limits stay intact and every message goes out in a single HTTP request.
#[derive(Clone)]
pub struct StyledBot {
    inner: Bot,
    raw: TgRaw,
    policy: Arc<dyn ButtonPolicy>,
    icons_tripped: Arc<AtomicBool>,
    timeout: Duration,
    #[cfg(all(feature = "local-api", unix))]
    local_files: Option<crate::LocalFileMapping>,
}

impl std::fmt::Debug for StyledBot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StyledBot")
            .field("icons_tripped", &self.icons_tripped.load(Ordering::Relaxed))
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl StyledBot {
    pub fn new(inner: Bot, raw: TgRaw, policy: Arc<dyn ButtonPolicy>) -> Self {
        Self {
            inner,
            raw,
            policy,
            icons_tripped: Arc::new(AtomicBool::new(false)),
            timeout: DEFAULT_STYLED_REQUEST_TIMEOUT,
            #[cfg(all(feature = "local-api", unix))]
            local_files: None,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Enables local Bot API downloads from an explicitly mapped read-only volume.
    #[cfg(all(feature = "local-api", unix))]
    pub fn with_local_files(mut self, files: crate::LocalFileMapping) -> Self {
        self.local_files = Some(files);
        self
    }

    pub fn inner(&self) -> &Bot {
        &self.inner
    }

    pub fn raw(&self) -> &TgRaw {
        &self.raw
    }

    pub fn policy(&self) -> &Arc<dyn ButtonPolicy> {
        &self.policy
    }

    pub(crate) fn request_timeout(&self) -> Duration {
        self.timeout
    }

    pub(crate) fn styling_context(&self) -> crate::requests::StylingContext {
        crate::requests::StylingContext {
            policy: Arc::clone(&self.policy),
            icons_tripped: Arc::clone(&self.icons_tripped),
        }
    }

    /// Returns whether custom-emoji icons are currently active (configured and not tripped by a 400).
    pub fn icons_active(&self) -> bool {
        self.policy.icons_enabled() && !self.icons_tripped.load(Ordering::Relaxed)
    }

    fn trip_icons(&self) {
        if !self.icons_tripped.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                "Telegram rejected icon_custom_emoji_id on a button; disabling custom button icons until restart"
            );
        }
    }

    /// Decorates a typed `InlineKeyboardMarkup` using the same policy and icon circuit-breaker
    /// (for raw ephemeral calls such as `TgRaw::send_message_html`).
    pub fn decorate_inline_markup(
        &self,
        kb: &InlineKeyboardMarkup,
        is_group: bool,
        is_channel: bool,
    ) -> Value {
        let opts = DecorateOptions {
            custom_emoji_enabled: self.icons_active(),
            strip_leading_emoji_with_icon: self.policy.strip_leading_emoji_with_icon(),
            is_channel,
        };
        decorate_inline_keyboard(kb, opts, |btn| {
            let val = serde_json::to_value(btn).unwrap_or(Value::Null);
            self.policy.button_appearance(&val, is_group)
        })
    }
}

/// Request wrapper returned by [`StyledBot`] for button-bearing Bot API methods.
///
/// Implements [`HasPayload`] so all `teloxide::payloads::*Setters` work unchanged.
#[derive(Clone, Debug)]
pub struct StyledRequest<P> {
    bot: StyledBot,
    payload: P,
}

impl<P> StyledRequest<P> {
    pub fn new(bot: StyledBot, payload: P) -> Self {
        Self { bot, payload }
    }
}

impl<P: Payload> HasPayload for StyledRequest<P> {
    type Payload = P;

    fn payload_ref(&self) -> &Self::Payload {
        &self.payload
    }

    fn payload_mut(&mut self) -> &mut Self::Payload {
        &mut self.payload
    }
}

// Keep teloxide's transport and error mapping, but deserialize the result
// before MessageKind::Empty can discard the original message content.
#[derive(Serialize)]
#[serde(transparent)]
struct RawGetUpdates(payloads::GetUpdates);

/// Raw Telegram update JSON object that rejects duplicate `"update_id"` keys
/// before `serde_json::Value` silently overwrites earlier keys.
struct RawUpdate(Value);

impl<'de> serde::Deserialize<'de> for RawUpdate {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct RawUpdateVisitor;

        impl<'de> serde::de::Visitor<'de> for RawUpdateVisitor {
            type Value = RawUpdate;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a Telegram update JSON object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut obj = serde_json::Map::new();
                let mut seen_update_id = false;
                while let Some((key, value)) = map.next_entry::<String, Value>()? {
                    if key == "update_id" {
                        if seen_update_id {
                            return Err(serde::de::Error::custom("duplicate update_id"));
                        }
                        seen_update_id = true;
                    }
                    obj.insert(key, value);
                }
                Ok(RawUpdate(Value::Object(obj)))
            }
        }

        deserializer.deserialize_map(RawUpdateVisitor)
    }
}

impl Payload for RawGetUpdates {
    type Output = Vec<RawUpdate>;
    const NAME: &'static str = payloads::GetUpdates::NAME;

    fn timeout_hint(&self) -> Option<Duration> {
        self.0.timeout_hint()
    }
}

fn redacted_updates_error(reason: impl std::fmt::Display) -> RequestError {
    RequestError::InvalidJson {
        source: Arc::new(serde::de::Error::custom(reason)),
        raw: "[REDACTED]".into(),
    }
}

fn is_empty_message(kind: &UpdateKind) -> bool {
    matches!(
        kind,
        UpdateKind::Message(m)
            | UpdateKind::EditedMessage(m)
            | UpdateKind::ChannelPost(m)
            | UpdateKind::EditedChannelPost(m)
            | UpdateKind::BusinessMessage(m)
            | UpdateKind::EditedBusinessMessage(m)
            if matches!(m.kind, teloxide::types::MessageKind::Empty {})
    )
}

fn decode_polling_update(raw: RawUpdate) -> Result<Update, RequestError> {
    let raw = raw.0;
    // Polling calls UpdateId::as_offset(), which adds one as i32.
    let id = raw
        .get("update_id")
        .and_then(Value::as_u64)
        .filter(|id| *id < i32::MAX as u64)
        .ok_or_else(|| redacted_updates_error("invalid update_id"))? as u32;

    match crate::parse_update_tolerant(raw.clone()) {
        Ok(update)
            if !matches!(update.kind, UpdateKind::Error(_)) && !is_empty_message(&update.kind) =>
        {
            Ok(update)
        }
        // Keep unknown extension events and unrecognized message kinds available
        // to downstream extractors instead of discarding them as MessageKind::Empty.
        _ => Ok(Update {
            id: UpdateId(id),
            kind: UpdateKind::Error(raw),
        }),
    }
}

async fn send_tolerant_updates(
    bot: Bot,
    payload: payloads::GetUpdates,
) -> Result<Vec<Update>, RequestError> {
    JsonRequest::new(bot, RawGetUpdates(payload))
        .send()
        .await
        .map_err(|error| match error {
            RequestError::InvalidJson { source, .. } => redacted_updates_error(format!(
                "invalid getUpdates response ({:?} at line {}, column {})",
                source.classify(),
                source.line(),
                source.column()
            )),
            other => other,
        })?
        .into_iter()
        .map(decode_polling_update)
        .collect()
}

impl Request for StyledRequest<payloads::GetUpdates> {
    type Err = RequestError;
    type Send = Pin<Box<dyn Future<Output = Result<Output<Self>, Self::Err>> + Send>>;
    type SendRef = Pin<Box<dyn Future<Output = Result<Output<Self>, Self::Err>> + Send>>;

    fn send(self) -> Self::Send {
        Box::pin(send_tolerant_updates(self.bot.inner, self.payload))
    }

    fn send_ref(&self) -> Self::SendRef {
        Box::pin(send_tolerant_updates(
            self.bot.inner.clone(),
            self.payload.clone(),
        ))
    }
}

impl IntoFuture for StyledRequest<payloads::GetUpdates> {
    type Output = Result<Output<Self>, RequestError>;
    type IntoFuture = <Self as Request>::Send;

    fn into_future(self) -> Self::IntoFuture {
        self.send()
    }
}

impl std::ops::Deref for StyledRequest<payloads::GetUpdates> {
    type Target = payloads::GetUpdates;

    fn deref(&self) -> &Self::Target {
        &self.payload
    }
}

impl std::ops::DerefMut for StyledRequest<payloads::GetUpdates> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.payload
    }
}

pub(crate) fn is_icon_rejected_error(err: &RequestError) -> bool {
    let RequestError::Api(ApiError::Unknown(desc)) = err else {
        return false;
    };
    let lower = desc.to_ascii_lowercase();
    lower.contains("icon_custom_emoji_id")
        || lower.contains("custom emoji")
        || lower.contains("button_icon")
}

fn chat_id_is_group(chat_id: Option<&Value>) -> bool {
    chat_id.and_then(Value::as_i64).is_some_and(|id| id < 0)
}

fn chat_id_is_channel(chat_id: Option<&Value>) -> bool {
    // String `@channelusername` targets are treated conservatively as channel-like
    // so custom emoji icons are not injected where Telegram rejects them.
    chat_id.and_then(Value::as_str).is_some()
}

fn decorate_payload_reply_markup(
    body: &mut Value,
    policy: &dyn ButtonPolicy,
    opts: DecorateOptions,
    is_group: bool,
) -> bool {
    let Some(markup) = body.get_mut("reply_markup") else {
        return false;
    };
    let mut changed = false;
    if markup.get("inline_keyboard").is_some() {
        changed |= decorate_inline_keyboard_value(markup, opts, |btn| {
            policy.button_appearance(btn, is_group)
        });
    }
    if markup.get("keyboard").is_some() {
        changed |= decorate_reply_keyboard_value(markup, opts, |btn| {
            policy.button_appearance(btn, is_group)
        });
    }
    changed
}

fn decorate_inline_query_payload(
    body: &mut Value,
    policy: &dyn ButtonPolicy,
    opts: DecorateOptions,
) -> bool {
    let Some(results) = body.get_mut("results").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut changed = false;
    for res in results {
        changed |= decorate_inline_query_result_value(res, opts, |btn| {
            policy.button_appearance(btn, false)
        });
    }
    changed
}

fn decorate_prepared_inline_payload(
    body: &mut Value,
    policy: &dyn ButtonPolicy,
    opts: DecorateOptions,
) -> bool {
    let Some(res) = body.get_mut("result") else {
        return false;
    };
    decorate_inline_query_result_value(res, opts, |btn| policy.button_appearance(btn, false))
}

async fn send_decorated_json<P>(
    bot: StyledBot,
    payload: P,
    decorate: impl Fn(&mut Value, &dyn ButtonPolicy, DecorateOptions) -> bool,
) -> Result<P::Output, RequestError>
where
    P: Payload + Serialize + Send + Sync + 'static,
    P::Output: DeserializeOwned + Send + 'static,
{
    let Ok(mut body) = serde_json::to_value(&payload) else {
        return JsonRequest::new(bot.inner, payload).send().await;
    };
    let is_channel = chat_id_is_channel(body.get("chat_id"));
    let icons_enabled = bot.icons_active();
    let opts = DecorateOptions {
        custom_emoji_enabled: icons_enabled,
        strip_leading_emoji_with_icon: bot.policy.strip_leading_emoji_with_icon(),
        is_channel,
    };
    if !decorate(&mut body, bot.policy.as_ref(), opts) {
        return JsonRequest::new(bot.inner, payload).send().await;
    }

    match bot
        .raw
        .call_unobserved::<Value, P::Output>(P::NAME, &body, bot.timeout)
        .await
    {
        Ok(out) => Ok(out),
        Err(err) if opts.icons_active() && is_icon_rejected_error(&err.request_error) => {
            bot.trip_icons();
            let Ok(mut retry_body) = serde_json::to_value(&payload) else {
                return Err(err.request_error);
            };
            let retry_opts = DecorateOptions {
                custom_emoji_enabled: false,
                strip_leading_emoji_with_icon: false,
                is_channel,
            };
            if !decorate(&mut retry_body, bot.policy.as_ref(), retry_opts) {
                return JsonRequest::new(bot.inner, payload).send().await;
            }
            bot.raw
                .call_unobserved::<Value, P::Output>(P::NAME, &retry_body, bot.timeout)
                .await
                .map_err(|e| e.request_error)
        }
        Err(err) => Err(err.request_error),
    }
}

async fn send_decorated_media<P>(
    bot: StyledBot,
    payload: P,
    media_field: &'static str,
) -> Result<P::Output, RequestError>
where
    P: Payload + Serialize + teloxide::requests::MultipartPayload + Send + Sync + 'static,
    P::Output: DeserializeOwned + Send + 'static,
{
    // If the payload carries a `file_id` or URL (serializes to a JSON string) AND has a
    // decorated `reply_markup`, Telegram accepts a single plain JSON request — no multipart
    // overhead and no double-request flicker. Otherwise delegate natively to `MultipartRequest`.
    let Ok(mut body) = serde_json::to_value(&payload) else {
        return MultipartRequest::new(bot.inner, payload).send().await;
    };
    let is_json_media = body
        .get(media_field)
        .and_then(Value::as_str)
        .is_some_and(|value| !value.starts_with("attach://"));
    // A thumbnail or other secondary InputFile can require multipart even
    // when the primary media is a file_id or URL.
    let mut needs_attachment = false;
    payload.copy_files(&mut |file| {
        needs_attachment |= serde_json::to_value(file)
            .ok()
            .and_then(|value| value.as_str().map(|value| value.starts_with("attach://")))
            .unwrap_or(true);
    });
    if !is_json_media || needs_attachment {
        return MultipartRequest::new(bot.inner, payload).send().await;
    }
    let is_group = chat_id_is_group(body.get("chat_id"));
    let is_channel = chat_id_is_channel(body.get("chat_id"));
    let opts = DecorateOptions {
        custom_emoji_enabled: bot.icons_active(),
        strip_leading_emoji_with_icon: bot.policy.strip_leading_emoji_with_icon(),
        is_channel,
    };
    if !decorate_payload_reply_markup(&mut body, bot.policy.as_ref(), opts, is_group) {
        return MultipartRequest::new(bot.inner, payload).send().await;
    }

    match bot
        .raw
        .call_unobserved::<Value, P::Output>(P::NAME, &body, bot.timeout)
        .await
    {
        Ok(out) => Ok(out),
        Err(err) if opts.icons_active() && is_icon_rejected_error(&err.request_error) => {
            bot.trip_icons();
            let Ok(mut retry_body) = serde_json::to_value(&payload) else {
                return Err(err.request_error);
            };
            let retry_opts = DecorateOptions {
                custom_emoji_enabled: false,
                strip_leading_emoji_with_icon: false,
                is_channel,
            };
            if !decorate_payload_reply_markup(
                &mut retry_body,
                bot.policy.as_ref(),
                retry_opts,
                is_group,
            ) {
                return MultipartRequest::new(bot.inner, payload).send().await;
            }
            bot.raw
                .call_unobserved::<Value, P::Output>(P::NAME, &retry_body, bot.timeout)
                .await
                .map_err(|e| e.request_error)
        }
        Err(err) => Err(err.request_error),
    }
}

macro_rules! impl_styled_json_request {
    ($payload:ty, $decorate:expr) => {
        impl Request for StyledRequest<$payload> {
            type Err = RequestError;
            type Send = Pin<Box<dyn Future<Output = Result<Output<Self>, Self::Err>> + Send>>;
            type SendRef = Pin<Box<dyn Future<Output = Result<Output<Self>, Self::Err>> + Send>>;

            fn send(self) -> Self::Send {
                Box::pin(send_decorated_json(self.bot, self.payload, $decorate))
            }

            fn send_ref(&self) -> Self::SendRef {
                Box::pin(send_decorated_json(
                    self.bot.clone(),
                    self.payload.clone(),
                    $decorate,
                ))
            }
        }

        impl IntoFuture for StyledRequest<$payload> {
            type Output = Result<Output<Self>, RequestError>;
            type IntoFuture = <Self as Request>::Send;

            fn into_future(self) -> Self::IntoFuture {
                self.send()
            }
        }
    };
}

macro_rules! impl_styled_media_request {
    ($payload:ty, $field:literal) => {
        impl Request for StyledRequest<$payload> {
            type Err = RequestError;
            type Send = Pin<Box<dyn Future<Output = Result<Output<Self>, Self::Err>> + Send>>;
            type SendRef = Pin<Box<dyn Future<Output = Result<Output<Self>, Self::Err>> + Send>>;

            fn send(self) -> Self::Send {
                Box::pin(send_decorated_media(self.bot, self.payload, $field))
            }

            fn send_ref(&self) -> Self::SendRef {
                Box::pin(send_decorated_media(
                    self.bot.clone(),
                    self.payload.clone(),
                    $field,
                ))
            }
        }

        impl IntoFuture for StyledRequest<$payload> {
            type Output = Result<Output<Self>, RequestError>;
            type IntoFuture = <Self as Request>::Send;

            fn into_future(self) -> Self::IntoFuture {
                self.send()
            }
        }
    };
}

pub(crate) fn decorate_standard_chat_payload(
    body: &mut Value,
    policy: &dyn ButtonPolicy,
    opts: DecorateOptions,
) -> bool {
    let is_group = chat_id_is_group(body.get("chat_id"));
    decorate_payload_reply_markup(body, policy, opts, is_group)
}

impl_styled_json_request!(payloads::SendMessage, decorate_standard_chat_payload);
impl_styled_json_request!(payloads::EditMessageText, decorate_standard_chat_payload);
impl_styled_json_request!(
    payloads::EditMessageReplyMarkup,
    decorate_standard_chat_payload
);
impl_styled_json_request!(payloads::AnswerInlineQuery, decorate_inline_query_payload);
impl_styled_json_request!(
    payloads::SavePreparedInlineMessage,
    decorate_prepared_inline_payload
);
impl_styled_media_request!(payloads::SendSticker, "sticker");
impl_styled_media_request!(payloads::SendAnimation, "animation");
impl_styled_media_request!(payloads::SendPhoto, "photo");

fn validate_cloud_download_path(path: &str) -> std::io::Result<()> {
    // Relative Bot API file paths are not URLs or host filesystem paths.
    if path.is_empty()
        || path.contains(['\\', ':', '?', '#', '%'])
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Bot API download path rejected",
        ));
    }
    Ok(())
}

fn destination_io_error(error: std::io::Error) -> teloxide::DownloadError {
    let sanitized = match error.raw_os_error() {
        Some(code) => std::io::Error::from_raw_os_error(code),
        None => std::io::Error::new(error.kind(), "download destination I/O failed"),
    };
    teloxide::DownloadError::Io(Arc::new(sanitized))
}

impl Download for StyledBot {
    type Err<'dst> = teloxide::DownloadError;
    type Fut<'dst> = Pin<Box<dyn Future<Output = Result<(), Self::Err<'dst>>> + Send + 'dst>>;

    fn download_file<'dst>(
        &self,
        path: &str,
        destination: &'dst mut (dyn AsyncWrite + Unpin + Send),
    ) -> Self::Fut<'dst> {
        #[cfg(all(feature = "local-api", unix))]
        if path.starts_with('/') {
            use crate::local_files::download_error;
            let path = path.to_owned();
            let files = self.local_files.clone();
            return Box::pin(async move {
                let files = files.ok_or_else(crate::local_files::not_configured)?;
                let mut file = files.open_download(&path).await.map_err(download_error)?;
                tokio::io::copy(&mut file, destination)
                    .await
                    .map_err(destination_io_error)?;
                Ok(())
            });
        }
        #[cfg(not(all(feature = "local-api", unix)))]
        if path.starts_with('/') {
            return Box::pin(async move {
                Err(teloxide::DownloadError::Io(Arc::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "local Bot API downloads require Unix and the local-api feature",
                ))))
            });
        }
        if let Err(error) = validate_cloud_download_path(path) {
            return Box::pin(async move { Err(teloxide::DownloadError::Io(Arc::new(error))) });
        }
        use futures_util::StreamExt as _;
        use tokio::io::AsyncWriteExt as _;
        let mut stream = self.inner.download_file_stream(path);
        Box::pin(async move {
            while let Some(chunk) = stream.next().await {
                let chunk =
                    chunk.map_err(|error| teloxide::DownloadError::from(error.without_url()))?;
                destination
                    .write_all(&chunk)
                    .await
                    .map_err(destination_io_error)?;
            }
            destination.flush().await.map_err(destination_io_error)?;
            Ok(())
        })
    }

    type StreamErr = teloxide::DownloadError;
    type Stream =
        Pin<Box<dyn futures_util::Stream<Item = Result<bytes::Bytes, Self::StreamErr>> + Send>>;

    fn download_file_stream(&self, path: &str) -> Self::Stream {
        use futures_util::{StreamExt as _, TryStreamExt as _};
        #[cfg(all(feature = "local-api", unix))]
        if path.starts_with('/') {
            use crate::local_files::download_error;
            let path = path.to_owned();
            let files = self.local_files.clone();
            return futures_util::stream::once(async move {
                let files = files.ok_or_else(crate::local_files::not_configured)?;
                let file = files.open_download(&path).await.map_err(download_error)?;
                Ok::<_, teloxide::DownloadError>(
                    tokio_util::io::ReaderStream::with_capacity(file, 64 * 1024)
                        .map_err(download_error),
                )
            })
            .try_flatten()
            .boxed();
        }
        #[cfg(not(all(feature = "local-api", unix)))]
        if path.starts_with('/') {
            return futures_util::stream::once(async move {
                Err(teloxide::DownloadError::Io(Arc::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "local Bot API downloads require Unix and the local-api feature",
                ))))
            })
            .boxed();
        }
        if let Err(error) = validate_cloud_download_path(path) {
            return futures_util::stream::once(async move {
                Err(teloxide::DownloadError::Io(Arc::new(error)))
            })
            .boxed();
        }
        self.inner
            .download_file_stream(path)
            .map_err(|error| teloxide::DownloadError::from(error.without_url()))
            .boxed()
    }
}

#[allow(clippy::too_many_arguments)]
impl Requester for StyledBot {
    type Err = RequestError;

    type GetUpdates = StyledRequest<payloads::GetUpdates>;
    type SetWebhook = <Bot as Requester>::SetWebhook;
    type DeleteWebhook = <Bot as Requester>::DeleteWebhook;
    type GetWebhookInfo = <Bot as Requester>::GetWebhookInfo;
    type GetMe = <Bot as Requester>::GetMe;
    type LogOut = <Bot as Requester>::LogOut;
    type Close = <Bot as Requester>::Close;
    type SendMessage = StyledRequest<payloads::SendMessage>;
    type ForwardMessage = <Bot as Requester>::ForwardMessage;
    type ForwardMessages = <Bot as Requester>::ForwardMessages;
    type CopyMessage = <Bot as Requester>::CopyMessage;
    type CopyMessages = <Bot as Requester>::CopyMessages;
    type SendPhoto = StyledRequest<payloads::SendPhoto>;
    type SendAudio = <Bot as Requester>::SendAudio;
    type SendDocument = <Bot as Requester>::SendDocument;
    type SendVideo = <Bot as Requester>::SendVideo;
    type SendAnimation = StyledRequest<payloads::SendAnimation>;
    type SendVoice = <Bot as Requester>::SendVoice;
    type SendVideoNote = <Bot as Requester>::SendVideoNote;
    type SendPaidMedia = <Bot as Requester>::SendPaidMedia;
    type SendMediaGroup = <Bot as Requester>::SendMediaGroup;
    type SendLocation = <Bot as Requester>::SendLocation;
    type EditMessageLiveLocation = <Bot as Requester>::EditMessageLiveLocation;
    type EditMessageLiveLocationInline = <Bot as Requester>::EditMessageLiveLocationInline;
    type StopMessageLiveLocation = <Bot as Requester>::StopMessageLiveLocation;
    type StopMessageLiveLocationInline = <Bot as Requester>::StopMessageLiveLocationInline;
    type EditMessageChecklist = <Bot as Requester>::EditMessageChecklist;
    type SendVenue = <Bot as Requester>::SendVenue;
    type SendContact = <Bot as Requester>::SendContact;
    type SendPoll = <Bot as Requester>::SendPoll;
    type SendChecklist = <Bot as Requester>::SendChecklist;
    type SendDice = <Bot as Requester>::SendDice;
    type SendChatAction = <Bot as Requester>::SendChatAction;
    type SetMessageReaction = <Bot as Requester>::SetMessageReaction;
    type GetUserProfilePhotos = <Bot as Requester>::GetUserProfilePhotos;
    type SetUserEmojiStatus = <Bot as Requester>::SetUserEmojiStatus;
    type GetFile = <Bot as Requester>::GetFile;
    type BanChatMember = <Bot as Requester>::BanChatMember;
    type KickChatMember = <Bot as Requester>::KickChatMember;
    type UnbanChatMember = <Bot as Requester>::UnbanChatMember;
    type RestrictChatMember = <Bot as Requester>::RestrictChatMember;
    type PromoteChatMember = <Bot as Requester>::PromoteChatMember;
    type SetChatAdministratorCustomTitle = <Bot as Requester>::SetChatAdministratorCustomTitle;
    type BanChatSenderChat = <Bot as Requester>::BanChatSenderChat;
    type UnbanChatSenderChat = <Bot as Requester>::UnbanChatSenderChat;
    type SetChatPermissions = <Bot as Requester>::SetChatPermissions;
    type ExportChatInviteLink = <Bot as Requester>::ExportChatInviteLink;
    type CreateChatInviteLink = <Bot as Requester>::CreateChatInviteLink;
    type EditChatInviteLink = <Bot as Requester>::EditChatInviteLink;
    type CreateChatSubscriptionInviteLink = <Bot as Requester>::CreateChatSubscriptionInviteLink;
    type EditChatSubscriptionInviteLink = <Bot as Requester>::EditChatSubscriptionInviteLink;
    type RevokeChatInviteLink = <Bot as Requester>::RevokeChatInviteLink;
    type ApproveChatJoinRequest = <Bot as Requester>::ApproveChatJoinRequest;
    type DeclineChatJoinRequest = <Bot as Requester>::DeclineChatJoinRequest;
    type SetChatPhoto = <Bot as Requester>::SetChatPhoto;
    type DeleteChatPhoto = <Bot as Requester>::DeleteChatPhoto;
    type SetChatTitle = <Bot as Requester>::SetChatTitle;
    type SetChatDescription = <Bot as Requester>::SetChatDescription;
    type PinChatMessage = <Bot as Requester>::PinChatMessage;
    type UnpinChatMessage = <Bot as Requester>::UnpinChatMessage;
    type UnpinAllChatMessages = <Bot as Requester>::UnpinAllChatMessages;
    type LeaveChat = <Bot as Requester>::LeaveChat;
    type GetChat = <Bot as Requester>::GetChat;
    type GetChatAdministrators = <Bot as Requester>::GetChatAdministrators;
    type GetChatMemberCount = <Bot as Requester>::GetChatMemberCount;
    type GetChatMembersCount = <Bot as Requester>::GetChatMembersCount;
    type GetChatMember = <Bot as Requester>::GetChatMember;
    type SetChatStickerSet = <Bot as Requester>::SetChatStickerSet;
    type DeleteChatStickerSet = <Bot as Requester>::DeleteChatStickerSet;
    type GetForumTopicIconStickers = <Bot as Requester>::GetForumTopicIconStickers;
    type CreateForumTopic = <Bot as Requester>::CreateForumTopic;
    type EditForumTopic = <Bot as Requester>::EditForumTopic;
    type CloseForumTopic = <Bot as Requester>::CloseForumTopic;
    type ReopenForumTopic = <Bot as Requester>::ReopenForumTopic;
    type DeleteForumTopic = <Bot as Requester>::DeleteForumTopic;
    type UnpinAllForumTopicMessages = <Bot as Requester>::UnpinAllForumTopicMessages;
    type EditGeneralForumTopic = <Bot as Requester>::EditGeneralForumTopic;
    type CloseGeneralForumTopic = <Bot as Requester>::CloseGeneralForumTopic;
    type ReopenGeneralForumTopic = <Bot as Requester>::ReopenGeneralForumTopic;
    type HideGeneralForumTopic = <Bot as Requester>::HideGeneralForumTopic;
    type UnhideGeneralForumTopic = <Bot as Requester>::UnhideGeneralForumTopic;
    type UnpinAllGeneralForumTopicMessages = <Bot as Requester>::UnpinAllGeneralForumTopicMessages;
    type AnswerCallbackQuery = <Bot as Requester>::AnswerCallbackQuery;
    type GetUserChatBoosts = <Bot as Requester>::GetUserChatBoosts;
    type SetMyCommands = <Bot as Requester>::SetMyCommands;
    type GetBusinessConnection = <Bot as Requester>::GetBusinessConnection;
    type GetMyCommands = <Bot as Requester>::GetMyCommands;
    type SetMyName = <Bot as Requester>::SetMyName;
    type GetMyName = <Bot as Requester>::GetMyName;
    type SetMyDescription = <Bot as Requester>::SetMyDescription;
    type GetMyDescription = <Bot as Requester>::GetMyDescription;
    type SetMyShortDescription = <Bot as Requester>::SetMyShortDescription;
    type GetMyShortDescription = <Bot as Requester>::GetMyShortDescription;
    type SetChatMenuButton = <Bot as Requester>::SetChatMenuButton;
    type GetChatMenuButton = <Bot as Requester>::GetChatMenuButton;
    type SetMyDefaultAdministratorRights = <Bot as Requester>::SetMyDefaultAdministratorRights;
    type GetMyDefaultAdministratorRights = <Bot as Requester>::GetMyDefaultAdministratorRights;
    type DeleteMyCommands = <Bot as Requester>::DeleteMyCommands;
    type AnswerInlineQuery = StyledRequest<payloads::AnswerInlineQuery>;
    type AnswerWebAppQuery = <Bot as Requester>::AnswerWebAppQuery;
    type SavePreparedInlineMessage = StyledRequest<payloads::SavePreparedInlineMessage>;
    type EditMessageText = StyledRequest<payloads::EditMessageText>;
    type EditMessageTextInline = <Bot as Requester>::EditMessageTextInline;
    type EditMessageCaption = <Bot as Requester>::EditMessageCaption;
    type EditMessageCaptionInline = <Bot as Requester>::EditMessageCaptionInline;
    type EditMessageMedia = <Bot as Requester>::EditMessageMedia;
    type EditMessageMediaInline = <Bot as Requester>::EditMessageMediaInline;
    type EditMessageReplyMarkup = StyledRequest<payloads::EditMessageReplyMarkup>;
    type EditMessageReplyMarkupInline = <Bot as Requester>::EditMessageReplyMarkupInline;
    type StopPoll = <Bot as Requester>::StopPoll;
    type DeleteMessage = <Bot as Requester>::DeleteMessage;
    type DeleteMessages = <Bot as Requester>::DeleteMessages;
    type SendSticker = StyledRequest<payloads::SendSticker>;
    type GetStickerSet = <Bot as Requester>::GetStickerSet;
    type GetCustomEmojiStickers = <Bot as Requester>::GetCustomEmojiStickers;
    type UploadStickerFile = <Bot as Requester>::UploadStickerFile;
    type CreateNewStickerSet = <Bot as Requester>::CreateNewStickerSet;
    type AddStickerToSet = <Bot as Requester>::AddStickerToSet;
    type SetStickerPositionInSet = <Bot as Requester>::SetStickerPositionInSet;
    type DeleteStickerFromSet = <Bot as Requester>::DeleteStickerFromSet;
    type ReplaceStickerInSet = <Bot as Requester>::ReplaceStickerInSet;
    type SetStickerSetThumbnail = <Bot as Requester>::SetStickerSetThumbnail;
    type SetCustomEmojiStickerSetThumbnail = <Bot as Requester>::SetCustomEmojiStickerSetThumbnail;
    type SetStickerSetTitle = <Bot as Requester>::SetStickerSetTitle;
    type DeleteStickerSet = <Bot as Requester>::DeleteStickerSet;
    type SetStickerEmojiList = <Bot as Requester>::SetStickerEmojiList;
    type SetStickerKeywords = <Bot as Requester>::SetStickerKeywords;
    type SetStickerMaskPosition = <Bot as Requester>::SetStickerMaskPosition;
    type GetAvailableGifts = <Bot as Requester>::GetAvailableGifts;
    type SendGift = <Bot as Requester>::SendGift;
    type SendGiftChat = <Bot as Requester>::SendGiftChat;
    type GiftPremiumSubscription = <Bot as Requester>::GiftPremiumSubscription;
    type VerifyUser = <Bot as Requester>::VerifyUser;
    type VerifyChat = <Bot as Requester>::VerifyChat;
    type RemoveUserVerification = <Bot as Requester>::RemoveUserVerification;
    type RemoveChatVerification = <Bot as Requester>::RemoveChatVerification;
    type ReadBusinessMessage = <Bot as Requester>::ReadBusinessMessage;
    type DeleteBusinessMessages = <Bot as Requester>::DeleteBusinessMessages;
    type SetBusinessAccountName = <Bot as Requester>::SetBusinessAccountName;
    type SetBusinessAccountUsername = <Bot as Requester>::SetBusinessAccountUsername;
    type SetBusinessAccountBio = <Bot as Requester>::SetBusinessAccountBio;
    type SetBusinessAccountProfilePhoto = <Bot as Requester>::SetBusinessAccountProfilePhoto;
    type RemoveBusinessAccountProfilePhoto = <Bot as Requester>::RemoveBusinessAccountProfilePhoto;
    type SetBusinessAccountGiftSettings = <Bot as Requester>::SetBusinessAccountGiftSettings;
    type GetBusinessAccountStarBalance = <Bot as Requester>::GetBusinessAccountStarBalance;
    type TransferBusinessAccountStars = <Bot as Requester>::TransferBusinessAccountStars;
    type GetBusinessAccountGifts = <Bot as Requester>::GetBusinessAccountGifts;
    type ConvertGiftToStars = <Bot as Requester>::ConvertGiftToStars;
    type UpgradeGift = <Bot as Requester>::UpgradeGift;
    type TransferGift = <Bot as Requester>::TransferGift;
    type PostStory = <Bot as Requester>::PostStory;
    type EditStory = <Bot as Requester>::EditStory;
    type DeleteStory = <Bot as Requester>::DeleteStory;
    type SendInvoice = <Bot as Requester>::SendInvoice;
    type CreateInvoiceLink = <Bot as Requester>::CreateInvoiceLink;
    type AnswerShippingQuery = <Bot as Requester>::AnswerShippingQuery;
    type AnswerPreCheckoutQuery = <Bot as Requester>::AnswerPreCheckoutQuery;
    type GetMyStarBalance = <Bot as Requester>::GetMyStarBalance;
    type GetStarTransactions = <Bot as Requester>::GetStarTransactions;
    type RefundStarPayment = <Bot as Requester>::RefundStarPayment;
    type EditUserStarSubscription = <Bot as Requester>::EditUserStarSubscription;
    type SetPassportDataErrors = <Bot as Requester>::SetPassportDataErrors;
    type SendGame = <Bot as Requester>::SendGame;
    type SetGameScore = <Bot as Requester>::SetGameScore;
    type SetGameScoreInline = <Bot as Requester>::SetGameScoreInline;
    type GetGameHighScores = <Bot as Requester>::GetGameHighScores;

    fn get_updates(&self) -> Self::GetUpdates {
        StyledRequest::new(self.clone(), payloads::GetUpdates::default())
    }

    fn set_webhook(&self, url: Url) -> Self::SetWebhook {
        self.inner.set_webhook(url)
    }

    fn delete_webhook(&self) -> Self::DeleteWebhook {
        self.inner.delete_webhook()
    }

    fn get_webhook_info(&self) -> Self::GetWebhookInfo {
        self.inner.get_webhook_info()
    }

    fn get_me(&self) -> Self::GetMe {
        self.inner.get_me()
    }

    fn log_out(&self) -> Self::LogOut {
        self.inner.log_out()
    }

    fn close(&self) -> Self::Close {
        self.inner.close()
    }

    fn send_message<C, T>(&self, chat_id: C, text: T) -> Self::SendMessage
    where
        C: Into<Recipient>,
        T: Into<String>,
    {
        StyledRequest::new(self.clone(), payloads::SendMessage::new(chat_id, text))
    }

    fn forward_message<C, F>(
        &self,
        chat_id: C,
        from_chat_id: F,
        message_id: MessageId,
    ) -> Self::ForwardMessage
    where
        C: Into<Recipient>,
        F: Into<Recipient>,
    {
        self.inner
            .forward_message(chat_id, from_chat_id, message_id)
    }

    fn forward_messages<C, F, M>(
        &self,
        chat_id: C,
        from_chat_id: F,
        message_ids: M,
    ) -> Self::ForwardMessages
    where
        C: Into<Recipient>,
        F: Into<Recipient>,
        M: IntoIterator<Item = MessageId>,
    {
        self.inner
            .forward_messages(chat_id, from_chat_id, message_ids)
    }

    fn copy_message<C, F>(
        &self,
        chat_id: C,
        from_chat_id: F,
        message_id: MessageId,
    ) -> Self::CopyMessage
    where
        C: Into<Recipient>,
        F: Into<Recipient>,
    {
        self.inner.copy_message(chat_id, from_chat_id, message_id)
    }

    fn copy_messages<C, F, M>(
        &self,
        chat_id: C,
        from_chat_id: F,
        message_ids: M,
    ) -> Self::CopyMessages
    where
        C: Into<Recipient>,
        F: Into<Recipient>,
        M: IntoIterator<Item = MessageId>,
    {
        self.inner.copy_messages(chat_id, from_chat_id, message_ids)
    }

    fn send_photo<C>(&self, chat_id: C, photo: InputFile) -> Self::SendPhoto
    where
        C: Into<Recipient>,
    {
        StyledRequest::new(self.clone(), payloads::SendPhoto::new(chat_id, photo))
    }

    fn send_audio<C>(&self, chat_id: C, audio: InputFile) -> Self::SendAudio
    where
        C: Into<Recipient>,
    {
        self.inner.send_audio(chat_id, audio)
    }

    fn send_document<C>(&self, chat_id: C, document: InputFile) -> Self::SendDocument
    where
        C: Into<Recipient>,
    {
        self.inner.send_document(chat_id, document)
    }

    fn send_video<C>(&self, chat_id: C, video: InputFile) -> Self::SendVideo
    where
        C: Into<Recipient>,
    {
        self.inner.send_video(chat_id, video)
    }

    fn send_animation<C>(&self, chat_id: C, animation: InputFile) -> Self::SendAnimation
    where
        C: Into<Recipient>,
    {
        StyledRequest::new(
            self.clone(),
            payloads::SendAnimation::new(chat_id, animation),
        )
    }

    fn send_voice<C>(&self, chat_id: C, voice: InputFile) -> Self::SendVoice
    where
        C: Into<Recipient>,
    {
        self.inner.send_voice(chat_id, voice)
    }

    fn send_video_note<C>(&self, chat_id: C, video_note: InputFile) -> Self::SendVideoNote
    where
        C: Into<Recipient>,
    {
        self.inner.send_video_note(chat_id, video_note)
    }

    fn send_paid_media<C, M>(&self, chat_id: C, star_count: u32, media: M) -> Self::SendPaidMedia
    where
        C: Into<Recipient>,
        M: IntoIterator<Item = InputPaidMedia>,
    {
        self.inner.send_paid_media(chat_id, star_count, media)
    }

    fn send_media_group<C, M>(&self, chat_id: C, media: M) -> Self::SendMediaGroup
    where
        C: Into<Recipient>,
        M: IntoIterator<Item = InputMedia>,
    {
        self.inner.send_media_group(chat_id, media)
    }

    fn send_location<C>(&self, chat_id: C, latitude: f64, longitude: f64) -> Self::SendLocation
    where
        C: Into<Recipient>,
    {
        self.inner.send_location(chat_id, latitude, longitude)
    }

    fn edit_message_live_location<C>(
        &self,
        chat_id: C,
        message_id: MessageId,
        latitude: f64,
        longitude: f64,
    ) -> Self::EditMessageLiveLocation
    where
        C: Into<Recipient>,
    {
        self.inner
            .edit_message_live_location(chat_id, message_id, latitude, longitude)
    }

    fn edit_message_live_location_inline<I>(
        &self,
        inline_message_id: I,
        latitude: f64,
        longitude: f64,
    ) -> Self::EditMessageLiveLocationInline
    where
        I: Into<String>,
    {
        self.inner
            .edit_message_live_location_inline(inline_message_id, latitude, longitude)
    }

    fn stop_message_live_location<C>(
        &self,
        chat_id: C,
        message_id: MessageId,
    ) -> Self::StopMessageLiveLocation
    where
        C: Into<Recipient>,
    {
        self.inner.stop_message_live_location(chat_id, message_id)
    }

    fn stop_message_live_location_inline<I>(
        &self,
        inline_message_id: I,
    ) -> Self::StopMessageLiveLocationInline
    where
        I: Into<String>,
    {
        self.inner
            .stop_message_live_location_inline(inline_message_id)
    }

    fn edit_message_checklist<C>(
        &self,
        business_connection_id: BusinessConnectionId,
        chat_id: C,
        message_id: MessageId,
        checklist: InputChecklist,
    ) -> Self::EditMessageChecklist
    where
        C: Into<ChatId>,
    {
        self.inner
            .edit_message_checklist(business_connection_id, chat_id, message_id, checklist)
    }

    fn send_venue<C, T, A>(
        &self,
        chat_id: C,
        latitude: f64,
        longitude: f64,
        title: T,
        address: A,
    ) -> Self::SendVenue
    where
        C: Into<Recipient>,
        T: Into<String>,
        A: Into<String>,
    {
        self.inner
            .send_venue(chat_id, latitude, longitude, title, address)
    }

    fn send_contact<C, P, F>(&self, chat_id: C, phone_number: P, first_name: F) -> Self::SendContact
    where
        C: Into<Recipient>,
        P: Into<String>,
        F: Into<String>,
    {
        self.inner.send_contact(chat_id, phone_number, first_name)
    }

    fn send_poll<C, Q, O>(&self, chat_id: C, question: Q, options: O) -> Self::SendPoll
    where
        C: Into<Recipient>,
        Q: Into<String>,
        O: IntoIterator<Item = InputPollOption>,
    {
        self.inner.send_poll(chat_id, question, options)
    }

    fn send_checklist<C>(
        &self,
        business_connection_id: BusinessConnectionId,
        chat_id: C,
        checklist: InputChecklist,
    ) -> Self::SendChecklist
    where
        C: Into<ChatId>,
    {
        self.inner
            .send_checklist(business_connection_id, chat_id, checklist)
    }

    fn send_dice<C>(&self, chat_id: C) -> Self::SendDice
    where
        C: Into<Recipient>,
    {
        self.inner.send_dice(chat_id)
    }

    fn send_chat_action<C>(&self, chat_id: C, action: ChatAction) -> Self::SendChatAction
    where
        C: Into<Recipient>,
    {
        self.inner.send_chat_action(chat_id, action)
    }

    fn set_message_reaction<C>(&self, chat_id: C, message_id: MessageId) -> Self::SetMessageReaction
    where
        C: Into<Recipient>,
    {
        self.inner.set_message_reaction(chat_id, message_id)
    }

    fn get_user_profile_photos(&self, user_id: UserId) -> Self::GetUserProfilePhotos {
        self.inner.get_user_profile_photos(user_id)
    }

    fn set_user_emoji_status(&self, user_id: UserId) -> Self::SetUserEmojiStatus {
        self.inner.set_user_emoji_status(user_id)
    }

    fn get_file(&self, file_id: FileId) -> Self::GetFile {
        self.inner.get_file(file_id)
    }

    fn ban_chat_member<C>(&self, chat_id: C, user_id: UserId) -> Self::BanChatMember
    where
        C: Into<Recipient>,
    {
        self.inner.ban_chat_member(chat_id, user_id)
    }

    fn kick_chat_member<C>(&self, chat_id: C, user_id: UserId) -> Self::KickChatMember
    where
        C: Into<Recipient>,
    {
        self.inner.kick_chat_member(chat_id, user_id)
    }

    fn unban_chat_member<C>(&self, chat_id: C, user_id: UserId) -> Self::UnbanChatMember
    where
        C: Into<Recipient>,
    {
        self.inner.unban_chat_member(chat_id, user_id)
    }

    fn restrict_chat_member<C>(
        &self,
        chat_id: C,
        user_id: UserId,
        permissions: ChatPermissions,
    ) -> Self::RestrictChatMember
    where
        C: Into<Recipient>,
    {
        self.inner
            .restrict_chat_member(chat_id, user_id, permissions)
    }

    fn promote_chat_member<C>(&self, chat_id: C, user_id: UserId) -> Self::PromoteChatMember
    where
        C: Into<Recipient>,
    {
        self.inner.promote_chat_member(chat_id, user_id)
    }

    fn set_chat_administrator_custom_title<Ch, C>(
        &self,
        chat_id: Ch,
        user_id: UserId,
        custom_title: C,
    ) -> Self::SetChatAdministratorCustomTitle
    where
        Ch: Into<Recipient>,
        C: Into<String>,
    {
        self.inner
            .set_chat_administrator_custom_title(chat_id, user_id, custom_title)
    }

    fn ban_chat_sender_chat<C, S>(&self, chat_id: C, sender_chat_id: S) -> Self::BanChatSenderChat
    where
        C: Into<Recipient>,
        S: Into<ChatId>,
    {
        self.inner.ban_chat_sender_chat(chat_id, sender_chat_id)
    }

    fn unban_chat_sender_chat<C, S>(
        &self,
        chat_id: C,
        sender_chat_id: S,
    ) -> Self::UnbanChatSenderChat
    where
        C: Into<Recipient>,
        S: Into<ChatId>,
    {
        self.inner.unban_chat_sender_chat(chat_id, sender_chat_id)
    }

    fn set_chat_permissions<C>(
        &self,
        chat_id: C,
        permissions: ChatPermissions,
    ) -> Self::SetChatPermissions
    where
        C: Into<Recipient>,
    {
        self.inner.set_chat_permissions(chat_id, permissions)
    }

    fn export_chat_invite_link<C>(&self, chat_id: C) -> Self::ExportChatInviteLink
    where
        C: Into<Recipient>,
    {
        self.inner.export_chat_invite_link(chat_id)
    }

    fn create_chat_invite_link<C>(&self, chat_id: C) -> Self::CreateChatInviteLink
    where
        C: Into<Recipient>,
    {
        self.inner.create_chat_invite_link(chat_id)
    }

    fn edit_chat_invite_link<C, I>(&self, chat_id: C, invite_link: I) -> Self::EditChatInviteLink
    where
        C: Into<Recipient>,
        I: Into<String>,
    {
        self.inner.edit_chat_invite_link(chat_id, invite_link)
    }

    fn create_chat_subscription_invite_link<C>(
        &self,
        chat_id: C,
        subscription_period: Seconds,
        subscription_price: u32,
    ) -> Self::CreateChatSubscriptionInviteLink
    where
        C: Into<Recipient>,
    {
        self.inner.create_chat_subscription_invite_link(
            chat_id,
            subscription_period,
            subscription_price,
        )
    }

    fn edit_chat_subscription_invite_link<C, I>(
        &self,
        chat_id: C,
        invite_link: I,
    ) -> Self::EditChatSubscriptionInviteLink
    where
        C: Into<Recipient>,
        I: Into<String>,
    {
        self.inner
            .edit_chat_subscription_invite_link(chat_id, invite_link)
    }

    fn revoke_chat_invite_link<C, I>(
        &self,
        chat_id: C,
        invite_link: I,
    ) -> Self::RevokeChatInviteLink
    where
        C: Into<Recipient>,
        I: Into<String>,
    {
        self.inner.revoke_chat_invite_link(chat_id, invite_link)
    }

    fn approve_chat_join_request<C>(
        &self,
        chat_id: C,
        user_id: UserId,
    ) -> Self::ApproveChatJoinRequest
    where
        C: Into<Recipient>,
    {
        self.inner.approve_chat_join_request(chat_id, user_id)
    }

    fn decline_chat_join_request<C>(
        &self,
        chat_id: C,
        user_id: UserId,
    ) -> Self::DeclineChatJoinRequest
    where
        C: Into<Recipient>,
    {
        self.inner.decline_chat_join_request(chat_id, user_id)
    }

    fn set_chat_photo<C>(&self, chat_id: C, photo: InputFile) -> Self::SetChatPhoto
    where
        C: Into<Recipient>,
    {
        self.inner.set_chat_photo(chat_id, photo)
    }

    fn delete_chat_photo<C>(&self, chat_id: C) -> Self::DeleteChatPhoto
    where
        C: Into<Recipient>,
    {
        self.inner.delete_chat_photo(chat_id)
    }

    fn set_chat_title<C, T>(&self, chat_id: C, title: T) -> Self::SetChatTitle
    where
        C: Into<Recipient>,
        T: Into<String>,
    {
        self.inner.set_chat_title(chat_id, title)
    }

    fn set_chat_description<C>(&self, chat_id: C) -> Self::SetChatDescription
    where
        C: Into<Recipient>,
    {
        self.inner.set_chat_description(chat_id)
    }

    fn pin_chat_message<C>(&self, chat_id: C, message_id: MessageId) -> Self::PinChatMessage
    where
        C: Into<Recipient>,
    {
        self.inner.pin_chat_message(chat_id, message_id)
    }

    fn unpin_chat_message<C>(&self, chat_id: C) -> Self::UnpinChatMessage
    where
        C: Into<Recipient>,
    {
        self.inner.unpin_chat_message(chat_id)
    }

    fn unpin_all_chat_messages<C>(&self, chat_id: C) -> Self::UnpinAllChatMessages
    where
        C: Into<Recipient>,
    {
        self.inner.unpin_all_chat_messages(chat_id)
    }

    fn leave_chat<C>(&self, chat_id: C) -> Self::LeaveChat
    where
        C: Into<Recipient>,
    {
        self.inner.leave_chat(chat_id)
    }

    fn get_chat<C>(&self, chat_id: C) -> Self::GetChat
    where
        C: Into<Recipient>,
    {
        self.inner.get_chat(chat_id)
    }

    fn get_chat_administrators<C>(&self, chat_id: C) -> Self::GetChatAdministrators
    where
        C: Into<Recipient>,
    {
        self.inner.get_chat_administrators(chat_id)
    }

    fn get_chat_member_count<C>(&self, chat_id: C) -> Self::GetChatMemberCount
    where
        C: Into<Recipient>,
    {
        self.inner.get_chat_member_count(chat_id)
    }

    fn get_chat_members_count<C>(&self, chat_id: C) -> Self::GetChatMembersCount
    where
        C: Into<Recipient>,
    {
        self.inner.get_chat_members_count(chat_id)
    }

    fn get_chat_member<C>(&self, chat_id: C, user_id: UserId) -> Self::GetChatMember
    where
        C: Into<Recipient>,
    {
        self.inner.get_chat_member(chat_id, user_id)
    }

    fn set_chat_sticker_set<C, S>(&self, chat_id: C, sticker_set_name: S) -> Self::SetChatStickerSet
    where
        C: Into<Recipient>,
        S: Into<String>,
    {
        self.inner.set_chat_sticker_set(chat_id, sticker_set_name)
    }

    fn delete_chat_sticker_set<C>(&self, chat_id: C) -> Self::DeleteChatStickerSet
    where
        C: Into<Recipient>,
    {
        self.inner.delete_chat_sticker_set(chat_id)
    }

    fn get_forum_topic_icon_stickers(&self) -> Self::GetForumTopicIconStickers {
        self.inner.get_forum_topic_icon_stickers()
    }

    fn create_forum_topic<C, N>(&self, chat_id: C, name: N) -> Self::CreateForumTopic
    where
        C: Into<Recipient>,
        N: Into<String>,
    {
        self.inner.create_forum_topic(chat_id, name)
    }

    fn edit_forum_topic<C>(&self, chat_id: C, message_thread_id: ThreadId) -> Self::EditForumTopic
    where
        C: Into<Recipient>,
    {
        self.inner.edit_forum_topic(chat_id, message_thread_id)
    }

    fn close_forum_topic<C>(&self, chat_id: C, message_thread_id: ThreadId) -> Self::CloseForumTopic
    where
        C: Into<Recipient>,
    {
        self.inner.close_forum_topic(chat_id, message_thread_id)
    }

    fn reopen_forum_topic<C>(
        &self,
        chat_id: C,
        message_thread_id: ThreadId,
    ) -> Self::ReopenForumTopic
    where
        C: Into<Recipient>,
    {
        self.inner.reopen_forum_topic(chat_id, message_thread_id)
    }

    fn delete_forum_topic<C>(
        &self,
        chat_id: C,
        message_thread_id: ThreadId,
    ) -> Self::DeleteForumTopic
    where
        C: Into<Recipient>,
    {
        self.inner.delete_forum_topic(chat_id, message_thread_id)
    }

    fn unpin_all_forum_topic_messages<C>(
        &self,
        chat_id: C,
        message_thread_id: ThreadId,
    ) -> Self::UnpinAllForumTopicMessages
    where
        C: Into<Recipient>,
    {
        self.inner
            .unpin_all_forum_topic_messages(chat_id, message_thread_id)
    }

    fn edit_general_forum_topic<C, N>(&self, chat_id: C, name: N) -> Self::EditGeneralForumTopic
    where
        C: Into<Recipient>,
        N: Into<String>,
    {
        self.inner.edit_general_forum_topic(chat_id, name)
    }

    fn close_general_forum_topic<C>(&self, chat_id: C) -> Self::CloseGeneralForumTopic
    where
        C: Into<Recipient>,
    {
        self.inner.close_general_forum_topic(chat_id)
    }

    fn reopen_general_forum_topic<C>(&self, chat_id: C) -> Self::ReopenGeneralForumTopic
    where
        C: Into<Recipient>,
    {
        self.inner.reopen_general_forum_topic(chat_id)
    }

    fn hide_general_forum_topic<C>(&self, chat_id: C) -> Self::HideGeneralForumTopic
    where
        C: Into<Recipient>,
    {
        self.inner.hide_general_forum_topic(chat_id)
    }

    fn unhide_general_forum_topic<C>(&self, chat_id: C) -> Self::UnhideGeneralForumTopic
    where
        C: Into<Recipient>,
    {
        self.inner.unhide_general_forum_topic(chat_id)
    }

    fn unpin_all_general_forum_topic_messages<C>(
        &self,
        chat_id: C,
    ) -> Self::UnpinAllGeneralForumTopicMessages
    where
        C: Into<Recipient>,
    {
        self.inner.unpin_all_general_forum_topic_messages(chat_id)
    }

    fn answer_callback_query(
        &self,
        callback_query_id: CallbackQueryId,
    ) -> Self::AnswerCallbackQuery {
        self.inner.answer_callback_query(callback_query_id)
    }

    fn get_user_chat_boosts<C>(&self, chat_id: C, user_id: UserId) -> Self::GetUserChatBoosts
    where
        C: Into<Recipient>,
    {
        self.inner.get_user_chat_boosts(chat_id, user_id)
    }

    fn set_my_commands<C>(&self, commands: C) -> Self::SetMyCommands
    where
        C: IntoIterator<Item = BotCommand>,
    {
        self.inner.set_my_commands(commands)
    }

    fn get_business_connection(
        &self,
        business_connection_id: BusinessConnectionId,
    ) -> Self::GetBusinessConnection {
        self.inner.get_business_connection(business_connection_id)
    }

    fn get_my_commands(&self) -> Self::GetMyCommands {
        self.inner.get_my_commands()
    }

    fn set_my_name(&self) -> Self::SetMyName {
        self.inner.set_my_name()
    }

    fn get_my_name(&self) -> Self::GetMyName {
        self.inner.get_my_name()
    }

    fn set_my_description(&self) -> Self::SetMyDescription {
        self.inner.set_my_description()
    }

    fn get_my_description(&self) -> Self::GetMyDescription {
        self.inner.get_my_description()
    }

    fn set_my_short_description(&self) -> Self::SetMyShortDescription {
        self.inner.set_my_short_description()
    }

    fn get_my_short_description(&self) -> Self::GetMyShortDescription {
        self.inner.get_my_short_description()
    }

    fn set_chat_menu_button(&self) -> Self::SetChatMenuButton {
        self.inner.set_chat_menu_button()
    }

    fn get_chat_menu_button(&self) -> Self::GetChatMenuButton {
        self.inner.get_chat_menu_button()
    }

    fn set_my_default_administrator_rights(&self) -> Self::SetMyDefaultAdministratorRights {
        self.inner.set_my_default_administrator_rights()
    }

    fn get_my_default_administrator_rights(&self) -> Self::GetMyDefaultAdministratorRights {
        self.inner.get_my_default_administrator_rights()
    }

    fn delete_my_commands(&self) -> Self::DeleteMyCommands {
        self.inner.delete_my_commands()
    }

    fn answer_inline_query<R>(
        &self,
        inline_query_id: InlineQueryId,
        results: R,
    ) -> Self::AnswerInlineQuery
    where
        R: IntoIterator<Item = InlineQueryResult>,
    {
        StyledRequest::new(
            self.clone(),
            payloads::AnswerInlineQuery::new(inline_query_id, results),
        )
    }

    fn answer_web_app_query<W>(
        &self,
        web_app_query_id: W,
        result: InlineQueryResult,
    ) -> Self::AnswerWebAppQuery
    where
        W: Into<String>,
    {
        self.inner.answer_web_app_query(web_app_query_id, result)
    }

    fn save_prepared_inline_message(
        &self,
        user_id: UserId,
        result: InlineQueryResult,
    ) -> Self::SavePreparedInlineMessage {
        StyledRequest::new(
            self.clone(),
            payloads::SavePreparedInlineMessage::new(user_id, result),
        )
    }

    fn edit_message_text<C, T>(
        &self,
        chat_id: C,
        message_id: MessageId,
        text: T,
    ) -> Self::EditMessageText
    where
        C: Into<Recipient>,
        T: Into<String>,
    {
        StyledRequest::new(
            self.clone(),
            payloads::EditMessageText::new(chat_id, message_id, text),
        )
    }

    fn edit_message_text_inline<I, T>(
        &self,
        inline_message_id: I,
        text: T,
    ) -> Self::EditMessageTextInline
    where
        I: Into<String>,
        T: Into<String>,
    {
        self.inner.edit_message_text_inline(inline_message_id, text)
    }

    fn edit_message_caption<C>(&self, chat_id: C, message_id: MessageId) -> Self::EditMessageCaption
    where
        C: Into<Recipient>,
    {
        self.inner.edit_message_caption(chat_id, message_id)
    }

    fn edit_message_caption_inline<I>(&self, inline_message_id: I) -> Self::EditMessageCaptionInline
    where
        I: Into<String>,
    {
        self.inner.edit_message_caption_inline(inline_message_id)
    }

    fn edit_message_media<C>(
        &self,
        chat_id: C,
        message_id: MessageId,
        media: InputMedia,
    ) -> Self::EditMessageMedia
    where
        C: Into<Recipient>,
    {
        self.inner.edit_message_media(chat_id, message_id, media)
    }

    fn edit_message_media_inline<I>(
        &self,
        inline_message_id: I,
        media: InputMedia,
    ) -> Self::EditMessageMediaInline
    where
        I: Into<String>,
    {
        self.inner
            .edit_message_media_inline(inline_message_id, media)
    }

    fn edit_message_reply_markup<C>(
        &self,
        chat_id: C,
        message_id: MessageId,
    ) -> Self::EditMessageReplyMarkup
    where
        C: Into<Recipient>,
    {
        StyledRequest::new(
            self.clone(),
            payloads::EditMessageReplyMarkup::new(chat_id, message_id),
        )
    }

    fn edit_message_reply_markup_inline<I>(
        &self,
        inline_message_id: I,
    ) -> Self::EditMessageReplyMarkupInline
    where
        I: Into<String>,
    {
        self.inner
            .edit_message_reply_markup_inline(inline_message_id)
    }

    fn stop_poll<C>(&self, chat_id: C, message_id: MessageId) -> Self::StopPoll
    where
        C: Into<Recipient>,
    {
        self.inner.stop_poll(chat_id, message_id)
    }

    fn delete_message<C>(&self, chat_id: C, message_id: MessageId) -> Self::DeleteMessage
    where
        C: Into<Recipient>,
    {
        self.inner.delete_message(chat_id, message_id)
    }

    fn delete_messages<C, M>(&self, chat_id: C, message_ids: M) -> Self::DeleteMessages
    where
        C: Into<Recipient>,
        M: IntoIterator<Item = MessageId>,
    {
        self.inner.delete_messages(chat_id, message_ids)
    }

    fn send_sticker<C>(&self, chat_id: C, sticker: InputFile) -> Self::SendSticker
    where
        C: Into<Recipient>,
    {
        StyledRequest::new(self.clone(), payloads::SendSticker::new(chat_id, sticker))
    }

    fn get_sticker_set<N>(&self, name: N) -> Self::GetStickerSet
    where
        N: Into<String>,
    {
        self.inner.get_sticker_set(name)
    }

    fn get_custom_emoji_stickers<C>(&self, custom_emoji_ids: C) -> Self::GetCustomEmojiStickers
    where
        C: IntoIterator<Item = CustomEmojiId>,
    {
        self.inner.get_custom_emoji_stickers(custom_emoji_ids)
    }

    fn upload_sticker_file(
        &self,
        user_id: UserId,
        sticker: InputFile,
        sticker_format: StickerFormat,
    ) -> Self::UploadStickerFile {
        self.inner
            .upload_sticker_file(user_id, sticker, sticker_format)
    }

    fn create_new_sticker_set<N, T, S>(
        &self,
        user_id: UserId,
        name: N,
        title: T,
        stickers: S,
    ) -> Self::CreateNewStickerSet
    where
        N: Into<String>,
        T: Into<String>,
        S: IntoIterator<Item = InputSticker>,
    {
        self.inner
            .create_new_sticker_set(user_id, name, title, stickers)
    }

    fn add_sticker_to_set<N>(
        &self,
        user_id: UserId,
        name: N,
        sticker: InputSticker,
    ) -> Self::AddStickerToSet
    where
        N: Into<String>,
    {
        self.inner.add_sticker_to_set(user_id, name, sticker)
    }

    fn set_sticker_position_in_set<S>(
        &self,
        sticker: S,
        position: u32,
    ) -> Self::SetStickerPositionInSet
    where
        S: Into<String>,
    {
        self.inner.set_sticker_position_in_set(sticker, position)
    }

    fn delete_sticker_from_set<S>(&self, sticker: S) -> Self::DeleteStickerFromSet
    where
        S: Into<String>,
    {
        self.inner.delete_sticker_from_set(sticker)
    }

    fn replace_sticker_in_set<N, O>(
        &self,
        user_id: UserId,
        name: N,
        old_sticker: O,
        sticker: InputSticker,
    ) -> Self::ReplaceStickerInSet
    where
        N: Into<String>,
        O: Into<String>,
    {
        self.inner
            .replace_sticker_in_set(user_id, name, old_sticker, sticker)
    }

    fn set_sticker_set_thumbnail<N>(
        &self,
        name: N,
        user_id: UserId,
        format: StickerFormat,
    ) -> Self::SetStickerSetThumbnail
    where
        N: Into<String>,
    {
        self.inner.set_sticker_set_thumbnail(name, user_id, format)
    }

    fn set_custom_emoji_sticker_set_thumbnail<N>(
        &self,
        name: N,
    ) -> Self::SetCustomEmojiStickerSetThumbnail
    where
        N: Into<String>,
    {
        self.inner.set_custom_emoji_sticker_set_thumbnail(name)
    }

    fn set_sticker_set_title<N, T>(&self, name: N, title: T) -> Self::SetStickerSetTitle
    where
        N: Into<String>,
        T: Into<String>,
    {
        self.inner.set_sticker_set_title(name, title)
    }

    fn delete_sticker_set<N>(&self, name: N) -> Self::DeleteStickerSet
    where
        N: Into<String>,
    {
        self.inner.delete_sticker_set(name)
    }

    fn set_sticker_emoji_list<S, E>(&self, sticker: S, emoji_list: E) -> Self::SetStickerEmojiList
    where
        S: Into<String>,
        E: IntoIterator<Item = String>,
    {
        self.inner.set_sticker_emoji_list(sticker, emoji_list)
    }

    fn set_sticker_keywords<S>(&self, sticker: S) -> Self::SetStickerKeywords
    where
        S: Into<String>,
    {
        self.inner.set_sticker_keywords(sticker)
    }

    fn set_sticker_mask_position<S>(&self, sticker: S) -> Self::SetStickerMaskPosition
    where
        S: Into<String>,
    {
        self.inner.set_sticker_mask_position(sticker)
    }

    fn get_available_gifts(&self) -> Self::GetAvailableGifts {
        self.inner.get_available_gifts()
    }

    fn send_gift(&self, user_id: UserId, gift_id: GiftId) -> Self::SendGift {
        self.inner.send_gift(user_id, gift_id)
    }

    fn send_gift_chat<C>(&self, chat_id: C, gift_id: GiftId) -> Self::SendGiftChat
    where
        C: Into<Recipient>,
    {
        self.inner.send_gift_chat(chat_id, gift_id)
    }

    fn gift_premium_subscription(
        &self,
        user_id: UserId,
        month_count: u8,
        star_count: u32,
    ) -> Self::GiftPremiumSubscription {
        self.inner
            .gift_premium_subscription(user_id, month_count, star_count)
    }

    fn verify_user(&self, user_id: UserId) -> Self::VerifyUser {
        self.inner.verify_user(user_id)
    }

    fn verify_chat<C>(&self, chat_id: C) -> Self::VerifyChat
    where
        C: Into<Recipient>,
    {
        self.inner.verify_chat(chat_id)
    }

    fn remove_user_verification(&self, user_id: UserId) -> Self::RemoveUserVerification {
        self.inner.remove_user_verification(user_id)
    }

    fn remove_chat_verification<C>(&self, chat_id: C) -> Self::RemoveChatVerification
    where
        C: Into<Recipient>,
    {
        self.inner.remove_chat_verification(chat_id)
    }

    fn read_business_message<C>(
        &self,
        business_connection_id: BusinessConnectionId,
        chat_id: C,
        message_id: MessageId,
    ) -> Self::ReadBusinessMessage
    where
        C: Into<ChatId>,
    {
        self.inner
            .read_business_message(business_connection_id, chat_id, message_id)
    }

    fn delete_business_messages<M>(
        &self,
        business_connection_id: BusinessConnectionId,
        message_ids: M,
    ) -> Self::DeleteBusinessMessages
    where
        M: IntoIterator<Item = MessageId>,
    {
        self.inner
            .delete_business_messages(business_connection_id, message_ids)
    }

    fn set_business_account_name<F>(
        &self,
        business_connection_id: BusinessConnectionId,
        first_name: F,
    ) -> Self::SetBusinessAccountName
    where
        F: Into<String>,
    {
        self.inner
            .set_business_account_name(business_connection_id, first_name)
    }

    fn set_business_account_username(
        &self,
        business_connection_id: BusinessConnectionId,
    ) -> Self::SetBusinessAccountUsername {
        self.inner
            .set_business_account_username(business_connection_id)
    }

    fn set_business_account_bio(
        &self,
        business_connection_id: BusinessConnectionId,
    ) -> Self::SetBusinessAccountBio {
        self.inner.set_business_account_bio(business_connection_id)
    }

    fn set_business_account_profile_photo(
        &self,
        business_connection_id: BusinessConnectionId,
        photo: InputProfilePhoto,
    ) -> Self::SetBusinessAccountProfilePhoto {
        self.inner
            .set_business_account_profile_photo(business_connection_id, photo)
    }

    fn remove_business_account_profile_photo(
        &self,
        business_connection_id: BusinessConnectionId,
    ) -> Self::RemoveBusinessAccountProfilePhoto {
        self.inner
            .remove_business_account_profile_photo(business_connection_id)
    }

    fn set_business_account_gift_settings(
        &self,
        business_connection_id: BusinessConnectionId,
        show_gift_button: bool,
        accepted_gift_types: AcceptedGiftTypes,
    ) -> Self::SetBusinessAccountGiftSettings {
        self.inner.set_business_account_gift_settings(
            business_connection_id,
            show_gift_button,
            accepted_gift_types,
        )
    }

    fn get_business_account_star_balance(
        &self,
        business_connection_id: BusinessConnectionId,
    ) -> Self::GetBusinessAccountStarBalance {
        self.inner
            .get_business_account_star_balance(business_connection_id)
    }

    fn transfer_business_account_stars(
        &self,
        business_connection_id: BusinessConnectionId,
        star_count: u32,
    ) -> Self::TransferBusinessAccountStars {
        self.inner
            .transfer_business_account_stars(business_connection_id, star_count)
    }

    fn get_business_account_gifts(
        &self,
        business_connection_id: BusinessConnectionId,
    ) -> Self::GetBusinessAccountGifts {
        self.inner
            .get_business_account_gifts(business_connection_id)
    }

    fn convert_gift_to_stars(
        &self,
        business_connection_id: BusinessConnectionId,
        owned_gift_id: OwnedGiftId,
    ) -> Self::ConvertGiftToStars {
        self.inner
            .convert_gift_to_stars(business_connection_id, owned_gift_id)
    }

    fn upgrade_gift(
        &self,
        business_connection_id: BusinessConnectionId,
        owned_gift_id: OwnedGiftId,
    ) -> Self::UpgradeGift {
        self.inner
            .upgrade_gift(business_connection_id, owned_gift_id)
    }

    fn transfer_gift<N>(
        &self,
        business_connection_id: BusinessConnectionId,
        owned_gift_id: OwnedGiftId,
        new_owner_chat_id: N,
    ) -> Self::TransferGift
    where
        N: Into<ChatId>,
    {
        self.inner
            .transfer_gift(business_connection_id, owned_gift_id, new_owner_chat_id)
    }

    fn post_story(
        &self,
        business_connection_id: BusinessConnectionId,
        content: InputStoryContent,
        active_period: Seconds,
    ) -> Self::PostStory {
        self.inner
            .post_story(business_connection_id, content, active_period)
    }

    fn edit_story(
        &self,
        business_connection_id: BusinessConnectionId,
        story_id: StoryId,
        content: InputStoryContent,
    ) -> Self::EditStory {
        self.inner
            .edit_story(business_connection_id, story_id, content)
    }

    fn delete_story(
        &self,
        business_connection_id: BusinessConnectionId,
        story_id: StoryId,
    ) -> Self::DeleteStory {
        self.inner.delete_story(business_connection_id, story_id)
    }

    fn send_invoice<Ch, T, D, Pa, C, P>(
        &self,
        chat_id: Ch,
        title: T,
        description: D,
        payload: Pa,
        currency: C,
        prices: P,
    ) -> Self::SendInvoice
    where
        Ch: Into<Recipient>,
        T: Into<String>,
        D: Into<String>,
        Pa: Into<String>,
        C: Into<String>,
        P: IntoIterator<Item = LabeledPrice>,
    {
        self.inner
            .send_invoice(chat_id, title, description, payload, currency, prices)
    }

    fn create_invoice_link<T, D, Pa, C, P>(
        &self,
        title: T,
        description: D,
        payload: Pa,
        currency: C,
        prices: P,
    ) -> Self::CreateInvoiceLink
    where
        T: Into<String>,
        D: Into<String>,
        Pa: Into<String>,
        C: Into<String>,
        P: IntoIterator<Item = LabeledPrice>,
    {
        self.inner
            .create_invoice_link(title, description, payload, currency, prices)
    }

    fn answer_shipping_query(
        &self,
        shipping_query_id: ShippingQueryId,
        ok: bool,
    ) -> Self::AnswerShippingQuery {
        self.inner.answer_shipping_query(shipping_query_id, ok)
    }

    fn answer_pre_checkout_query(
        &self,
        pre_checkout_query_id: PreCheckoutQueryId,
        ok: bool,
    ) -> Self::AnswerPreCheckoutQuery {
        self.inner
            .answer_pre_checkout_query(pre_checkout_query_id, ok)
    }

    fn get_my_star_balance(&self) -> Self::GetMyStarBalance {
        self.inner.get_my_star_balance()
    }

    fn get_star_transactions(&self) -> Self::GetStarTransactions {
        self.inner.get_star_transactions()
    }

    fn refund_star_payment(
        &self,
        user_id: UserId,
        telegram_payment_charge_id: TelegramTransactionId,
    ) -> Self::RefundStarPayment {
        self.inner
            .refund_star_payment(user_id, telegram_payment_charge_id)
    }

    fn edit_user_star_subscription(
        &self,
        user_id: UserId,
        telegram_payment_charge_id: TelegramTransactionId,
        is_canceled: bool,
    ) -> Self::EditUserStarSubscription {
        self.inner
            .edit_user_star_subscription(user_id, telegram_payment_charge_id, is_canceled)
    }

    fn set_passport_data_errors<E>(&self, user_id: UserId, errors: E) -> Self::SetPassportDataErrors
    where
        E: IntoIterator<Item = PassportElementError>,
    {
        self.inner.set_passport_data_errors(user_id, errors)
    }

    fn send_game<C, G>(&self, chat_id: C, game_short_name: G) -> Self::SendGame
    where
        C: Into<ChatId>,
        G: Into<String>,
    {
        self.inner.send_game(chat_id, game_short_name)
    }

    fn set_game_score(
        &self,
        user_id: UserId,
        score: u64,
        chat_id: u32,
        message_id: MessageId,
    ) -> Self::SetGameScore {
        self.inner
            .set_game_score(user_id, score, chat_id, message_id)
    }

    fn set_game_score_inline<I>(
        &self,
        user_id: UserId,
        score: u64,
        inline_message_id: I,
    ) -> Self::SetGameScoreInline
    where
        I: Into<String>,
    {
        self.inner
            .set_game_score_inline(user_id, score, inline_message_id)
    }

    fn get_game_high_scores<T>(&self, user_id: UserId, target: T) -> Self::GetGameHighScores
    where
        T: Into<TargetMessage>,
    {
        self.inner.get_game_high_scores(user_id, target)
    }
}
