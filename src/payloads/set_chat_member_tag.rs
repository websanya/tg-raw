use serde::Serialize;

use crate::types::{Recipient, True, UserId};

impl_payload! {
    /// Bot API 9.5+ `setChatMemberTag` (regular/restricted group members).
    ///
    /// Omitting `tag` or passing `.tag("")` clears the member's tag.
    #[derive(Debug, PartialEq, Eq, Hash, Clone, Serialize)]
    pub SetChatMemberTag (SetChatMemberTagSetters) = "setChatMemberTag" => True {
        required {
            pub chat_id: Recipient [into],
            pub user_id: UserId,
        }
        optional {
            /// New tag for the member (0–16 characters, emoji are not allowed).
            pub tag: String [into],
        }
    }
}
