use serde::Serialize;

use crate::types::{
    EphemeralMessageId, InlineKeyboardMarkup, MessageEntity, ParseMode, Recipient, True, UserId,
};

impl_payload! {
    /// Bot API 10.2–10.5 `editEphemeralMessageCaption`.
    #[derive(Debug, PartialEq, Eq, Hash, Clone, Serialize)]
    pub EditEphemeralMessageCaption (EditEphemeralMessageCaptionSetters) = "editEphemeralMessageCaption" => True {
        required {
            pub chat_id: Recipient [into],
            pub receiver_user_id: UserId,
            pub ephemeral_message_id: EphemeralMessageId,
        }
        optional {
            pub caption: String [into],
            pub parse_mode: ParseMode,
            pub caption_entities: Vec<MessageEntity> [collect],
            pub show_caption_above_media: bool,
            pub reply_markup: InlineKeyboardMarkup,
        }
    }
}
