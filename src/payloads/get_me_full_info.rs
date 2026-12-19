use serde::Serialize;

use crate::types::BotFullInfo;

impl_payload! {
    /// Bot API 10.5 `getMe` returning [`BotFullInfo`] with all capability flags.
    #[derive(Debug, PartialEq, Eq, Clone, Default, Serialize)]
    pub GetMeFullInfo (GetMeFullInfoSetters) = "getMe" => BotFullInfo {
        required {}
    }
}
