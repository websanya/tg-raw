//! Bot API 9.5+ `ChatMember` extension exposing `tag` and `can_manage_tags`
//! without losing typed `teloxide::types::ChatMember` fields.

use serde::{Deserialize, Deserializer};
use serde_json::Value;
use teloxide::types::{ChatMember, ChatMemberKind};

/// Compact tag/permission summary extracted from [`ChatMemberExt`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatMemberTagInfo {
    pub tag: Option<String>,
    pub can_manage_tags: bool,
    pub can_be_edited: Option<bool>,
    pub custom_title: Option<String>,
}

/// Extended `getChatMember` response carrying Bot API 9.5+ `tag` and `can_manage_tags`
/// alongside the standard [`teloxide::types::ChatMember`].
///
/// Deserializes in two steps via `serde_json::Value` to avoid `#[serde(flatten)]`
/// pitfalls on `ChatMember`'s internally-tagged `kind` enum.
#[derive(Debug, Clone)]
pub struct ChatMemberExt {
    pub member: ChatMember,
    tag: Option<String>,
    can_manage_tags: bool,
}

impl<'de> Deserialize<'de> for ChatMemberExt {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = Value::deserialize(deserializer)?;
        let tag = raw
            .get("tag")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let can_manage_tags = raw
            .get("can_manage_tags")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let member: ChatMember = serde_json::from_value(raw).map_err(serde::de::Error::custom)?;
        Ok(Self {
            member,
            tag,
            can_manage_tags,
        })
    }
}

impl ChatMemberExt {
    /// Trimmed non-empty member tag (for regular or restricted members), if set.
    pub fn tag(&self) -> Option<&str> {
        self.tag.as_deref()
    }

    /// True if the member is the group owner or an administrator with `can_manage_tags`.
    pub fn can_manage_tags(&self) -> bool {
        self.member.is_owner() || self.can_manage_tags
    }

    /// True if the member is an administrator or the group owner.
    pub fn is_privileged(&self) -> bool {
        self.member.is_privileged()
    }

    /// True if the user is currently a member of the chat (excludes `Left`, `Banned`,
    /// and `Restricted { is_member: false }`).
    pub fn is_present(&self) -> bool {
        self.member.is_present()
    }

    /// `can_be_edited` flag for administrators (`None` for non-admins).
    pub fn can_be_edited(&self) -> Option<bool> {
        match &self.member.kind {
            ChatMemberKind::Administrator(admin) => Some(admin.can_be_edited),
            _ => None,
        }
    }

    /// Custom title for owners and administrators (`None` for regular members).
    pub fn custom_title(&self) -> Option<&str> {
        self.member.custom_title()
    }

    /// Compact summary of tag/title/permission fields.
    pub fn tag_info(&self) -> ChatMemberTagInfo {
        ChatMemberTagInfo {
            tag: self.tag.clone(),
            can_manage_tags: self.can_manage_tags(),
            can_be_edited: self.can_be_edited(),
            custom_title: self.custom_title().map(str::to_owned),
        }
    }
}
