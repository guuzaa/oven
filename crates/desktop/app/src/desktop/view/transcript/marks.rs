//! Restore saved marks from an immutable history snapshot on a blocking worker.
use super::{Activity, Reading, Theme, passage::Passage};
use crate::desktop::session::links::locate;
use crate::model::{BlockKind, History};
use crate::ui::input::inline::{Quote, QuotePart};
use oven_store::chat::{Anchor, Link};
use std::{collections::HashMap, ops::Range, sync::Arc, time::Instant};

#[derive(Default, PartialEq)]
pub(in crate::desktop) struct Marks {
    pub(super) saved: Vec<Quote>,
    pub(super) side: Vec<Quote>,
    pub(super) received: HashMap<usize, Vec<Range<usize>>>,
}

impl Passage {
    pub(super) fn resolve(&self, anchor: &Arc<Anchor>) -> Option<Quote> {
        if !self
            .text
            .get(anchor.start..)?
            .starts_with(anchor.text.as_ref())
        {
            return None;
        }
        let end = anchor.start + anchor.text.len();
        let first = self
            .parts
            .partition_point(|(_, span)| span.end <= anchor.start);
        let parts: Vec<_> = self.parts[first..]
            .iter()
            .take_while(|(_, span)| span.start < end)
            .filter_map(|&(block, ref span)| {
                let a = span.start.max(anchor.start);
                let b = span.end.min(end);
                (a < b).then(|| QuotePart {
                    block,
                    start: a - span.start,
                    excerpt: a - anchor.start..b - anchor.start,
                })
            })
            .collect();
        Some(Quote {
            text: anchor.text.clone(),
            parts: parts.into(),
            owner: None,
            anchor: Some(anchor.clone()),
        })
    }
}

// A preview has a different digest. Defer its own mark, but keep a
// verified source visible until the full target text arrives.
fn deferred_target(history: &History, link: &Link) -> bool {
    let key = &link.message;
    history.deferred.binary_search(&key.index).is_ok()
        && history.blocks.iter().any(|row| {
            row.message_index == Some(key.index)
                && row.timestamp_ms == Some(key.timestamp)
                && row.kind == BlockKind::User
        })
}

impl Marks {
    pub(in crate::desktop) fn project(
        session: &str,
        links: &[Link],
        history: &History,
        archived: bool,
        theme: Theme,
        deadline: Instant,
    ) -> Option<Self> {
        let mut marks = Self::default();
        let mut answers = HashMap::<usize, Vec<&Link>>::new();
        // Reuse both hits and misses for this immutable history only. The full
        // key includes the digest, so a stale citation cannot borrow a match.
        let mut locations = HashMap::new();
        let mut find = |key| {
            *locations
                .entry(key)
                .or_insert_with(|| locate(&history.blocks, key))
        };
        for link in links {
            if Instant::now() >= deadline {
                return None;
            }
            if session == link.target {
                if let Some(raw) = find(&link.message) {
                    marks
                        .received
                        .entry(raw)
                        .or_default()
                        .push(link.span.clone());
                } else if !archived && !deferred_target(history, link) {
                    continue;
                }
            }
            if session == link.anchor.session
                && let Some(raw) = find(&link.anchor.message)
            {
                answers.entry(raw).or_default().push(link);
            }
        }
        // Multiple selections in one answer share its Markdown parse.
        for (raw, refs) in answers {
            if Instant::now() >= deadline {
                return None;
            }
            let end = refs
                .iter()
                .map(|link| link.anchor.start.saturating_add(link.anchor.text.len()))
                .max()?;
            let row = &history.blocks[raw];
            let mut passage = Passage::default();
            for slice in Activity::saved_slices(raw, row) {
                if Instant::now() >= deadline {
                    return None;
                }
                passage.append(raw, slice, &row.body, theme);
                if passage.text.len() >= end {
                    break;
                }
            }
            for link in refs {
                if Instant::now() >= deadline {
                    return None;
                }
                let Some(quote) = passage.resolve(&link.anchor) else {
                    continue;
                };
                if link.side() {
                    marks.side.push(quote);
                } else {
                    marks.saved.push(quote);
                }
            }
        }
        Some(marks)
    }
}

impl Reading {
    #[cfg(test)]
    pub(in crate::desktop) fn mark_counts(&self) -> [usize; 3] {
        [
            self.marks.saved.len(),
            self.marks.side.len(),
            self.marks.received.values().map(Vec::len).sum(),
        ]
    }

    pub(in crate::desktop) fn set_marks(&mut self, marks: Marks) {
        if self.marks != marks {
            self.side_drafts
                .retain(|(_, q)| !marks.side.iter().any(|m| m.anchor == q.anchor));
            self.marks = marks;
            self.revision += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Anchor, Arc, History, Instant, Link, Marks, Theme};
    use crate::desktop::session::links::message_key;
    use crate::model::{Block, BlockKind};
    use gpui::WindowAppearance;
    use std::time::Duration;

    #[test]
    fn repeated_keys_validate_digests_and_resolve_through_last_slice() {
        let line = "a".repeat(150);
        let mut answer = Block::new(
            BlockKind::Assistant,
            format!("{}尾段", format!("{line}\n\n").repeat(20)),
        );
        answer.message_index = Some(0);
        answer.timestamp_ms = Some(1);
        let mut history = History::default();
        history.blocks.push(Arc::new(answer));
        let key = message_key(&history.blocks, 0).unwrap();
        let side = |start, text: &str| Link {
            anchor: Arc::new(Anchor {
                session: "main".into(),
                message: key.clone(),
                start,
                text: text.into(),
            }),
            target: format!("child-{start}"),
            message: key.clone(),
            span: 0..text.len(),
        };
        let first = side(0, "aa");
        let last = side((line.len() + 1) * 20, "尾段");
        let mut stale = side(1, "aa");
        Arc::make_mut(&mut stale.anchor).message.digest[0] ^= 1;
        let links = [last, stale, first];
        let project = |h: &History| {
            Marks::project(
                "main",
                &links,
                h,
                false,
                Theme::new(WindowAppearance::Light),
                Instant::now() + Duration::from_secs(5),
            )
            .unwrap()
        };
        let marks = project(&history);
        assert_eq!(marks.side.len(), 2);
        assert_eq!(&*marks.side[0].text, "尾段");
        assert!(marks.side[0].parts[0].block.1 > 0);
        assert_eq!(marks.side[1].parts[0].start, 0);
        Arc::make_mut(&mut history.blocks[0]).body.push('!');
        assert!(project(&history).side.is_empty());
    }

    #[test]
    fn deferred_target_preserves_verified_source_until_full_text_arrives() {
        let mut history = History::default();
        let mut answer = Block::new(BlockKind::Assistant, "answer");
        answer.message_index = Some(1);
        answer.timestamp_ms = Some(30);
        let mut target = Block::new(BlockKind::User, format!("> answer\n{}", "x".repeat(400)));
        target.message_index = Some(190);
        target.timestamp_ms = Some(500);
        history.blocks = vec![Arc::new(answer), Arc::new(target)];
        let anchor = Arc::new(Anchor {
            session: "parent".into(),
            message: message_key(&history.blocks, 0).unwrap(),
            start: 0,
            text: "answer".into(),
        });
        let links = [Link {
            anchor,
            target: "parent".into(),
            span: 0..8,
            message: message_key(&history.blocks, 1).unwrap(),
        }];
        let project = |h: &History| {
            Marks::project(
                "parent",
                &links,
                h,
                false,
                Theme::new(WindowAppearance::Light),
                Instant::now() + Duration::from_secs(1),
            )
            .unwrap()
        };
        assert_eq!(project(&history).saved.len(), 1);
        history.deferred = Arc::from([190]);
        Arc::make_mut(&mut history.blocks[1]).body.truncate(220);
        assert_eq!(project(&history).saved.len(), 1);
        assert!(project(&history).received.is_empty());
        Arc::make_mut(&mut history.blocks[1]).timestamp_ms = Some(501);
        assert!(project(&history).saved.is_empty());
        Arc::make_mut(&mut history.blocks[1]).timestamp_ms = Some(500);
        history.deferred = Arc::default();
        assert!(project(&history).saved.is_empty());
    }
}
