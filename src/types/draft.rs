//! Bot API 10.5 native draft / streaming identifier (`sendMessageDraft`).

use std::fmt;
use std::num::{NonZeroI32, NonZeroI64};

use serde::{Deserialize, Serialize};
use teloxide::types::MessageId;

/// Non-zero identifier of a streamed message draft (`sendMessageDraft.draft_id`).
///
/// Changes to drafts with the same `DraftId` are animated by Telegram clients;
/// a different `DraftId` replaces the draft without animation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DraftId(pub NonZeroI64);

impl DraftId {
    /// Creates a `DraftId` from a raw `i64`, returning `None` if `raw == 0`.
    pub const fn new(raw: i64) -> Option<Self> {
        match NonZeroI64::new(raw) {
            Some(nz) => Some(Self(nz)),
            None => None,
        }
    }

    /// Underlying non-zero integer value.
    pub const fn get(self) -> i64 {
        self.0.get()
    }
}

impl fmt::Display for DraftId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<NonZeroI64> for DraftId {
    fn from(value: NonZeroI64) -> Self {
        Self(value)
    }
}

impl From<NonZeroI32> for DraftId {
    fn from(value: NonZeroI32) -> Self {
        Self(NonZeroI64::from(value))
    }
}

impl TryFrom<i64> for DraftId {
    type Error = ();

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        Self::new(value).ok_or(())
    }
}

impl TryFrom<MessageId> for DraftId {
    type Error = ();

    fn try_from(value: MessageId) -> Result<Self, Self::Error> {
        Self::new(i64::from(value.0)).ok_or(())
    }
}
