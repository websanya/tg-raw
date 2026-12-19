use serde::{Deserialize, Serialize};
use serde_json::Value;
use teloxide::types::{Chat, MessageId, ThreadId, Update, UpdateKind, User};

use crate::types::DraftId;

/// Bot API 10.x `Update.guest_message` extracted from a raw update payload.
///
/// Telegram delivers guest mentions as a `Message` carrying `guest_query_id`.
/// Because `teloxide 0.17`'s `UpdateKind` does not yet have a `GuestMessage`
/// variant, [`extract_guest_message`] reads it from `UpdateKind::Error(raw)`
/// produced by [`crate::parse_update_tolerant`] / [`crate::recover_update`].
#[derive(Debug, Clone)]
pub struct GuestMessage {
    pub guest_query_id: String,
    pub text: Option<String>,
    pub caption: Option<String>,
    pub from: Option<User>,
    pub chat: Option<Chat>,
    pub message_id: Option<MessageId>,
    pub raw: Value,
}

impl GuestMessage {
    /// Returns the user's text or caption payload, trimmed.
    pub fn query_text(&self) -> &str {
        self.text
            .as_deref()
            .or(self.caption.as_deref())
            .unwrap_or("")
            .trim()
    }
}

/// Bot API 10.x `SentGuestMessage` returned by `answerGuestQuery`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentGuestMessage {
    pub inline_message_id: String,
}

/// Bot API 10.x `MessageGenerationStopped` delivered in `Update.stopped_message_generation`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageGenerationStopped {
    pub chat: Chat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_thread_id: Option<ThreadId>,
    pub draft_id: i64,
}

impl MessageGenerationStopped {
    pub fn draft_id(&self) -> Option<DraftId> {
        DraftId::new(self.draft_id)
    }
}

/// Extracts a Bot API 10.x `guest_message` from a `teloxide::types::Update`.
///
/// Works when the update fell through to `UpdateKind::Error(raw)` (which is how
/// `teloxide 0.17` surfaces unknown update variants).
pub fn extract_guest_message(update: &Update) -> Option<GuestMessage> {
    let UpdateKind::Error(raw) = &update.kind else {
        return None;
    };
    extract_guest_message_from_value(raw)
}

/// Extracts a Bot API 10.x `guest_message` directly from a raw Update JSON object.
pub fn extract_guest_message_from_value(raw: &Value) -> Option<GuestMessage> {
    let msg = raw.get("guest_message")?;
    let guest_query_id = msg
        .get("guest_query_id")
        .and_then(Value::as_str)?
        .to_owned();
    let text = msg.get("text").and_then(Value::as_str).map(str::to_owned);
    let caption = msg
        .get("caption")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let from = msg
        .get("from")
        .and_then(|v| serde_json::from_value::<User>(v.clone()).ok());
    let chat = msg
        .get("chat")
        .and_then(|v| serde_json::from_value::<Chat>(v.clone()).ok());
    let message_id = msg
        .get("message_id")
        .and_then(Value::as_i64)
        .and_then(|id| i32::try_from(id).ok())
        .map(MessageId);
    Some(GuestMessage {
        guest_query_id,
        text,
        caption,
        from,
        chat,
        message_id,
        raw: msg.clone(),
    })
}

/// Extracts a Bot API 10.x `stopped_message_generation` event from a `teloxide::types::Update`.
pub fn extract_stopped_message_generation(update: &Update) -> Option<MessageGenerationStopped> {
    let UpdateKind::Error(raw) = &update.kind else {
        return None;
    };
    extract_stopped_message_generation_from_value(raw)
}

/// Extracts a Bot API 10.x `stopped_message_generation` event from a raw Update JSON object.
pub fn extract_stopped_message_generation_from_value(
    raw: &Value,
) -> Option<MessageGenerationStopped> {
    let event = raw.get("stopped_message_generation")?;
    serde_json::from_value(event.clone()).ok()
}
