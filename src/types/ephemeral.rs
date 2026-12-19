//! Bot API 10.2–10.5 ephemeral message types (`EphemeralMessageParameters`, `EphemeralMessageId`,
//! `SentEphemeralMessage`).

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};
use teloxide::types::{CallbackQueryId, MessageId, User, UserId};

/// Unique identifier of an ephemeral message within a chat (Bot API 10.2+).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EphemeralMessageId(pub i32);

impl fmt::Display for EphemeralMessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Bot API 10.2–10.5 `EphemeralMessageParameters` for `sendMessage` and media sends.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EphemeralMessageParameters {
    /// Identifier of the user who will receive the ephemeral message; required unless
    /// the message is sent as an ephemeral reply to a callback query.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receiver_user_id: Option<UserId>,

    /// Identifier of the callback query that triggered the message, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_query_id: Option<CallbackQueryId>,

    /// Pass `true` if the ephemeral message must replace the original message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replace_callback_query_message: Option<bool>,
}

impl EphemeralMessageParameters {
    /// Targets a specific user in a group/supergroup.
    pub const fn for_user(receiver_user_id: UserId) -> Self {
        Self {
            receiver_user_id: Some(receiver_user_id),
            callback_query_id: None,
            replace_callback_query_message: None,
        }
    }

    /// Sends an ephemeral reply to a callback query (visible only to the user who pressed the button).
    pub fn for_callback_query(callback_query_id: impl Into<CallbackQueryId>) -> Self {
        Self {
            receiver_user_id: None,
            callback_query_id: Some(callback_query_id.into()),
            replace_callback_query_message: None,
        }
    }

    pub const fn receiver_user_id(mut self, receiver_user_id: UserId) -> Self {
        self.receiver_user_id = Some(receiver_user_id);
        self
    }

    pub fn callback_query_id(mut self, callback_query_id: impl Into<CallbackQueryId>) -> Self {
        self.callback_query_id = Some(callback_query_id.into());
        self
    }

    pub const fn replace_callback_query_message(mut self, replace: bool) -> Self {
        self.replace_callback_query_message = Some(replace);
        self
    }
}

fn deserialize_message_id_int<'de, D>(deserializer: D) -> Result<MessageId, D::Error>
where
    D: Deserializer<'de>,
{
    i32::deserialize(deserializer).map(MessageId)
}

/// Result returned by `sendMessage` when `ephemeral_message_parameters` is supplied.
///
/// In Bot API 10.5, a true ephemeral message returns `message_id: 0` alongside
/// `ephemeral_message_id: Some(id)` and `receiver_user: Some(user)`.
#[derive(Debug, Clone, Deserialize)]
pub struct SentEphemeralMessage {
    #[serde(
        default = "zero_message_id",
        deserialize_with = "deserialize_message_id_int"
    )]
    pub message_id: MessageId,
    #[serde(default)]
    pub ephemeral_message_id: Option<EphemeralMessageId>,
    #[serde(default)]
    pub receiver_user: Option<User>,
}

const fn zero_message_id() -> MessageId {
    MessageId(0)
}

impl SentEphemeralMessage {
    /// Returns `true` when Telegram delivered an ephemeral message (`ephemeral_message_id` is set).
    pub const fn is_ephemeral(&self) -> bool {
        self.ephemeral_message_id.is_some()
    }
}
