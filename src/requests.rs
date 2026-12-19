//! `BotApi10Ext` requester extension trait and [`RawRequest`] future wrapper for
//! Bot API 10.2–10.5 payloads.

use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use teloxide::requests::{HasPayload, Output, Payload, Request};

use crate::TgRaw;
use crate::adaptor::{
    ButtonPolicy, StyledBot, decorate_standard_chat_payload, is_icon_rejected_error,
};
use crate::buttons::DecorateOptions;
use crate::errors::RawTelegramError;
use crate::payloads::{
    DeleteEphemeralMessage, EditEphemeralMessageCaption, EditEphemeralMessageReplyMarkup,
    EditEphemeralMessageText, GetChatMemberExt, SendEphemeralMessage, SendMessageDraft,
    SetChatMemberTag,
};
use crate::types::{
    ChatId, DraftId, EphemeralMessageId, EphemeralMessageParameters, Recipient, UserId,
};

const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Shared button-decoration context cloned from [`StyledBot`] into [`RawRequest`].
#[derive(Clone)]
pub(crate) struct StylingContext {
    pub(crate) policy: Arc<dyn ButtonPolicy>,
    pub(crate) icons_tripped: Arc<AtomicBool>,
}

impl StylingContext {
    fn icons_active(&self) -> bool {
        self.policy.icons_enabled() && !self.icons_tripped.load(Ordering::Relaxed)
    }

    fn trip_icons(&self) {
        if !self.icons_tripped.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                "Telegram rejected icon_custom_emoji_id on an ephemeral button; disabling custom button icons until restart"
            );
        }
    }
}

/// Teloxide-compatible [`Request`] + [`IntoFuture`] wrapper for Bot API 10.x payloads.
///
/// Implements [`HasPayload`] so all `*Setters` traits work identically to `teloxide-core`.
#[derive(Clone)]
pub struct RawRequest<P> {
    raw: TgRaw,
    payload: P,
    timeout: Duration,
    observe: bool,
    styling: Option<StylingContext>,
    decorate_markup: bool,
}

impl<P: std::fmt::Debug> std::fmt::Debug for RawRequest<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawRequest")
            .field("payload", &self.payload)
            .field("timeout", &self.timeout)
            .field("observe", &self.observe)
            .field("decorate_markup", &self.decorate_markup)
            .finish_non_exhaustive()
    }
}

impl<P> RawRequest<P> {
    pub(crate) fn new(
        raw: TgRaw,
        payload: P,
        timeout: Duration,
        styling: Option<StylingContext>,
        decorate_markup: bool,
    ) -> Self {
        Self {
            raw,
            payload,
            timeout,
            observe: true,
            styling,
            decorate_markup,
        }
    }

    /// Overrides the per-request HTTP timeout (default: 30s, or `StyledBot`'s timeout).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Suppresses [`crate::RawObserver`] error notifications for this call.
    pub fn unobserved(mut self) -> Self {
        self.observe = false;
        self
    }
}

impl<P: Payload> HasPayload for RawRequest<P> {
    type Payload = P;

    fn payload_ref(&self) -> &Self::Payload {
        &self.payload
    }

    fn payload_mut(&mut self) -> &mut Self::Payload {
        &mut self.payload
    }
}

async fn dispatch_json<P>(
    raw: &TgRaw,
    body: &Value,
    timeout: Duration,
    observe: bool,
) -> Result<P::Output, RawTelegramError>
where
    P: Payload,
    P::Output: DeserializeOwned,
{
    if observe {
        raw.call::<Value, P::Output>(P::NAME, body, timeout).await
    } else {
        raw.call_unobserved::<Value, P::Output>(P::NAME, body, timeout)
            .await
    }
}

async fn execute_raw_request<P>(
    raw: TgRaw,
    payload: P,
    timeout: Duration,
    observe: bool,
    styling: Option<StylingContext>,
    decorate_markup: bool,
) -> Result<P::Output, RawTelegramError>
where
    P: Payload + Serialize + Send + Sync + 'static,
    P::Output: DeserializeOwned + Send + 'static,
{
    if !decorate_markup {
        return if observe {
            raw.call::<P, P::Output>(P::NAME, &payload, timeout).await
        } else {
            raw.call_unobserved::<P, P::Output>(P::NAME, &payload, timeout)
                .await
        };
    }

    let Some(ctx) = styling else {
        return if observe {
            raw.call::<P, P::Output>(P::NAME, &payload, timeout).await
        } else {
            raw.call_unobserved::<P, P::Output>(P::NAME, &payload, timeout)
                .await
        };
    };

    let Ok(mut body) = serde_json::to_value(&payload) else {
        return if observe {
            raw.call::<P, P::Output>(P::NAME, &payload, timeout).await
        } else {
            raw.call_unobserved::<P, P::Output>(P::NAME, &payload, timeout)
                .await
        };
    };
    let is_channel = body.get("chat_id").and_then(Value::as_str).is_some();
    let opts = DecorateOptions {
        custom_emoji_enabled: ctx.icons_active(),
        strip_leading_emoji_with_icon: ctx.policy.strip_leading_emoji_with_icon(),
        is_channel,
    };
    decorate_standard_chat_payload(&mut body, ctx.policy.as_ref(), opts);

    let first_observe = observe && !opts.icons_active();
    match dispatch_json::<P>(&raw, &body, timeout, first_observe).await {
        Ok(out) => Ok(out),
        Err(err) if opts.icons_active() && is_icon_rejected_error(&err.request_error) => {
            ctx.trip_icons();
            let Ok(mut retry_body) = serde_json::to_value(&payload) else {
                return Err(err);
            };
            let retry_opts = DecorateOptions {
                custom_emoji_enabled: false,
                strip_leading_emoji_with_icon: false,
                is_channel,
            };
            decorate_standard_chat_payload(&mut retry_body, ctx.policy.as_ref(), retry_opts);
            dispatch_json::<P>(&raw, &retry_body, timeout, observe).await
        }
        Err(err) => {
            if observe && !first_observe {
                raw.notify_observer(P::NAME, &err.request_error);
            }
            Err(err)
        }
    }
}

impl<P> Request for RawRequest<P>
where
    P: Payload + Serialize + Clone + Send + Sync + 'static,
    P::Output: DeserializeOwned + Send + 'static,
{
    type Err = RawTelegramError;
    type Send = Pin<Box<dyn Future<Output = Result<Output<Self>, Self::Err>> + Send>>;
    type SendRef = Pin<Box<dyn Future<Output = Result<Output<Self>, Self::Err>> + Send>>;

    fn send(self) -> Self::Send {
        Box::pin(execute_raw_request(
            self.raw,
            self.payload,
            self.timeout,
            self.observe,
            self.styling,
            self.decorate_markup,
        ))
    }

    fn send_ref(&self) -> Self::SendRef {
        Box::pin(execute_raw_request(
            self.raw.clone(),
            self.payload.clone(),
            self.timeout,
            self.observe,
            self.styling.clone(),
            self.decorate_markup,
        ))
    }
}

impl<P> IntoFuture for RawRequest<P>
where
    P: Payload + Serialize + Clone + Send + Sync + 'static,
    P::Output: DeserializeOwned + Send + 'static,
{
    type Output = Result<Output<Self>, RawTelegramError>;
    type IntoFuture = <Self as Request>::Send;

    fn into_future(self) -> Self::IntoFuture {
        self.send()
    }
}

/// Extension trait adding teloxide-idiomatic Bot API 10.2–10.5 methods to [`StyledBot`],
/// [`TgRaw`], and (with the `throttle` feature) `teloxide::adaptors::Throttle<B>`.
///
/// Note: `teloxide::adaptors::Throttle` keeps its internal rate-limit queue private, so
/// calls made through `BotApi10Ext` on `Throttle<B>` bypass `Throttle`'s queue and rely
/// on caller-side pacing plus Telegram `429 RetryAfter` handling.
pub trait BotApi10Ext {
    /// Sends an ephemeral message visible only to the target user (`sendMessage` with
    /// `ephemeral_message_parameters`). Automatically applies [`ButtonPolicy`] when invoked
    /// on [`StyledBot`] / `Throttle<StyledBot>`.
    fn send_ephemeral_message<T>(
        &self,
        ephemeral: EphemeralMessageParameters,
        text: T,
    ) -> RawRequest<SendEphemeralMessage>
    where
        T: Into<String>;

    /// Edits the text of an ephemeral message (`editEphemeralMessageText`).
    fn edit_ephemeral_message_text<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<EditEphemeralMessageText>
    where
        C: Into<Recipient>;

    /// Edits the caption of an ephemeral message (`editEphemeralMessageCaption`).
    fn edit_ephemeral_message_caption<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<EditEphemeralMessageCaption>
    where
        C: Into<Recipient>;

    /// Edits the inline keyboard of an ephemeral message (`editEphemeralMessageReplyMarkup`).
    fn edit_ephemeral_message_reply_markup<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<EditEphemeralMessageReplyMarkup>
    where
        C: Into<Recipient>;

    /// Deletes an ephemeral message (`deleteEphemeralMessage`).
    fn delete_ephemeral_message<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<DeleteEphemeralMessage>
    where
        C: Into<Recipient>;

    /// Streams or updates a native message draft in a private chat (`sendMessageDraft`).
    fn send_message_draft(
        &self,
        chat_id: ChatId,
        draft_id: DraftId,
    ) -> RawRequest<SendMessageDraft>;

    /// Sets or clears a regular member's tag (`setChatMemberTag`).
    fn set_chat_member_tag<C>(&self, chat_id: C, user_id: UserId) -> RawRequest<SetChatMemberTag>
    where
        C: Into<Recipient>;

    /// Fetches `getChatMember` preserving Bot API 9.5+ `tag` and `can_manage_tags`.
    fn get_chat_member_ext<C>(&self, chat_id: C, user_id: UserId) -> RawRequest<GetChatMemberExt>
    where
        C: Into<Recipient>;
}

impl BotApi10Ext for StyledBot {
    fn send_ephemeral_message<T>(
        &self,
        ephemeral: EphemeralMessageParameters,
        text: T,
    ) -> RawRequest<SendEphemeralMessage>
    where
        T: Into<String>,
    {
        RawRequest::new(
            self.raw().clone(),
            SendEphemeralMessage::new(ephemeral, text),
            self.request_timeout(),
            Some(self.styling_context()),
            true,
        )
    }

    fn edit_ephemeral_message_text<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<EditEphemeralMessageText>
    where
        C: Into<Recipient>,
    {
        RawRequest::new(
            self.raw().clone(),
            EditEphemeralMessageText::new(chat_id, receiver_user_id, ephemeral_message_id),
            self.request_timeout(),
            Some(self.styling_context()),
            true,
        )
    }

    fn edit_ephemeral_message_caption<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<EditEphemeralMessageCaption>
    where
        C: Into<Recipient>,
    {
        RawRequest::new(
            self.raw().clone(),
            EditEphemeralMessageCaption::new(chat_id, receiver_user_id, ephemeral_message_id),
            self.request_timeout(),
            Some(self.styling_context()),
            true,
        )
    }

    fn edit_ephemeral_message_reply_markup<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<EditEphemeralMessageReplyMarkup>
    where
        C: Into<Recipient>,
    {
        RawRequest::new(
            self.raw().clone(),
            EditEphemeralMessageReplyMarkup::new(chat_id, receiver_user_id, ephemeral_message_id),
            self.request_timeout(),
            Some(self.styling_context()),
            true,
        )
    }

    fn delete_ephemeral_message<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<DeleteEphemeralMessage>
    where
        C: Into<Recipient>,
    {
        RawRequest::new(
            self.raw().clone(),
            DeleteEphemeralMessage::new(chat_id, receiver_user_id, ephemeral_message_id),
            self.request_timeout(),
            None,
            false,
        )
    }

    fn send_message_draft(
        &self,
        chat_id: ChatId,
        draft_id: DraftId,
    ) -> RawRequest<SendMessageDraft> {
        RawRequest::new(
            self.raw().clone(),
            SendMessageDraft::new(chat_id, draft_id),
            self.request_timeout(),
            None,
            false,
        )
    }

    fn set_chat_member_tag<C>(&self, chat_id: C, user_id: UserId) -> RawRequest<SetChatMemberTag>
    where
        C: Into<Recipient>,
    {
        RawRequest::new(
            self.raw().clone(),
            SetChatMemberTag::new(chat_id, user_id),
            self.request_timeout(),
            None,
            false,
        )
    }

    fn get_chat_member_ext<C>(&self, chat_id: C, user_id: UserId) -> RawRequest<GetChatMemberExt>
    where
        C: Into<Recipient>,
    {
        RawRequest::new(
            self.raw().clone(),
            GetChatMemberExt::new(chat_id, user_id),
            self.request_timeout(),
            None,
            false,
        )
    }
}

impl BotApi10Ext for TgRaw {
    fn send_ephemeral_message<T>(
        &self,
        ephemeral: EphemeralMessageParameters,
        text: T,
    ) -> RawRequest<SendEphemeralMessage>
    where
        T: Into<String>,
    {
        RawRequest::new(
            self.clone(),
            SendEphemeralMessage::new(ephemeral, text),
            DEFAULT_REQUEST_TIMEOUT,
            None,
            false,
        )
    }

    fn edit_ephemeral_message_text<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<EditEphemeralMessageText>
    where
        C: Into<Recipient>,
    {
        RawRequest::new(
            self.clone(),
            EditEphemeralMessageText::new(chat_id, receiver_user_id, ephemeral_message_id),
            DEFAULT_REQUEST_TIMEOUT,
            None,
            false,
        )
    }

    fn edit_ephemeral_message_caption<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<EditEphemeralMessageCaption>
    where
        C: Into<Recipient>,
    {
        RawRequest::new(
            self.clone(),
            EditEphemeralMessageCaption::new(chat_id, receiver_user_id, ephemeral_message_id),
            DEFAULT_REQUEST_TIMEOUT,
            None,
            false,
        )
    }

    fn edit_ephemeral_message_reply_markup<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<EditEphemeralMessageReplyMarkup>
    where
        C: Into<Recipient>,
    {
        RawRequest::new(
            self.clone(),
            EditEphemeralMessageReplyMarkup::new(chat_id, receiver_user_id, ephemeral_message_id),
            DEFAULT_REQUEST_TIMEOUT,
            None,
            false,
        )
    }

    fn delete_ephemeral_message<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<DeleteEphemeralMessage>
    where
        C: Into<Recipient>,
    {
        RawRequest::new(
            self.clone(),
            DeleteEphemeralMessage::new(chat_id, receiver_user_id, ephemeral_message_id),
            DEFAULT_REQUEST_TIMEOUT,
            None,
            false,
        )
    }

    fn send_message_draft(
        &self,
        chat_id: ChatId,
        draft_id: DraftId,
    ) -> RawRequest<SendMessageDraft> {
        RawRequest::new(
            self.clone(),
            SendMessageDraft::new(chat_id, draft_id),
            DEFAULT_REQUEST_TIMEOUT,
            None,
            false,
        )
    }

    fn set_chat_member_tag<C>(&self, chat_id: C, user_id: UserId) -> RawRequest<SetChatMemberTag>
    where
        C: Into<Recipient>,
    {
        RawRequest::new(
            self.clone(),
            SetChatMemberTag::new(chat_id, user_id),
            DEFAULT_REQUEST_TIMEOUT,
            None,
            false,
        )
    }

    fn get_chat_member_ext<C>(&self, chat_id: C, user_id: UserId) -> RawRequest<GetChatMemberExt>
    where
        C: Into<Recipient>,
    {
        RawRequest::new(
            self.clone(),
            GetChatMemberExt::new(chat_id, user_id),
            DEFAULT_REQUEST_TIMEOUT,
            None,
            false,
        )
    }
}

#[cfg(feature = "throttle")]
impl<B: BotApi10Ext> BotApi10Ext for teloxide::adaptors::Throttle<B> {
    fn send_ephemeral_message<T>(
        &self,
        ephemeral: EphemeralMessageParameters,
        text: T,
    ) -> RawRequest<SendEphemeralMessage>
    where
        T: Into<String>,
    {
        self.inner().send_ephemeral_message(ephemeral, text)
    }

    fn edit_ephemeral_message_text<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<EditEphemeralMessageText>
    where
        C: Into<Recipient>,
    {
        self.inner()
            .edit_ephemeral_message_text(chat_id, receiver_user_id, ephemeral_message_id)
    }

    fn edit_ephemeral_message_caption<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<EditEphemeralMessageCaption>
    where
        C: Into<Recipient>,
    {
        self.inner()
            .edit_ephemeral_message_caption(chat_id, receiver_user_id, ephemeral_message_id)
    }

    fn edit_ephemeral_message_reply_markup<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<EditEphemeralMessageReplyMarkup>
    where
        C: Into<Recipient>,
    {
        self.inner().edit_ephemeral_message_reply_markup(
            chat_id,
            receiver_user_id,
            ephemeral_message_id,
        )
    }

    fn delete_ephemeral_message<C>(
        &self,
        chat_id: C,
        receiver_user_id: UserId,
        ephemeral_message_id: EphemeralMessageId,
    ) -> RawRequest<DeleteEphemeralMessage>
    where
        C: Into<Recipient>,
    {
        self.inner()
            .delete_ephemeral_message(chat_id, receiver_user_id, ephemeral_message_id)
    }

    fn send_message_draft(
        &self,
        chat_id: ChatId,
        draft_id: DraftId,
    ) -> RawRequest<SendMessageDraft> {
        self.inner().send_message_draft(chat_id, draft_id)
    }

    fn set_chat_member_tag<C>(&self, chat_id: C, user_id: UserId) -> RawRequest<SetChatMemberTag>
    where
        C: Into<Recipient>,
    {
        self.inner().set_chat_member_tag(chat_id, user_id)
    }

    fn get_chat_member_ext<C>(&self, chat_id: C, user_id: UserId) -> RawRequest<GetChatMemberExt>
    where
        C: Into<Recipient>,
    {
        self.inner().get_chat_member_ext(chat_id, user_id)
    }
}
