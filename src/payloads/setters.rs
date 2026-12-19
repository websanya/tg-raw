//! Re-exports all payload setter traits anonymously (mirrors `teloxide::payloads::setters`).

pub use super::{
    AnswerGuestQuerySetters as _, DeleteEphemeralMessageSetters as _,
    EditEphemeralMessageCaptionSetters as _, EditEphemeralMessageReplyMarkupSetters as _,
    EditEphemeralMessageTextSetters as _, GetChatMemberExtSetters as _, GetMeFullInfoSetters as _,
    SendEphemeralMessageSetters as _, SendMessageDraftSetters as _, SendPollExtSetters as _,
    SetChatMemberTagSetters as _, SetMyCommandsExtSetters as _, SetMySettingsSetters as _,
};
#[cfg(feature = "rich")]
pub use super::{EditRichMessageTextSetters as _, SendRichMessageSetters as _};
