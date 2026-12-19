use serde::Serialize;
use teloxide::types::{
    EffectId, Message, MessageEntity, ParseMode, PollType, Recipient, ReplyMarkup, ReplyParameters,
    ThreadId,
};

use crate::types::InputPollOptionExt;

impl_payload! {
    /// Bot API 10.x `sendPoll` supporting revoting, option shuffling, user-added options,
    /// hidden results until close, multi-answer quizzes (`correct_option_ids`), and descriptions.
    #[derive(Debug, PartialEq, Clone, Serialize)]
    pub SendPollExt (SendPollExtSetters) = "sendPoll" => Message {
        required {
            pub chat_id: Recipient [into],
            pub question: String [into],
            pub options: Vec<InputPollOptionExt> [collect],
        }
        optional {
            pub message_thread_id: ThreadId,
            pub question_parse_mode: ParseMode,
            pub question_entities: Vec<MessageEntity> [collect],
            pub is_anonymous: bool,
            #[serde(rename = "type")]
            pub type_: PollType,
            pub allows_multiple_answers: bool,
            pub allows_revoting: bool,
            pub shuffle_options: bool,
            pub allow_adding_options: bool,
            pub hide_results_until_closes: bool,
            pub correct_option_ids: Vec<u8> [collect],
            pub explanation: String [into],
            pub explanation_parse_mode: ParseMode,
            pub explanation_entities: Vec<MessageEntity> [collect],
            pub open_period: u16,
            pub close_date: i64,
            pub is_closed: bool,
            pub description: String [into],
            pub description_parse_mode: ParseMode,
            pub description_entities: Vec<MessageEntity> [collect],
            pub disable_notification: bool,
            pub protect_content: bool,
            pub message_effect_id: EffectId,
            pub reply_parameters: ReplyParameters,
            pub reply_markup: ReplyMarkup [into],
        }
    }
}
