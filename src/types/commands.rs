use serde::{Deserialize, Serialize};

/// Bot API 10.2+ `BotCommand` with optional `is_ephemeral` hint.
///
/// When `is_ephemeral` is `Some(true)`, supporting Telegram clients execute the
/// command privately in groups without cluttering the public chat history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotCommandExt {
    pub command: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_ephemeral: Option<bool>,
}

impl BotCommandExt {
    pub fn new(command: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            description: description.into(),
            is_ephemeral: None,
        }
    }

    pub fn ephemeral(mut self, is_ephemeral: bool) -> Self {
        self.is_ephemeral = if is_ephemeral { Some(true) } else { None };
        self
    }

    /// Returns a copy with `is_ephemeral` cleared (used for Bot API <10.2 fallback).
    pub fn without_ephemeral(&self) -> Self {
        Self {
            command: self.command.clone(),
            description: self.description.clone(),
            is_ephemeral: None,
        }
    }
}

impl From<teloxide::types::BotCommand> for BotCommandExt {
    fn from(cmd: teloxide::types::BotCommand) -> Self {
        Self {
            command: cmd.command,
            description: cmd.description,
            is_ephemeral: None,
        }
    }
}
