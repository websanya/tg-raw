//! Teloxide-idiomatic Bot API 9.2–10.5 request payloads and setter traits.
//!
//! Each payload mirrors `teloxide-core`'s generated `payloads/*.rs` modules so
//! types and builders can be upstreamed directly into `teloxide-core`.

#[macro_use]
mod macros;

mod answer_guest_query;
mod delete_ephemeral_message;
mod edit_ephemeral_message_caption;
mod edit_ephemeral_message_reply_markup;
mod edit_ephemeral_message_text;
#[cfg(feature = "rich")]
mod edit_rich_message_text;
mod get_chat_member_ext;
mod get_me_full_info;
mod send_ephemeral_message;
mod send_message_draft;
mod send_poll_ext;
#[cfg(feature = "rich")]
mod send_rich_message;
mod set_chat_member_tag;
mod set_my_commands_ext;
mod set_my_settings;
pub mod setters;

pub use answer_guest_query::{AnswerGuestQuery, AnswerGuestQuerySetters};
pub use delete_ephemeral_message::{DeleteEphemeralMessage, DeleteEphemeralMessageSetters};
pub use edit_ephemeral_message_caption::{
    EditEphemeralMessageCaption, EditEphemeralMessageCaptionSetters,
};
pub use edit_ephemeral_message_reply_markup::{
    EditEphemeralMessageReplyMarkup, EditEphemeralMessageReplyMarkupSetters,
};
pub use edit_ephemeral_message_text::{EditEphemeralMessageText, EditEphemeralMessageTextSetters};
#[cfg(feature = "rich")]
pub use edit_rich_message_text::{EditRichMessageText, EditRichMessageTextSetters};
pub use get_chat_member_ext::{GetChatMemberExt, GetChatMemberExtSetters};
pub use get_me_full_info::{GetMeFullInfo, GetMeFullInfoSetters};
pub use send_ephemeral_message::{SendEphemeralMessage, SendEphemeralMessageSetters};
pub use send_message_draft::{SendMessageDraft, SendMessageDraftSetters};
pub use send_poll_ext::{SendPollExt, SendPollExtSetters};
#[cfg(feature = "rich")]
pub use send_rich_message::{SendRichMessage, SendRichMessageSetters};
pub use set_chat_member_tag::{SetChatMemberTag, SetChatMemberTagSetters};
pub use set_my_commands_ext::{SetMyCommandsExt, SetMyCommandsExtSetters};
pub use set_my_settings::{SetMySettings, SetMySettingsSetters};
