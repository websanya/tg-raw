use serde::Serialize;
use serde_json::Value;

use crate::types::{InlineKeyboardMarkup, InputRichMessage, MessageId, Recipient};

impl_payload! {
    /// Bot API 10.x `editMessageText` updating a message with a `rich_message` payload.
    #[derive(Debug, PartialEq, Clone, Serialize)]
    pub EditRichMessageText (EditRichMessageTextSetters) = "editMessageText" => Value {
        required {
            pub rich_message: InputRichMessage,
        }
        optional {
            pub chat_id: Recipient [into],
            pub message_id: MessageId,
            pub inline_message_id: String [into],
            pub reply_markup: InlineKeyboardMarkup,
        }
    }
}
