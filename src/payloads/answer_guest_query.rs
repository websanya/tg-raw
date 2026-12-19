use serde::Serialize;
use teloxide::types::InlineQueryResult;

use crate::types::SentGuestMessage;

impl_payload! {
    /// Bot API 10.x `answerGuestQuery` for replying to a `guest_message` update.
    #[derive(Debug, Clone, Serialize)]
    pub AnswerGuestQuery (AnswerGuestQuerySetters) = "answerGuestQuery" => SentGuestMessage {
        required {
            pub guest_query_id: String [into],
            pub result: InlineQueryResult,
        }
    }
}
