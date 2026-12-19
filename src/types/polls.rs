use serde::{Deserialize, Serialize};
use teloxide::types::{MessageEntity, ParseMode};

/// Bot API 10.x `InputPollOption` with optional `text_parse_mode` and `text_entities`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputPollOptionExt {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_parse_mode: Option<ParseMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_entities: Option<Vec<MessageEntity>>,
}

impl InputPollOptionExt {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            text_parse_mode: None,
            text_entities: None,
        }
    }

    pub fn parse_mode(mut self, mode: ParseMode) -> Self {
        self.text_parse_mode = Some(mode);
        self
    }
}

impl From<String> for InputPollOptionExt {
    fn from(text: String) -> Self {
        Self::new(text)
    }
}

impl From<&str> for InputPollOptionExt {
    fn from(text: &str) -> Self {
        Self::new(text)
    }
}
