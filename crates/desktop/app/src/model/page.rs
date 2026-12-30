//! Session pages borrow the original blocks. The history/live boundary and
//! the renderer's byte ranges have no bearing on where a page ends.
use super::{Block, BlockKind, Frame};
use std::sync::Arc;

type Blocks<'a> = &'a [Arc<Block>];

pub struct Page<'a> {
    pub start: usize,
    blocks: Blocks<'a>,
    continuation: Blocks<'a>,
}

fn adjacent(left: &Arc<Block>, right: &Arc<Block>) -> bool {
    match (&left.kind, &right.kind) {
        (BlockKind::User, BlockKind::User) => left.same_message(right),
        (BlockKind::User | BlockKind::Watch(..), _)
        | (_, BlockKind::User | BlockKind::Watch(..)) => false,
        _ => true,
    }
}

impl Frame {
    pub fn pages(&self) -> impl Iterator<Item = Page<'_>> {
        Page::sequence(&self.history.blocks, &self.live)
    }
}

impl<'a> Page<'a> {
    pub fn sequence(history: Blocks<'a>, live: Blocks<'a>) -> impl Iterator<Item = Self> {
        let mut saved = history.chunk_by(adjacent);
        let mut tail = live.chunk_by(adjacent);
        let mut start = 0;
        std::iter::from_fn(move || {
            let blocks = saved.next().or_else(|| tail.next())?;
            let continuation = if start + blocks.len() == history.len()
                && history
                    .last()
                    .zip(live.first())
                    .is_some_and(|(a, b)| adjacent(a, b))
            {
                tail.next().unwrap_or_default()
            } else {
                &[]
            };
            let page = Self {
                start,
                blocks,
                continuation,
            };
            start += page.len();
            Some(page)
        })
    }

    pub fn len(&self) -> usize {
        self.blocks.len() + self.continuation.len()
    }

    pub fn is_input(&self) -> bool {
        matches!(self.blocks[0].kind, BlockKind::User | BlockKind::Watch(..))
    }

    pub fn blocks(&self) -> impl DoubleEndedIterator<Item = &'a Block> + use<'a> {
        self.blocks.iter().chain(self.continuation).map(Arc::as_ref)
    }

    pub fn last_reply(&self) -> Option<usize> {
        self.blocks()
            .rev()
            .position(|block| matches!(block.kind, BlockKind::Assistant | BlockKind::Stopped))
            .map(|offset| self.len() - 1 - offset)
    }

    // A branch may stop in the middle of a multi-block answer. Keep the
    // selected block and earlier assistant content from that message only.
    pub fn answer(blocks: Blocks<'a>, last: usize) -> impl Iterator<Item = (usize, &'a Block)> {
        let start = blocks[..last]
            .iter()
            .rposition(|b| matches!(b.kind, BlockKind::User | BlockKind::Watch(..)))
            .map_or(0, |i| i + 1);
        (start..=last)
            .filter(move |&i| blocks[i].in_answer(&blocks[last], i == last))
            .map(move |i| (i, blocks[i].as_ref()))
    }

    pub fn answer_source(blocks: Blocks<'a>, last: usize) -> String {
        Self::answer(blocks, last)
            .map(|(_, block)| block.body.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

impl Block {
    fn same_message(&self, other: &Self) -> bool {
        self.message_index.is_some() && self.message_index == other.message_index
            || self.archive_index.is_some() && self.archive_index == other.archive_index
    }

    pub fn in_answer(&self, last: &Self, is_last: bool) -> bool {
        is_last || (self.kind == BlockKind::Assistant && self.same_message(last))
    }
}

#[cfg(test)]
mod tests {
    use super::{Block, BlockKind, Page};
    use std::sync::Arc;

    #[test]
    fn moving_the_live_boundary_preserves_pages_and_source_order() {
        let blocks = [
            (BlockKind::User, Some(0)),
            (BlockKind::User, Some(0)),
            (BlockKind::Thinking(None), Some(1)),
            (BlockKind::Question(vec![]), Some(1)),
            (BlockKind::Reply, Some(2)),
            (BlockKind::Stopped, None),
            (BlockKind::User, None),
            (BlockKind::User, None),
            (BlockKind::Assistant, None),
        ]
        .map(|(kind, index)| {
            let mut block = Block::new(kind, "");
            block.message_index = index;
            Arc::new(block)
        });
        assert_eq!(Page::sequence(&[], &[]).count(), 0);
        for split in 0..=blocks.len() {
            let (history, live) = blocks.split_at(split);
            let pages = Page::sequence(history, live).collect::<Vec<_>>();
            assert_eq!(
                pages
                    .iter()
                    .map(|p| (p.start, p.len(), p.last_reply()))
                    .collect::<Vec<_>>(),
                [
                    (0, 2, None),
                    (2, 4, Some(3)),
                    (6, 1, None),
                    (7, 1, None),
                    (8, 1, Some(0))
                ]
            );
            for (projected, source) in pages.iter().flat_map(Page::blocks).zip(&blocks) {
                assert!(std::ptr::eq(projected, source.as_ref()));
            }
        }
    }
}
