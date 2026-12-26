//! Restore saved marks from an immutable history snapshot on a blocking worker.
use super::{Activity, Reading, Theme, passage::Passage};
use crate::desktop::session::links::locate;
use crate::model::History;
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
        let parts: Vec<_> = self
            .parts
            .iter()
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
        for link in links {
            if Instant::now() >= deadline {
                return None;
            }
            if session == link.target {
                if let Some(raw) = locate(&history.blocks, &link.message) {
                    marks
                        .received
                        .entry(raw)
                        .or_default()
                        .push(link.span.clone());
                } else if !archived {
                    continue;
                }
            }
            if session == link.anchor.session
                && let Some(raw) = locate(&history.blocks, &link.anchor.message)
            {
                answers.entry(raw).or_default().push(link);
            }
        }
        // Multiple selections in one answer share its Markdown parse.
        for (raw, refs) in answers {
            let row = &history.blocks[raw];
            let mut passage = Passage::default();
            for slice in Activity::saved_slices(raw, row) {
                if Instant::now() >= deadline {
                    return None;
                }
                passage.append(raw, slice, &row.body, theme);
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
    pub(in crate::desktop) fn set_marks(&mut self, marks: Marks) {
        if self.marks != marks {
            self.marks = marks;
            self.revision += 1;
        }
    }
}
