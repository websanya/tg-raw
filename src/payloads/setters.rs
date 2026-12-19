//! Re-exports all payload setter traits anonymously (mirrors `teloxide::payloads::setters`).

pub use super::{
    DeleteEphemeralMessageSetters as _, EditEphemeralMessageCaptionSetters as _,
    EditEphemeralMessageReplyMarkupSetters as _, EditEphemeralMessageTextSetters as _,
    GetChatMemberExtSetters as _, SendEphemeralMessageSetters as _, SendMessageDraftSetters as _,
    SetChatMemberTagSetters as _,
};
