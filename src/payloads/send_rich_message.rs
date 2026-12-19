use serde::Serialize;

use crate::types::{
    EffectId, EphemeralMessageParameters, InputRichMessage, Recipient, ReplyMarkup,
    ReplyParameters, SentEphemeralMessage, ThreadId,
};

impl_payload! {
    /// Bot API 10.x `sendRichMessage` (supports both public and ephemeral rich messages).
    ///
    /// Returns [`SentEphemeralMessage`], which decodes both regular `Message` responses
    /// (`message_id` set, `ephemeral_message_id: None`) and ephemeral responses
    /// (`ephemeral_message_id: Some(...)`).
    #[derive(Debug, PartialEq, Clone, Serialize)]
    pub SendRichMessage (SendRichMessageSetters) = "sendRichMessage" => SentEphemeralMessage {
        required {
            pub rich_message: InputRichMessage,
        }
        optional {
            pub chat_id: Recipient [into],
            pub message_thread_id: ThreadId,
            pub ephemeral_message_parameters: EphemeralMessageParameters,
            pub disable_notification: bool,
            pub protect_content: bool,
            pub message_effect_id: EffectId,
            pub reply_parameters: ReplyParameters,
            pub reply_markup: ReplyMarkup [into],
        }
    }
}
