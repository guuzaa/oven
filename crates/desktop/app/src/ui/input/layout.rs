use super::{
    Field,
    inline::{Item, OBJECT},
};
use gpui::{prelude::*, *};
use std::ops::Range;

// A single word reserves space in GPUI's wrapped text. Breaks on both
// sides isolate it from adjacent text. Only this projection sees the word.
const GAP: &str = "\u{200b}";
const SLOT: &str = "\u{200b}MMMMMMMMMM\u{200b}";
const EXTRA: usize = SLOT.len() - OBJECT.len();

// GPUI shapes each StyledText at one size. Keep a single visual UTF-8
// coordinate space across the separately shaped headings and body blocks.
#[derive(Clone)]
pub(super) struct InputLayout {
    first: TextLayout,
    rest: Vec<(usize, TextLayout)>,
}

impl InputLayout {
    fn block(&self, index: usize) -> (usize, &TextLayout) {
        let n = self.rest.partition_point(|(start, _)| *start <= index);
        self.at(n)
    }

    fn at(&self, n: usize) -> (usize, &TextLayout) {
        if n == 0 {
            (0, &self.first)
        } else {
            let (start, layout) = &self.rest[n - 1];
            (*start, layout)
        }
    }

    pub(super) fn height(&self) -> Pixels {
        self.at(self.rest.len()).1.bounds().bottom() - self.first.bounds().top()
    }

    pub(super) fn line_height(&self, index: usize) -> Pixels {
        self.block(index).1.line_height()
    }

    pub(super) fn position_for_index(&self, index: usize) -> Option<Point<Pixels>> {
        let (start, layout) = self.block(index);
        layout.position_for_index(index - start)
    }

    pub(super) fn index_for_position(&self, p: Point<Pixels>) -> usize {
        let n = self
            .rest
            .partition_point(|(_, layout)| layout.bounds().top() <= p.y);
        let (start, layout) = self.at(n);
        let index = start + layout.index_for_position(p).unwrap_or_else(|i| i);
        // A trailing zero-width space only exists for measurement.
        self.rest
            .get(n)
            .map_or(index, |(next, _)| index.min(next - 1))
    }
}

fn local_runs<T: Clone>(
    runs: &[(Range<usize>, T)],
    block: Range<usize>,
) -> impl Iterator<Item = (Range<usize>, T)> {
    let i = runs.partition_point(|(range, _)| range.end <= block.start);
    runs[i..]
        .iter()
        .take_while(move |(r, _)| r.start < block.end)
        .map(move |(r, style)| {
            (
                r.start.saturating_sub(block.start)..r.end.min(block.end) - block.start,
                style.clone(),
            )
        })
}

fn styled(
    value: String,
    runs: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    fonts: impl IntoIterator<Item = (Range<usize>, SharedString)>,
) -> StyledText {
    let mut fonts = fonts.into_iter().peekable();
    let text = StyledText::new(value).with_highlights(runs);
    if fonts.peek().is_none() {
        text
    } else {
        text.with_font_family_overrides(fonts)
    }
}

pub(super) fn input_blocks(
    value: String,
    runs: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    fonts: Vec<(Range<usize>, SharedString)>,
    headings: Vec<(usize, u8)>,
) -> (AnyElement, InputLayout) {
    if headings.is_empty() {
        let text = styled(value, runs, fonts);
        let layout = InputLayout {
            first: text.layout().clone(),
            rest: Vec::new(),
        };
        return (text.into_any_element(), layout);
    }

    let runs: Vec<_> = runs.into_iter().collect();
    let mut column = div().flex().flex_col().w_full();
    let mut layouts = Vec::new();
    let mut push = |range: Range<usize>, level: Option<u8>| {
        let mut body = value[range.clone()].to_owned();
        if body.is_empty() || body.ends_with('\n') {
            body.push('\u{200b}');
        }
        let text = styled(
            body,
            local_runs(&runs, range.clone()),
            local_runs(&fonts, range.clone()),
        );
        layouts.push((range.start, text.layout().clone()));
        div()
            .w_full()
            .flex_shrink_0()
            .when_some(level, |d, level| {
                let (size, height) = match level {
                    1 => (24., 34.),
                    2 => (20., 29.),
                    _ => (17., 25.),
                };
                d.text_size(px(size)).line_height(px(height))
            })
            .child(text)
    };
    let mut start = 0;
    for (at, level) in headings {
        let left = value[..at].rfind('\n').map_or(0, |i| i + 1);
        if start < left {
            column = column.child(push(start..left - 1, None));
        }
        let right = value[at..].find('\n').map_or(value.len(), |i| at + i);
        column = column.child(push(left..right, Some(level)));
        start = right + 1;
    }
    if start < value.len() {
        column = column.child(push(start..value.len(), None));
    }
    let (_, first) = layouts.remove(0);
    (
        column.into_any_element(),
        InputLayout {
            first,
            rest: layouts,
        },
    )
}

impl Field {
    pub(super) fn inline_visual(&self, i: usize) -> usize {
        i + self.items.partition_point(|a| a.at < i) * EXTRA
    }
    pub(super) fn inline_offset(&self, i: usize) -> usize {
        let n = self.items.partition_point(|a| self.inline_visual(a.at) < i);
        if n > 0 {
            let a = &self.items[n - 1];
            let start = a.at + (n - 1) * EXTRA;
            if i < start + SLOT.len() {
                return if i - start < SLOT.len() / 2 {
                    a.at
                } else {
                    a.end()
                };
            }
        }
        i - n * EXTRA
    }
    pub(super) fn inline_text(&self) -> String {
        if self.items.is_empty() {
            return self.text.clone();
        }
        let mut value = String::with_capacity(self.text.len() + EXTRA * self.items.len());
        let mut last = 0;
        for a in &self.items {
            value.push_str(&self.text[last..a.at]);
            value.push_str(SLOT);
            last = a.end();
        }
        value.push_str(&self.text[last..]);
        value
    }
    pub(super) fn inline_highlights(
        &self,
        selection: Option<(Range<usize>, HighlightStyle)>,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut result = Vec::new();
        let (mut r, style) = selection.unwrap_or_default();
        for (n, a) in self.items.iter().enumerate() {
            let start = self.markdown.visible(a.at + n * EXTRA);
            let end = start + SLOT.len();
            if r.start < r.end.min(start) {
                result.push((r.start..r.end.min(start), style));
            }
            r.start = r.start.max(end);
            result.push((
                start..end,
                HighlightStyle {
                    fade_out: Some(1.),
                    ..Default::default()
                },
            ));
        }
        if !r.is_empty() {
            result.push((r, style));
        }
        result
    }
    pub(super) fn inline_overlay(
        &self,
        layout: &InputLayout,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if self.items.is_empty() {
            return None;
        }
        let owner = self.owner.clone()?;
        let layout = layout.clone();
        let field = cx.entity();
        let selection = self.selection();
        let items: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .map(|(n, a)| {
                (
                    self.markdown.visible(a.at + n * EXTRA) + GAP.len(),
                    a.clone(),
                )
            })
            .collect();
        Some(
            canvas(
                move |_, w, cx| {
                    let mut elements = vec![];
                    let Some(view) = owner.upgrade() else {
                        return elements;
                    };
                    let (mut file, mut image, mut quote, mut paste) = (0, 0, 0, 0);
                    for (start, a) in items {
                        let count = match &a.item {
                            Item::File { .. } => &mut file,
                            Item::Image(_) => &mut image,
                            Item::Quote(_) => &mut quote,
                            Item::Paste { .. } => &mut paste,
                        };
                        let index = *count;
                        *count += 1;
                        // GPUI assigns a wrap boundary to the preceding line.
                        // Measure inside the reserved word to get the new line.
                        let Some(mut pos) = layout.position_for_index(start + 1) else {
                            continue;
                        };
                        let Some(next) = layout.position_for_index(start + 9) else {
                            continue;
                        };
                        let advance = (next.x - pos.x) / 8.;
                        pos.x -= advance;
                        let width = advance * 10. - px(4.);
                        if width <= px(0.) {
                            continue;
                        }
                        pos.x += px(2.);
                        pos.y += (layout.line_height(start) - px(20.)) / 2.;
                        let selected = selection.contains(&a.at);
                        let Some(mut el) = view.read(cx).inline_chip(
                            a,
                            index,
                            selected,
                            width,
                            field.clone(),
                            owner.clone(),
                        ) else {
                            continue;
                        };
                        el.prepaint_as_root(pos, size(width.into(), px(20.).into()), w, cx);
                        elements.push(el);
                    }
                    elements
                },
                |_, mut elements, w, cx| {
                    for element in &mut elements {
                        element.paint(w, cx);
                    }
                },
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }
}
