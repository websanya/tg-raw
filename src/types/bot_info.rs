use serde::{Deserialize, Serialize};
use teloxide::types::UserId;

/// Bot API 10.5 `BotFullInfo` returned by `getMe`.
///
/// Newer capability flags default to `false` so responses from older Bot API
/// servers deserialize cleanly without failing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotFullInfo {
    pub id: UserId,
    #[serde(default = "default_true")]
    pub is_bot: bool,
    pub first_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_usernames: Vec<String>,
    #[serde(default)]
    pub can_join_groups: bool,
    #[serde(default)]
    pub can_read_all_group_messages: bool,
    #[serde(default)]
    pub supports_guest_queries: bool,
    #[serde(default)]
    pub supports_inline_queries: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_query_placeholder: Option<String>,
    #[serde(default)]
    pub needs_inline_query_location: bool,
    #[serde(default)]
    pub can_connect_to_business: bool,
    #[serde(default)]
    pub has_main_web_app: bool,
    #[serde(default)]
    pub has_topics_enabled: bool,
    #[serde(default)]
    pub allows_users_to_create_topics: bool,
    #[serde(default)]
    pub has_topic_sidebar: bool,
    #[serde(default)]
    pub can_manage_bots: bool,
    #[serde(default)]
    pub supports_join_request_queries: bool,
}

const fn default_true() -> bool {
    true
}
