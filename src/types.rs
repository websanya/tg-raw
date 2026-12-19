//! Teloxide-idiomatic Bot API 10.2–10.5 types designed for 1-to-1 upstreaming to `teloxide-core`.

mod chat_member;
mod draft;
mod ephemeral;

pub use chat_member::{ChatMemberExt, ChatMemberTagInfo};
pub use draft::DraftId;
pub use ephemeral::{EphemeralMessageId, EphemeralMessageParameters, SentEphemeralMessage};
pub use teloxide::types::{
    BusinessConnectionId, CallbackQueryId, ChatId, ChatMember, ChatMemberKind, EffectId,
    InlineKeyboardButton, InlineKeyboardMarkup, LinkPreviewOptions, MessageEntity, MessageId,
    ParseMode, Recipient, ReplyMarkup, ReplyParameters, ThreadId, True, User, UserId,
};
