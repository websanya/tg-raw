use serde::Serialize;

use crate::types::{
    BusinessConnectionId, EffectId, EphemeralMessageParameters, LinkPreviewOptions, MessageEntity,
    ParseMode, Recipient, ReplyMarkup, ReplyParameters, SentEphemeralMessage, ThreadId,
};

impl_payload! {
    /// Bot API 10.2–10.5 `sendMessage` with `ephemeral_message_parameters`.
    ///
    /// Note: in upstream `teloxide-core`, `ephemeral_message_parameters` will become an
    /// optional field on `SendMessage` itself; this dedicated payload bridges `teloxide 0.17`.
    #[derive(Debug, PartialEq, Eq, Hash, Clone, Serialize)]
    pub SendEphemeralMessage (SendEphemeralMessageSetters) = "sendMessage" => SentEphemeralMessage {
        required {
            /// Ephemeral delivery target (user ID or callback query ID).
            pub ephemeral_message_parameters: EphemeralMessageParameters,
            /// Text of the message to be sent, 1–4096 UTF-16 code units after entity parsing.
            pub text: String [into],
        }
        optional {
            /// Target chat (required when targeting `receiver_user_id`; optional for `callback_query_id`).
            pub chat_id: Recipient [into],
            pub business_connection_id: BusinessConnectionId,
            pub message_thread_id: ThreadId,
            pub parse_mode: ParseMode,
            pub entities: Vec<MessageEntity> [collect],
            pub link_preview_options: LinkPreviewOptions,
            pub disable_notification: bool,
            pub protect_content: bool,
            pub allow_paid_broadcast: bool,
            pub message_effect_id: EffectId,
            pub reply_parameters: ReplyParameters,
            pub reply_markup: ReplyMarkup [into],
        }
    }
}
