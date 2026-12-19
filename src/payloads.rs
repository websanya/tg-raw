//! Teloxide-idiomatic Bot API 10.2–10.5 request payloads and setter traits.
//!
//! Each payload mirrors `teloxide-core`'s generated `payloads/*.rs` modules so
//! types and builders can be upstreamed directly into `teloxide-core`.

#[macro_use]
mod macros;

mod delete_ephemeral_message;
mod edit_ephemeral_message_caption;
mod edit_ephemeral_message_reply_markup;
mod edit_ephemeral_message_text;
mod get_chat_member_ext;
mod send_ephemeral_message;
mod send_message_draft;
mod set_chat_member_tag;
pub mod setters;

pub use delete_ephemeral_message::{DeleteEphemeralMessage, DeleteEphemeralMessageSetters};
pub use edit_ephemeral_message_caption::{
    EditEphemeralMessageCaption, EditEphemeralMessageCaptionSetters,
};
pub use edit_ephemeral_message_reply_markup::{
    EditEphemeralMessageReplyMarkup, EditEphemeralMessageReplyMarkupSetters,
};
pub use edit_ephemeral_message_text::{EditEphemeralMessageText, EditEphemeralMessageTextSetters};
pub use get_chat_member_ext::{GetChatMemberExt, GetChatMemberExtSetters};
pub use send_ephemeral_message::{SendEphemeralMessage, SendEphemeralMessageSetters};
pub use send_message_draft::{SendMessageDraft, SendMessageDraftSetters};
pub use set_chat_member_tag::{SetChatMemberTag, SetChatMemberTagSetters};
