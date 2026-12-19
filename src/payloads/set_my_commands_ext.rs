use serde::Serialize;
use teloxide::types::BotCommandScope;

use crate::types::{BotCommandExt, True};

impl_payload! {
    /// Bot API 10.2+ `setMyCommands` supporting `BotCommand.is_ephemeral`.
    #[derive(Debug, PartialEq, Eq, Clone, Serialize)]
    pub SetMyCommandsExt (SetMyCommandsExtSetters) = "setMyCommands" => True {
        required {
            pub commands: Vec<BotCommandExt> [collect],
        }
        optional {
            pub scope: BotCommandScope,
            pub language_code: String [into],
        }
    }
}
