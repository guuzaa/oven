//! The conversation buffer, and the records it is persisted as.
//!
//! This module owns the message list itself — pushing, rewinding, the last
//! turn's usage, the thinking spans. [`record`](self::record) owns the
//! projection a session file stores.

pub mod record;

use std::{collections::BTreeMap, sync::Arc};

use oven_host::now_ms;
use oven_llm::{ContentBlock, ContextBreakdown, Message, Role, Usage};

use crate::core::subagent::is_notice;
use oven_proto::{
    AGENT_TARGET, ContextArchive, Record, SESSION_FORMAT_VERSION, SessionMeta, ToolCallId,
};

const PROMPT_PREVIEW_CHARS: usize = 220;

type Timestamp = u64;

#[derive(Debug, Default, Clone, Copy)]
struct TurnUsage {
    usage: Usage,
    timestamp: Timestamp,
    breakdown: Option<ContextBreakdown>,
}

#[derive(Debug, Default)]
struct MessageMetadata {
    changes: Option<Arc<oven_proto::TurnChanges>>,
    model: Option<Arc<str>>,
    /// Thinking span (duration in milliseconds, start time).
    thinking: Option<(u64, Timestamp)>,
}

/// Conversation history with API-reported token tracking.
///
/// Usage accounting stores the final provider response of each user turn
/// (`turn_usage`). A single `TokenUsage` record is persisted after the
/// turn's final assistant message.
///
/// The `revision` is bumped whenever the message list is structurally replaced
/// (`clear` / `set_messages_with_records`). The App layer
/// uses this to detect an in-memory reset so it can keep the persisted
/// session store untouched and resume appending after it.
#[derive(Debug)]
pub struct History {
    messages: Vec<(Arc<Message>, Timestamp)>,
    // Legacy records can have usage before the first user message.
    // Count actual user roles independently for suffix projection.
    users: usize,
    turn_usage: Vec<TurnUsage>,
    /// Aligned with messages, kept out of provider requests.
    metadata: Vec<MessageMetadata>,
    // Runtime IDs belong to this exact history. Never serialize them to JSONL.
    tasks: BTreeMap<ToolCallId, (usize, usize)>,
    revision: u64,
    meta: Option<SessionMeta>,
    /// Last prefix that is safe to replay: every assistant tool call has its
    /// result, and usage matches that prefix. A cancelled turn restores it.
    committed: Committed,
}

/// A history prefix that can be sent back to the provider.
#[derive(Debug)]
struct Committed {
    len: usize,
    usage: TurnUsage,
}

impl History {
    pub fn new() -> Self {
        Self {
            messages: Vec::new(),
            users: 0,
            turn_usage: Vec::new(),
            metadata: Vec::new(),
            tasks: BTreeMap::new(),
            revision: 0,
            meta: None,
            committed: Committed {
                len: 0,
                usage: TurnUsage::default(),
            },
        }
    }

    /// Mark the current messages and this turn's usage as safe to replay.
    pub(crate) fn note_committed(&mut self) {
        self.committed = Committed {
            len: self.messages.len(),
            usage: self.turn_usage.last().copied().unwrap_or_default(),
        };
    }

    /// Drop anything recorded after [`note_committed`](Self::note_committed).
    ///
    /// The open step may already have stored its assistant message and
    /// overwritten this turn's usage before its tool calls finished. Restoring
    /// the mark removes that message and puts the previous usage back, so the
    /// transcript has no tool call without a result.
    pub(crate) fn drop_uncommitted(&mut self) {
        let len = self.committed.len;
        if self.messages.len() <= len {
            return;
        }
        let usage = self.committed.usage;
        let old_slots = self.turn_usage.len();
        self.truncate(len);
        let dropped_user = self.turn_usage.len() < old_slots;
        if !dropped_user && let Some(slot) = self.turn_usage.last_mut() {
            *slot = usage;
        }
    }

    pub(crate) fn truncate(&mut self, len: usize) {
        let prefix = self.metadata[len..]
            .iter()
            .enumerate()
            .find_map(|(i, row)| Some((i + 1, row.changes.as_ref()?)))
            .and_then(|(removed, changes)| changes.retained_prefix(removed));
        self.users -= self.messages[len..]
            .iter()
            .filter(|(m, _)| m.role == Role::User)
            .count();
        self.messages.truncate(len);
        self.metadata.truncate(len);
        self.tasks.retain(|_, (message, _)| *message < len);
        if let Some(prefix) = prefix {
            self.record_changes(prefix);
        }
        self.turn_usage.truncate(self.users);
    }

    pub fn push(&mut self, m: Message) {
        self.push_at(m, now_ms(), None);
    }

    pub(crate) fn push_answer(&mut self, message: Message, model: &str) {
        self.push_at(message, now_ms(), Some(model.into()));
    }

    pub(crate) fn record_task(&mut self, call: ToolCallId, ordinal: usize) {
        self.tasks.insert(call, (self.messages.len() - 1, ordinal));
    }

    pub(crate) fn task_position(&self, call: ToolCallId) -> Option<(usize, usize)> {
        self.tasks.get(&call).copied()
    }

    pub(crate) fn retain_tasks(&mut self, mut keep: impl FnMut(ToolCallId) -> bool) {
        self.tasks.retain(|id, _| keep(*id));
    }

    fn push_at(&mut self, m: Message, timestamp: Timestamp, model: Option<Arc<str>>) {
        if m.role == Role::User {
            self.users += 1;
            self.turn_usage.push(TurnUsage::default());
        }
        self.messages.push((Arc::new(m), timestamp));
        self.metadata.push(MessageMetadata {
            model,
            thinking: None,
            changes: None,
        });
    }

    pub fn insert_system(&mut self, m: Message) {
        self.users += usize::from(m.role == Role::User);
        self.messages.insert(0, (Arc::new(m), now_ms()));
        self.metadata.insert(0, MessageMetadata::default());
        for (message, _) in self.tasks.values_mut() {
            *message += 1;
        }
    }

    pub(crate) fn replace(&mut self, mut next: Self) -> Self {
        next.revision = self.revision + 1;
        std::mem::replace(self, next)
    }

    pub fn clear(&mut self) {
        self.revision += 1;
        self.messages.clear();
        self.users = 0;
        self.turn_usage.clear();
        self.metadata.clear();
        self.tasks.clear();
        self.meta = None;
        self.note_committed();
    }

    /// Record the session's workspace root if it is not already known (a
    /// resumed session keeps its original root and creation time).
    ///
    /// The directory the session works in is recorded with it: the root the
    /// app was pointed at, which is the shell's directory when the app was
    /// pointed at none.
    pub fn ensure_session_meta(&mut self, root: String) {
        if self.meta.is_none() {
            self.meta = Some(SessionMeta {
                archive: None,
                title: None,
                working_dir: Some(root.clone()),
                root,
                created_at: now_ms(),
                format_version: SESSION_FORMAT_VERSION,
            });
        }
    }

    fn first_prompt(&self) -> String {
        self.messages()
            .find(|m| m.role == Role::User)
            .and_then(|m| {
                m.content.iter().find_map(|block| match block {
                    ContentBlock::Text { text } if !text.trim().is_empty() => {
                        Some(text.chars().take(PROMPT_PREVIEW_CHARS).collect())
                    }
                    _ => None,
                })
            })
            .unwrap_or_default()
    }

    pub(crate) fn summarized(&self, summary: Message) -> Self {
        let mut next = Self::new();
        if let Some(mut meta) = self.meta.clone() {
            let archive = meta.archive.get_or_insert_with(|| ContextArchive {
                segments: 0,
                first_prompt: self.first_prompt(),
            });
            archive.segments = archive.segments.saturating_add(1);
            meta.format_version = SESSION_FORMAT_VERSION;
            next.meta = Some(meta);
        }
        next.push(summary);
        next.note_committed();
        next
    }

    pub fn session_meta(&self) -> Option<&SessionMeta> {
        self.meta.as_ref()
    }

    /// Replace the entire history from a persisted session: messages and the
    /// `TokenUsage` records that follow each turn's final assistant message.
    /// If a turn carries several usage records (legacy files), the last one is
    /// used.
    pub fn set_messages_with_records(&mut self, records: Vec<Record>) {
        self.clear();
        for record in records {
            match record {
                Record::Message {
                    timestamp,
                    message,
                    model,
                } => self.push_at(message, timestamp, model),
                Record::TurnChanges(changes) => self.record_changes(changes),
                Record::TokenUsage {
                    timestamp,
                    usage,
                    breakdown,
                } => {
                    self.set_usage(TurnUsage {
                        timestamp,
                        usage,
                        breakdown,
                    });
                }
                Record::Thinking {
                    timestamp,
                    duration_ms,
                } => {
                    if let Some(slot) = self.metadata.last_mut() {
                        slot.thinking = Some((duration_ms, timestamp));
                    }
                }
                Record::SessionMeta(meta) => self.meta = Some(meta),
                Record::TodoList { .. } => {}
            }
        }
        self.note_committed();
    }

    /// Remove the last user turn (the user message and everything after it),
    /// returning the removed user message. Returns `None` when there is no
    /// user message to rewind. A completion notice is not a turn of the
    /// user's: rewinding past one drops it with the turn it followed, so
    /// the prompt the frontend puts back is the one the user typed.
    pub fn rewind_last_turn(&mut self) -> Option<Message> {
        let idx = self
            .messages
            .iter()
            .rposition(|(m, _)| m.role == Role::User && !is_notice(m))?;
        if idx == 0 && self.meta.as_ref().is_some_and(|m| m.archive.is_some()) {
            return None;
        }
        let removed = Arc::clone(&self.messages[idx].0);
        self.truncate(idx);
        Some(Arc::unwrap_or_clone(removed))
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The conversation messages in order.
    pub fn messages(&self) -> impl ExactSizeIterator<Item = &Message> + '_ {
        self.messages.iter().map(|(m, _)| &**m)
    }

    /// The text of the first system message in the conversation. A resumed
    /// session drops persisted system messages, so one is only here when a
    /// caller pushed it explicitly.
    pub fn system_message(&self) -> Option<String> {
        self.messages()
            .find(|m| m.role == Role::System)
            .map(|m| m.text())
    }

    /// The messages as shared handles. A snapshot of the conversation then
    /// costs one refcount per message instead of copying every message.
    pub fn shared_messages(&self) -> impl ExactSizeIterator<Item = &Arc<Message>> + '_ {
        self.messages.iter().map(|(m, _)| m)
    }

    pub fn turn_changes(&self) -> oven_proto::ChangeIndex {
        Arc::new(
            self.metadata
                .iter()
                .enumerate()
                .filter_map(|(i, row)| Some((i, row.changes.clone()?)))
                .collect(),
        )
    }

    pub(crate) fn record_changes(&mut self, changes: Arc<oven_proto::TurnChanges>) {
        if let Some(row) = self.metadata.last_mut() {
            row.changes = Some(changes);
        }
    }

    pub fn snapshot(&self) -> Arc<[oven_proto::HistoryEntry]> {
        self.messages
            .iter()
            .zip(&self.metadata)
            .map(|((message, timestamp), meta)| oven_proto::HistoryEntry {
                message: Arc::clone(message),
                timestamp: *timestamp,
                model: meta.model.clone(),
                thinking_ms: meta.thinking.map(|(ms, _)| ms),
            })
            .collect()
    }

    /// Messages paired with the `Record` timestamps they were stored with
    /// and any thinking duration recorded for that message.
    pub fn iter_timed(&self) -> impl ExactSizeIterator<Item = (&Message, u64, Option<u64>)> + '_ {
        self.messages
            .iter()
            .zip(&self.metadata)
            .map(|((m, ts), meta)| (&**m, *ts, meta.thinking.map(|(d, _)| d)))
    }

    /// Attach a thinking span to the last message. No-op when `duration_ms`
    /// is zero or history is empty.
    pub fn record_thinking(&mut self, started_at: u64, duration_ms: u64) {
        if duration_ms == 0 {
            return;
        }
        if let Some(slot) = self.metadata.last_mut() {
            slot.thinking = Some((duration_ms, started_at));
        }
    }

    /// Timestamp of the current turn's user message, if any.
    pub fn last_user_timestamp(&self) -> Option<u64> {
        self.messages
            .iter()
            .rev()
            .find(|(m, _)| m.role == Role::User)
            .map(|(_, ts)| *ts)
    }

    /// Wall-clock elapsed milliseconds of the current turn: `now` minus the
    /// user message timestamp persisted on that `Record`.
    pub fn elapsed_ms(&self) -> u64 {
        self.last_user_timestamp()
            .map_or(0, |start| now_ms().saturating_sub(start))
    }

    /// Persisted duration of the last user turn: last message timestamp minus
    /// the user message timestamp. `None` when there is no user turn.
    pub fn last_turn_duration_ms(&self) -> Option<u64> {
        let idx = self
            .messages
            .iter()
            .rposition(|(m, _)| m.role == Role::User)?;
        let start = self.messages[idx].1;
        let end = self.messages[idx..].last().map_or(start, |(_, ts)| *ts);
        Some(end.saturating_sub(start))
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &Message> + '_ {
        self.messages()
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Usage of the current (last) user turn, or zero when there is none.
    /// Matches the `TokenUsage` record persisted for that turn.
    pub fn last_turn_usage(&self) -> Usage {
        self.turn_usage.last().map(|u| u.usage).unwrap_or_default()
    }

    pub fn context_breakdown(&self) -> Option<ContextBreakdown> {
        self.turn_usage.last()?.breakdown
    }

    fn set_usage(&mut self, value: TurnUsage) {
        match self.turn_usage.last_mut() {
            Some(last) => *last = value,
            None => self.turn_usage.push(value),
        }
    }

    /// Record a provider response's usage as the current turn's latest usage.
    pub fn record_usage(&mut self, usage: &Usage) {
        self.record_response(usage, None);
    }

    pub(crate) fn record_response(&mut self, usage: &Usage, breakdown: Option<ContextBreakdown>) {
        let timestamp = self.messages.last().map_or(0, |(_, ts)| *ts);
        self.set_usage(TurnUsage {
            usage: *usage,
            timestamp,
            breakdown,
        });
        tracing::debug!(
            target: AGENT_TARGET,
            input_tokens = usage.input_tokens,
            output_tokens = usage.output_tokens,
            cache_read_tokens = usage.cache_read_tokens,
            "turn usage recorded"
        );
    }
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl std::ops::Index<usize> for History {
    type Output = Message;
    fn index(&self, i: usize) -> &Message {
        &self.messages[i].0
    }
}

#[cfg(test)]
#[path = "history_test.rs"]
mod tests;
