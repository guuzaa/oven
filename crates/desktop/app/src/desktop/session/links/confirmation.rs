use super::{Citations, Link, Session, message_key};
use crate::model::{Block, BlockKind, Frame, History};
use oven_app::session::Session as SavedSession;
use std::{path::Path, sync::Arc};

#[derive(Default)]
pub(in crate::desktop) struct ConfirmedLinks {
    pub(super) live: Vec<Link>,
    pub(super) archive: Option<ArchiveLookup>,
}

pub(super) struct ArchiveLookup {
    pub(super) target: String,
    through: u32,
    pub(super) pending: Vec<Citations>,
}

impl Citations {
    fn matches(&self, row: &Block) -> bool {
        row.kind == BlockKind::User && row.body.trim() == self.text.trim()
    }

    fn append(self, target: &str, rows: &[Arc<Block>], raw: usize, links: &mut Vec<Link>) {
        let Some(message) = message_key(rows, raw) else {
            return;
        };
        let body = &rows[raw].body;
        let submitted = self.text.len() - self.text.trim_start().len();
        let saved = body.len() - body.trim_start().len();
        for item in self.items {
            let start = (item.span.start - submitted) + saved;
            links.push(Link {
                span: start..(start + item.span.len()).min(body.len()),
                anchor: item.anchor,
                target: target.to_owned(),
                message: message.clone(),
            });
        }
    }
}

impl Session {
    pub(in crate::desktop) fn pending_citations(&self) -> bool {
        self.composer
            .sent
            .iter()
            .any(|s| s.command.is_some() && s.citations.is_some())
    }

    // Capture only committed user blocks, before settlement releases the drafts.
    pub(in crate::desktop) fn confirmed_links(&mut self, frame: &Frame) -> ConfirmedLinks {
        let mut links = ConfirmedLinks::default();
        let state = &frame.levels.session;
        let Some(target) = state.id.as_ref().filter(|_| state.persisted) else {
            return links;
        };
        let rows = &frame.history.blocks;
        let through = frame.archived_segments();
        let mut next = 0;
        for sent in &mut self.composer.sent {
            let Some(command) = sent.command else {
                continue;
            };
            if command > frame.commands_processed || frame.failed_submissions.contains(&command) {
                continue;
            }
            let Some(citations) = sent.citations.take() else {
                continue;
            };
            let rotated = through > citations.segments;
            let before = if rotated { 1 } else { citations.before };
            if let Some(raw) = (next..rows.len()).find(|&raw| {
                let row = &rows[raw];
                row.message_index.is_some_and(|i| i >= before)
                    && row.timestamp_ms.is_some()
                    && citations.matches(row)
            }) {
                next = raw + 1;
                citations.append(target, rows, raw, &mut links.live);
            } else if rotated && frame.settled() {
                // The watch channel can skip the last frame before rotation.
                links
                    .archive
                    .get_or_insert_with(|| ArchiveLookup {
                        target: target.clone(),
                        through,
                        pending: Vec::new(),
                    })
                    .pending
                    .push(citations);
            } else {
                sent.citations = Some(citations);
            }
        }
        links
    }
}

impl ArchiveLookup {
    // Work in original message order. Page-local indices restart at zero,
    // so carry the offset to exclude identical prompts from earlier turns.
    pub(super) fn resolve(mut self, dir: &Path) -> anyhow::Result<Vec<Link>> {
        let mut links = Vec::new();
        let Some(first) = self.pending.first() else {
            return Ok(links);
        };
        for segment in first.segments + 1..=self.through {
            let mut offset = 0;
            for cursor in SavedSession::archive_cursors(dir, &self.target, segment)? {
                let page = SavedSession::archive_page(dir, &self.target, cursor)?;
                let start = offset;
                offset += page.messages.len();
                if self
                    .pending
                    .iter()
                    .all(|c| c.segments + 1 == segment && c.before >= offset)
                {
                    continue;
                }
                self.resolve_page(segment, start, &History::archived(&page), &mut links);
                if self.pending.is_empty() {
                    return Ok(links);
                }
            }
        }
        Ok(links)
    }

    fn resolve_page(
        &mut self,
        segment: u32,
        start: usize,
        history: &History,
        links: &mut Vec<Link>,
    ) {
        for (raw, row) in history.blocks.iter().enumerate() {
            let Some(index) = row.archive_index else {
                continue;
            };
            let Some(i) = self.pending.iter().position(|c| {
                c.segments < segment
                    && (c.segments + 1 < segment || start + index >= c.before)
                    && c.matches(row)
            }) else {
                continue;
            };
            self.pending
                .remove(i)
                .append(&self.target, &history.blocks, raw, links);
            if self.pending.is_empty() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::session::links::Citation;
    use oven_store::chat::{Anchor, MessageKey};
    use std::fs;

    #[test]
    fn archive_search_skips_an_identical_submission_on_an_earlier_page() {
        let dir = tempfile::tempdir().unwrap();
        let segment = dir.path().join("child.assets/contexts/1");
        fs::create_dir_all(&segment).unwrap();
        fs::write(segment.join("last"), 1u32.to_le_bytes()).unwrap();
        for page in 0..=1 {
            let mut row = serde_json::to_value(oven_llm::Message::user_text("> same")).unwrap();
            row["type"] = "message".into();
            row["timestamp"] = (100 + page).into();
            fs::write(segment.join(page.to_string()), row.to_string()).unwrap();
        }
        let anchor = Arc::new(Anchor {
            session: "parent".into(),
            message: MessageKey {
                index: 0,
                block: 0,
                timestamp: 1,
                digest: [0; 32],
            },
            start: 0,
            text: "same".into(),
        });
        let lookup = ArchiveLookup {
            target: "child".into(),
            through: 1,
            pending: vec![Citations {
                items: vec![Citation { anchor, span: 0..6 }],
                text: "> same".into(),
                segments: 0,
                before: 1,
            }],
        };
        let links = lookup.resolve(dir.path()).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].message.timestamp, 101);
    }
}
