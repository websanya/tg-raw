use serde::Serialize;

use crate::types::{EphemeralMessageId, InlineKeyboardMarkup, Recipient, True, UserId};

impl_payload! {
    /// Bot API 10.2–10.5 `editEphemeralMessageReplyMarkup`.
    #[derive(Debug, PartialEq, Eq, Hash, Clone, Serialize)]
    pub EditEphemeralMessageReplyMarkup (EditEphemeralMessageReplyMarkupSetters) = "editEphemeralMessageReplyMarkup" => True {
        required {
            pub chat_id: Recipient [into],
            pub receiver_user_id: UserId,
            pub ephemeral_message_id: EphemeralMessageId,
        }
        optional {
            pub reply_markup: InlineKeyboardMarkup,
        }
    }
}
