//! Teloxide-idiomatic Bot API 9.2–10.5 types designed for 1-to-1 upstreaming to `teloxide-core`.

mod bot_info;
mod chat_member;
mod commands;
mod draft;
mod ephemeral;
mod polls;
#[cfg(feature = "rich")]
mod rich;
mod updates;

pub use bot_info::BotFullInfo;
pub use chat_member::{ChatMemberExt, ChatMemberTagInfo};
pub use commands::BotCommandExt;
pub use draft::DraftId;
pub use ephemeral::{EphemeralMessageId, EphemeralMessageParameters, SentEphemeralMessage};
pub use polls::InputPollOptionExt;
#[cfg(feature = "rich")]
pub use rich::{
    InputRichBlock, InputRichMessage, RichBlockTableCell, RichMessageButton, RichText,
    RichTextNode, TableAlign, TableColumn, TableSpec, TableValign,
};
pub use teloxide::types::{
    BotCommandScope, BusinessConnectionId, CallbackQueryId, Chat, ChatId, ChatMember,
    ChatMemberKind, CopyTextButton, EffectId, InlineKeyboardButton, InlineKeyboardMarkup,
    InlineQueryResult, LinkPreviewOptions, Message, MessageEntity, MessageId, ParseMode, PollType,
    Recipient, ReplyMarkup, ReplyParameters, ThreadId, True, User, UserId,
};
pub use updates::{
    GuestMessage, MessageGenerationStopped, SentGuestMessage, extract_guest_message,
    extract_guest_message_from_value, extract_stopped_message_generation,
    extract_stopped_message_generation_from_value,
};
