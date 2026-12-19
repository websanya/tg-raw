use serde::Serialize;

use crate::types::{ChatMemberExt, Recipient, UserId};

impl_payload! {
    /// Extended `getChatMember` returning [`ChatMemberExt`] with Bot API 9.5+ `tag`
    /// and `can_manage_tags` fields preserved.
    #[derive(Debug, PartialEq, Eq, Hash, Clone, Serialize)]
    pub GetChatMemberExt (GetChatMemberExtSetters) = "getChatMember" => ChatMemberExt {
        required {
            pub chat_id: Recipient [into],
            pub user_id: UserId,
        }
    }
}
