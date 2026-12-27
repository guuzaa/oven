//! The rules for projecting a conversation into records.
//!
//! One [`Record`] per JSONL line, so a session file appends without rewriting
//! what came before. The record shape itself belongs to `oven-proto`: it is
//! part of the protocol a reloaded session reads back.

use oven_llm::{Role, Usage};
use oven_proto::Record;

use super::History;

impl History {
    /// The conversation as persistence-ready records: every message plus a
    /// `TokenUsage` record right after the final assistant message of each
    /// turn that produced a response. Zero-usage turns emit no record, and a
    /// leading system message is kept without usage. Timestamps are the
    /// original ones, so a rewind that rewrites the file doesn't restamp
    /// older messages.
    pub fn records(&self) -> Vec<Record> {
        self.records_from(0)
    }

    /// [`records`](Self::records) covering only the messages from index
    /// `from` onward, so a caller that already persisted the earlier ones
    /// (the app layer appending after each turn) pays only for what is new.
    /// A turn whose final assistant message falls past `from` still emits
    /// its usage record, so the file stays identical to a full rewrite.
    pub fn records_from(&self, from: usize) -> Vec<Record> {
        let from = from.min(self.messages.len());
        // Walk the suffix backwards so the first assistant we see in each
        // turn owns its usage, even when the user is before the cursor.
        let count = self.messages.len() - from;
        let mut out = Vec::with_capacity(count + count / 2);
        let mut turn = self.users;
        let mut final_seen = false;
        for i in (from..self.messages.len()).rev() {
            let (message, timestamp) = &self.messages[i];
            match message.role {
                Role::User => {
                    turn -= 1;
                    final_seen = false;
                }
                Role::Assistant if !final_seen && turn > 0 => {
                    final_seen = true;
                    if let Some(last) = self.turn_usage.get(turn - 1)
                        && last.usage != Usage::default()
                    {
                        out.push(Record::TokenUsage {
                            timestamp: last.timestamp,
                            usage: last.usage,
                            breakdown: last.breakdown,
                        });
                    }
                }
                _ => {}
            }
            if let Some(changes) = &self.metadata[i].changes {
                out.push(Record::TurnChanges(changes.clone()));
            }
            self.push_thinking_record(&mut out, i);
            out.push(Record::Message {
                timestamp: *timestamp,
                model: self.metadata[i].model.clone(),
                message: (**message).clone(),
            });
        }
        if from == 0
            && let Some(meta) = &self.meta
        {
            out.push(Record::SessionMeta(meta.clone()));
        }
        out.reverse();
        out
    }

    fn push_thinking_record(&self, out: &mut Vec<Record>, i: usize) {
        if let Some((duration_ms, timestamp)) = self.metadata[i].thinking {
            out.push(Record::Thinking {
                timestamp,
                duration_ms,
            });
        }
    }
}
