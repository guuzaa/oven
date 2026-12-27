//! Historical workspace deltas. These never form part of a provider message.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

pub type ChangeIndex = Arc<BTreeMap<usize, Arc<TurnChanges>>>;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TurnChanges {
    pub id: String,
    /// Span ending at this message, including inputs delivered mid-turn.
    /// A relative length survives history paging and archive rebasing.
    #[serde(default)]
    pub message_count: usize,
    /// Only a prefix of this execution remains. Its tool history may be
    /// displayed, but the original manifest and undo proofs do not apply.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    pub files: usize,
    pub added: usize,
    pub removed: usize,
    pub uncounted: usize,
    pub incomplete: Option<Incomplete>,
    /// Only ephemeral sessions carry the body inline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline: Option<Arc<[ChangedFile]>>,
}

impl TurnChanges {
    /// Older records have no span. The last message index is page-local.
    pub fn first_message(&self, last: usize) -> Option<usize> {
        last.checked_sub(self.message_count.checked_sub(1)?)
    }

    /// Keep just the span when a history cut falls inside a measured turn.
    pub fn retained_prefix(&self, removed: usize) -> Option<Arc<Self>> {
        (removed > 0 && removed < self.message_count).then(|| {
            Arc::new(Self {
                message_count: self.message_count - removed,
                truncated: true,
                ..Self::default()
            })
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Incomplete {
    Limit,
    Unreadable,
    Unsupported,
    ScanFailed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChangedFile {
    pub path: String,
    pub kind: ChangeKind,
    pub lines: Option<(usize, usize)>,
    pub preview: Option<String>,
    /// Binds an exact end-of-turn file and its validated undo draft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_fingerprint: Option<[u8; 32]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}
