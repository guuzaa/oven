use super::{BlockId, RenderBlock, RenderSlice, Table, Theme, markdown};
use std::ops::Range;

// Only build the plain-text representation on a cross-block gesture or Select All.
// Keep offsets in the same order as assistant_message, including hidden table headers.
#[derive(Default)]
pub(super) struct Passage {
    pub text: String,
    pub parts: Vec<(BlockId, Range<usize>)>,
}

impl Passage {
    fn push(&mut self, id: BlockId, text: &str, separator: char) {
        if !self.parts.is_empty() {
            self.text.push(separator);
        }
        let start = self.text.len();
        self.text.push_str(text);
        self.parts.push((id, start..self.text.len()));
    }

    fn table(&mut self, (index, offset, first): BlockId, table: Table, continuation: bool) {
        let columns = table.columns.len();
        for (r, row) in table
            .rows
            .into_iter()
            .enumerate()
            .skip(usize::from(continuation))
        {
            for (c, cell) in row.into_iter().enumerate() {
                self.push(
                    (index, offset, first + r * columns + c),
                    &cell.text,
                    if c == 0 { '\n' } else { '\t' },
                );
            }
        }
    }

    pub fn append(&mut self, index: usize, slice: RenderSlice, body: &str, theme: Theme) {
        let mut part = 0;
        for block in markdown(&slice.source(body), theme) {
            let id = (index, slice.start, part);
            match block {
                RenderBlock::Text(text) => {
                    self.push(id, &text.text, '\n');
                    self.parts.last_mut().unwrap().1.start += text.prefix;
                }
                RenderBlock::Image(_, text) | RenderBlock::Heading(_, text) => {
                    self.push(id, &text.text, '\n')
                }
                RenderBlock::Code(_, code) => {
                    self.push(id, code.text.strip_suffix('\n').unwrap_or(&code.text), '\n');
                }
                RenderBlock::Table(table) => {
                    part += table.rows.len() * table.columns.len();
                    self.table(id, table, slice.continuation());
                    continue;
                }
            }
            part += 1;
        }
    }
}
