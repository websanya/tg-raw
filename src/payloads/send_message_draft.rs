use serde::Serialize;

use crate::types::{ChatId, DraftId, MessageEntity, ParseMode, ThreadId, True};

impl_payload! {
    /// Bot API 10.5 `sendMessageDraft` (private chats only).
    ///
    /// Passing `.text("")` displays Telegram's native `"Thinking..."` placeholder until
    /// replaced by streamed chunks or persisted via `sendMessage`.
    #[derive(Debug, PartialEq, Eq, Hash, Clone, Serialize)]
    pub SendMessageDraft (SendMessageDraftSetters) = "sendMessageDraft" => True {
        required {
            pub chat_id: ChatId,
            pub draft_id: DraftId,
        }
        optional {
            pub message_thread_id: ThreadId,
            pub text: String [into],
            pub parse_mode: ParseMode,
            pub entities: Vec<MessageEntity> [collect],
            /// Pass `true` to show a Stop button (`stopped_message_generation` update).
            pub can_stop: bool,
            /// Pass `true` to keep the partial draft visible when the user presses Stop.
            pub keep_on_stop: bool,
        }
    }
}
