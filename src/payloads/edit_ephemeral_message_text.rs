use serde::Serialize;

use crate::types::{
    EphemeralMessageId, InlineKeyboardMarkup, LinkPreviewOptions, MessageEntity, ParseMode,
    Recipient, True, UserId,
};

impl_payload! {
    /// Bot API 10.2–10.5 `editEphemeralMessageText`.
    #[derive(Debug, PartialEq, Eq, Hash, Clone, Serialize)]
    pub EditEphemeralMessageText (EditEphemeralMessageTextSetters) = "editEphemeralMessageText" => True {
        required {
            pub chat_id: Recipient [into],
            pub receiver_user_id: UserId,
            pub ephemeral_message_id: EphemeralMessageId,
        }
        optional {
            pub text: String [into],
            pub parse_mode: ParseMode,
            pub entities: Vec<MessageEntity> [collect],
            pub link_preview_options: LinkPreviewOptions,
            pub reply_markup: InlineKeyboardMarkup,
        }
    }
}
