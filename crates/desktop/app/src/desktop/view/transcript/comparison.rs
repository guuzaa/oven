use super::{
    BlockId, Key, Reading, Session, Styles, Theme, TranscriptContext, markdown::RichText,
    passage::Passage, syntax,
};
use crate::{
    desktop::{Desktop, Panel},
    model::diff::{Diff, Kind, Line},
    ui::{Icon, bar, column},
};
use gpui::{
    Div, FontWeight, HighlightStyle, WeakEntity, combine_highlights, div, pattern_slash,
    prelude::*, px, rgb,
};

const HEIGHT: f32 = 21.;

impl Session {
    pub(super) fn diff_passage(&self, panel: Panel, (item, _, side): BlockId) -> Option<Passage> {
        let (diff, page) = match panel {
            Panel::Files => self.files.comparison(item, &self.frame.history.files)?,
            Panel::Patch => (self.patch.result.as_ref()?.as_ref().ok()?, item),
            _ => return None,
        };
        let split = self.files.split;
        let mut passage = Passage::default();
        let mut last_end = None;
        for (row, line) in diff.page(page, split).enumerate() {
            let Some(cell) = (if split {
                diff.sides(line)[side]
            } else {
                Some(line)
            }) else {
                continue;
            };
            if split {
                if !matches!(cell.kind, Kind::Add | Kind::Remove | Kind::Context) {
                    continue;
                }
                if !passage.parts.is_empty() {
                    passage.text.push('\n');
                }
            } else {
                // Include Git metadata and signs in an inline selection, even when
                // the view displays a compact file title in place of the header.
                let start = last_end.unwrap_or_else(|| {
                    diff.raw[..cell.body.start].rfind('\n').map_or(0, |i| i + 1)
                });
                passage.text.push_str(&diff.raw[start..cell.body.start]);
                last_end = Some(cell.body.end);
            }
            let start = passage.text.len();
            passage.text.push_str(diff.text(cell));
            passage
                .parts
                .push(((item, row, side), start..passage.text.len()));
        }
        Some(passage)
    }
}

pub(super) fn headings(style: TranscriptContext, attempt: Option<usize>) -> Div {
    let TranscriptContext { theme: t, lang, .. } = style;
    let before = lang.get(Key::DiffBefore);
    let label = attempt.map_or_else(|| before.to_owned(), |i| format!("#{i} · {before}"));
    let heading = |label: String| {
        t.muted(label)
            .min_w_0()
            .flex_1()
            .px_3()
            .py_1()
            .font_weight(FontWeight::MEDIUM)
    };
    div()
        .flex()
        .w_full()
        .bg(rgb(t.surface))
        .border_b_1()
        .border_color(rgb(t.line))
        .child(heading(label).text_color(rgb(t.bad)))
        .child(
            heading(lang.get(Key::DiffAfter).into())
                .text_color(rgb(t.good))
                .border_l_1()
                .border_color(rgb(t.line)),
        )
}

fn styles(diff: &Diff, line: &Line, t: Theme) -> Styles {
    let text = diff.text(line);
    let mut syntax = Styles::new();
    syntax::highlight(text, diff.language(line), 0, t, &mut syntax);
    let ranges = diff.emphasis(line);
    if ranges.is_empty() {
        return syntax;
    }
    let highlight = HighlightStyle {
        background_color: Some(rgb(t.diff_emphasis(line.kind == Kind::Add)).into()),
        ..Default::default()
    };
    combine_highlights(
        syntax,
        ranges.iter().map(|range| (range.clone(), highlight)),
    )
    .collect()
}

struct Comparison<'a> {
    diff: &'a Diff,
    split: bool,
    style: TranscriptContext,
    view: WeakEntity<Desktop>,
    reading: &'a Reading,
}

impl Comparison<'_> {
    fn cell(&self, id: BlockId, line: Option<&Line>) -> Div {
        let t = self.style.theme;
        let cell = div()
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .when(id.2 == 1, |d| d.border_l_1().border_color(rgb(t.line)));
        let hatch = pattern_slash(rgb(t.muted).opacity(0.14), 1., 7.);
        let Some(line) = line else {
            return cell.bg(hatch);
        };
        let (sign, ink, bg) = match line.kind {
            Kind::Add => ("+", t.good, t.added),
            Kind::Remove => ("−", t.bad, t.removed),
            _ => ("", t.muted, t.page),
        };
        let number = |n: u32| {
            div()
                .w(px(8. + 7. * self.diff.digits.max(2) as f32))
                .flex_shrink_0()
                .text_right()
                .text_size(px(11.))
                .text_color(rgb(t.muted))
                .when(n > 0, |d| d.child(n.to_string()))
        };
        let gutter = div()
            .flex()
            .flex_shrink_0()
            .bg(rgb(t.page))
            .border_r_2()
            .border_color(rgb(if sign.is_empty() { t.page } else { ink }).opacity(0.65))
            .when(!self.split || id.2 == 0, |d| d.child(number(line.old)))
            .when(!self.split || id.2 == 1, |d| d.child(number(line.new)))
            .child(
                div()
                    .w(px(16.))
                    .text_center()
                    .text_color(rgb(ink))
                    .child(sign),
            );
        let code = self.reading.selectable(
            id,
            RichText {
                text: self.diff.text(line).to_owned(),
                styles: styles(self.diff, line, t),
                ..Default::default()
            },
            (self.style, false),
            div().w_full().min_h(px(HEIGHT)).px_1().bg(rgb(bg)),
            self.view.clone(),
        );
        cell.child(gutter)
            .child(column().flex_1().bg(hatch).child(code))
    }

    fn row(&self, item: usize, row: usize, line: &Line) -> Div {
        let TranscriptContext { theme: t, lang, .. } = self.style;
        let label = self.diff.text(line);
        match line.kind {
            Kind::File => column()
                .child(
                    bar()
                        .px_3()
                        .py_2()
                        .bg(rgb(t.faint))
                        .border_y_1()
                        .border_color(rgb(t.line))
                        .child(Icon::Diff.draw(15.).text_color(rgb(t.muted)))
                        .child(
                            div()
                                .id(format!("diff-file-{item}-{row}"))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(t.marquee(label.to_owned())),
                        ),
                )
                .when(self.split, |d| d.child(headings(self.style, None))),
            Kind::Hunk(gap) => bar()
                .px_3()
                .py_1()
                .bg(rgb(t.surface))
                .when(gap > 0, |d| {
                    d.child(t.muted(lang.hidden_lines(gap)).flex_shrink_0())
                })
                .child(
                    t.muted_marquee(label.to_owned())
                        .id(format!("diff-hunk-{item}-{row}"))
                        .min_w_0()
                        .truncate(),
                ),
            Kind::Note => t.muted(label.to_owned()).px_3().py_1(),
            _ if self.split => div().flex().w_full().children(
                self.diff
                    .sides(line)
                    .into_iter()
                    .enumerate()
                    .map(|(side, cell)| self.cell((item, row, side), cell)),
            ),
            _ => div()
                .flex()
                .w_full()
                .child(self.cell((item, row, 0), Some(line))),
        }
    }
}

impl Reading {
    pub(in crate::desktop::view) fn comparison(
        &self,
        item: usize,
        (diff, page): (&Diff, usize),
        split: bool,
        style: TranscriptContext,
        view: WeakEntity<Desktop>,
    ) -> Div {
        let layout = Comparison {
            diff,
            split,
            style,
            view,
            reading: self,
        };
        column()
            .w_full()
            .bg(rgb(style.theme.page))
            .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
            .text_size(px(13.))
            .line_height(px(HEIGHT))
            .children(
                diff.page(page, split)
                    .enumerate()
                    .map(|(row, line)| layout.row(item, row, line)),
            )
    }
}
