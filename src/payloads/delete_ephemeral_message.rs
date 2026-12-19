use serde::Serialize;

use crate::types::{EphemeralMessageId, Recipient, True, UserId};

impl_payload! {
    /// Bot API 10.2–10.5 `deleteEphemeralMessage`.
    #[derive(Debug, PartialEq, Eq, Hash, Clone, Serialize)]
    pub DeleteEphemeralMessage (DeleteEphemeralMessageSetters) = "deleteEphemeralMessage" => True {
        required {
            pub chat_id: Recipient [into],
            pub receiver_user_id: UserId,
            pub ephemeral_message_id: EphemeralMessageId,
        }
    }
}
