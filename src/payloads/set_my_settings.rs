use serde::Serialize;

use crate::types::True;

impl_payload! {
    /// Bot API 10.5 `setMySettings` for programmatic bot capability configuration.
    ///
    /// Unspecified fields remain unchanged on Telegram's side.
    #[derive(Debug, PartialEq, Eq, Clone, Default, Serialize)]
    pub SetMySettings (SetMySettingsSetters) = "setMySettings" => True {
        required {}
        optional {
            pub supports_inline_queries: bool,
            pub inline_query_placeholder: String [into],
            pub needs_inline_query_location: bool,
            pub inline_feedback_share_denominator: u32,
            pub can_join_groups: bool,
            pub can_read_all_group_messages: bool,
            pub can_connect_to_business: bool,
            pub can_manage_bots: bool,
            pub supports_guest_queries: bool,
            pub supports_join_request_queries: bool,
            pub has_topics_enabled: bool,
            pub allows_users_to_create_topics: bool,
            pub has_topic_sidebar: bool,
            pub can_communicate_with_bots: bool,
            pub callback_query_mode: String [into],
        }
    }
}
