use super::markdown::{self, Block, Styles, Table, markdown};
use super::{Activity, Chat, Icon, Key, Row, RowKind, Theme, TranscriptContext, bar, column};
use crate::{desktop::chat::activity::Page, ui};
mod answers;
mod files;
mod media;
use super::glass;
mod passage;
mod selection;
mod syntax;
mod user;
pub use files::FileList;
use gpui::{prelude::*, *};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};

const ACTIVITY_INSET: f32 = 32.;

fn message_details(index: usize, row: &Row, t: Theme) -> Option<Div> {
    let time = super::local_timestamp(row.timestamp_ms?, "%Y-%m-%d %H:%M:%S")?;
    Some(
        div()
            .flex()
            .min_w_0()
            .items_center()
            .gap_1()
            .line_height(px(16.))
            .invisible()
            .group_hover("chat-message", |b| b.visible())
            .child(
                t.muted(time)
                    .debug_selector(move || format!("message-time-{index}"))
                    .flex_shrink_0()
                    .whitespace_nowrap(),
            )
            .when_some(
                row.model.as_deref().filter(|m| !m.is_empty()),
                |b, model| {
                    let model = SharedString::from(model.to_owned());
                    b.child(t.muted("·")).child(
                        t.muted(model.clone())
                            .id(("reply-model", index))
                            .debug_selector(move || format!("reply-model-{index}"))
                            .min_w_0()
                            .truncate()
                            .tooltip(ui::hint(t, model)),
                    )
                },
            ),
    )
}

fn activity_label(row: &Row, lang: crate::i18n::Locale) -> String {
    match &row.kind {
        RowKind::Thinking(Some(ms)) if *ms < 1000 => {
            format!("{} · {ms} ms", lang.get(Key::Thought))
        }
        RowKind::Thinking(Some(ms)) => {
            format!("{} · {:.1} s", lang.get(Key::Thought), *ms as f64 / 1000.)
        }
        RowKind::Thinking(None) => lang.get(Key::Thought).to_owned(),
        RowKind::Tool(s) => Activity::tool_label(s, lang),
        _ => lang.get(Key::Tool).to_owned(),
    }
}

fn current_line(text: &str) -> &str {
    text.rsplit(['\n', '\r']).next().unwrap_or_default()
}

pub(super) fn activity_preview(t: Theme) -> Div {
    bar()
        .w_full()
        .h(px(40.))
        .pl(px(ACTIVITY_INSET + 8.))
        .pr_6()
        .gap_2()
        .overflow_hidden()
        .child(
            div()
                .debug_selector(|| "thought-dot".into())
                .size(px(6.))
                .rounded_full()
                .bg(rgb(t.accent)),
        )
}

pub(super) fn thinking_preview(text: &str, style: TranscriptContext) -> AnyElement {
    let t = style.theme;
    activity_preview(t)
        .child(t.muted(style.lang.get(Key::Thinking)).flex_shrink_0())
        .child(
            div()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start()
                .text_size(px(ui::LABEL))
                .text_color(rgb(t.muted))
                .child(current_line(text).to_owned()),
        )
        .into_any_element()
}

pub(super) fn diff(source: &str, t: Theme) -> Styles {
    let mut start = 0;
    source
        .split_inclusive('\n')
        .filter_map(|line| {
            let range = start..start + line.len();
            start += line.len();
            let color = match line.as_bytes().first()? {
                b'+' => t.added,
                b'-' => t.removed,
                _ => return None,
            };
            Some((
                range,
                HighlightStyle {
                    background_color: Some(rgb(color).into()),
                    ..Default::default()
                },
            ))
        })
        .collect()
}

// Logical message, source page offset and block (or table cell) within the page.
use crate::ui::input::inline::{BlockId, Quote};

#[derive(Default)]
pub struct Reading {
    pub(in crate::desktop) glass: std::rc::Rc<glass::Glass>,
    pub(super) revision: u64,
    media: media::Cache,
    expanded: HashSet<usize>,
    user_pages: HashMap<usize, usize>,
    table_scroll: RefCell<HashMap<(usize, usize), ScrollHandle>>,
    selection: Option<selection::Selection>,
    quotes: Vec<Quote>,
    reveal: Option<(BlockId, usize)>,
}
impl Reading {
    pub fn end_turn(&mut self, start: usize) {
        self.revision += 1;
        self.media.clear_from(start);
        self.user_pages.retain(|&i, _| i < start);
        self.expanded.retain(|&i| i < start);
        self.table_scroll.get_mut().retain(|&(i, _), _| i < start);
    }
}

impl Chat {
    fn branch_button(
        index: usize,
        key: Key,
        target: WeakEntity<crate::Desktop>,
        style: TranscriptContext,
    ) -> Stateful<Div> {
        let TranscriptContext { theme: t, lang, .. } = style;
        let (id, icon) = if key == Key::Edit {
            ("edit", Icon::New)
        } else {
            ("branch", Icon::Fork)
        };
        let label = lang.get(if key == Key::Edit { Key::EditSend } else { key });
        t.icon_button((id, index), label, icon.draw(15.).text_color(rgb(t.muted)))
            .debug_selector(move || format!("{id}-{index}"))
            .w(px(28.))
            .on_click(move |_, w, cx| {
                let _ = target.update(cx, |s, cx| {
                    if style.current(s).is_some() {
                        s.message_action(index, key, w, cx);
                    }
                });
            })
    }

    pub(super) fn transcript_row(
        &self,
        index: usize,
        row: &Row,
        (position, page): (usize, Page),
        view: WeakEntity<crate::Desktop>,
        style: TranscriptContext,
        can_branch: bool,
    ) -> AnyElement {
        let TranscriptContext { theme: t, lang, .. } = style;
        if matches!(row.kind, RowKind::Assistant | RowKind::Stopped)
            && (page.end < row.body.len() || row.running || !self.activity.is_final_reply(index))
        {
            return self
                .reading
                .assistant_message(index, row, page, view, style, None);
        }
        let mut actions = bar()
            .gap_0()
            .invisible()
            .group_hover("chat-message", |b| b.visible());
        if can_branch
            && let Some(key) = row.branch_action()
            && (key != Key::Edit || self.idle())
        {
            actions = actions.child(Self::branch_button(index, key, view.clone(), style));
        }
        let copy_view = view.clone();
        let copy = t
            .icon_button(
                ("copy", index),
                lang.get(Key::Copy),
                Icon::Copy.draw(15.).text_color(rgb(t.muted)),
            )
            .debug_selector(move || format!("message-copy-{index}"))
            .w(px(30.))
            .on_click(move |_, _, cx| {
                let _ = copy_view.update(cx, |s, cx| {
                    if style.current(s).is_some() {
                        s.copy_message(index, false, cx);
                    }
                });
            });
        match &row.kind {
            RowKind::User | RowKind::Reply | RowKind::Skipped => {
                let message = if row.kind == RowKind::Skipped {
                    bar()
                        .justify_end()
                        .px_6()
                        .py_2()
                        .child(t.muted(lang.get(Key::Skipped)))
                } else {
                    self.reading.user_message(
                        (index, position),
                        row,
                        page,
                        view,
                        style,
                        actions.child(copy),
                    )
                };
                message
                    .group("chat-message")
                    .when_some(message_details(index, row, t), |b, time| {
                        b.pb(px(20.)).child(time.absolute().right_6().bottom_0())
                    })
                    .into_any_element()
            }
            RowKind::Assistant | RowKind::Stopped | RowKind::Question(_) => {
                if self.activity.is_final_reply(index) {
                    actions = self.answer_controls(actions, index, view.clone(), style);
                }
                let actions = actions
                    .child(copy)
                    .when_some(message_details(index, row, t), |b, details| {
                        b.child(details.ml_2())
                    });
                if self.activity.collapsed(index) {
                    return self.folded_answer(index, actions, style, view);
                }
                self.reading
                    .assistant_message(index, row, page, view, style, Some(actions))
            }
            RowKind::Thinking(_) | RowKind::Tool(_) => self
                .reading
                .activity_row(index, row, position, view, style, copy),
        }
    }
}

impl Reading {
    fn code_block(
        &self,
        id: BlockId,
        language: String,
        mut code: markdown::RichText,
        style: TranscriptContext,
        view: WeakEntity<crate::Desktop>,
    ) -> Div {
        let TranscriptContext { theme: t, lang, .. } = style;
        let (index, _, part) = id;
        let source = code.text.clone();
        let copy_view = view.clone();
        // Keep the final newline for copying without laying out an extra line.
        if code.text.ends_with('\n') {
            code.text.pop();
        }
        syntax::highlight(&code.text, &language, 0, t, &mut code.styles);
        let copy = t
            .button(("copy-code", part), lang.get(Key::Copy), false)
            .debug_selector(move || format!("copy-code-{index}-{part}"))
            .h(px(24.))
            .px_2()
            .gap_1()
            .text_size(px(12.))
            .text_color(rgb(t.muted))
            .child(Icon::Copy.draw(13.))
            .on_click(move |_, _, cx| {
                let _ = copy_view.update(cx, |s, cx| s.copy_text(source.clone(), cx));
            });
        let header = bar()
            .h(px(28.))
            .line_height(px(16.))
            .pl_3()
            .pr_1()
            .border_b_1()
            .border_color(rgb(t.line))
            .child(
                t.muted(language)
                    .debug_selector(move || format!("code-language-{index}-{part}"))
                    .min_w_0()
                    .font_weight(FontWeight::MEDIUM)
                    .flex_1()
                    .truncate(),
            )
            .child(copy);
        let body = self
            .selectable(id, code, (style, true), div(), view)
            .pt_1()
            .pb_2();
        markdown::code_block(column().w_full(), t)
            .debug_selector(move || format!("code-block-{index}-{part}"))
            .border_1()
            .border_color(rgb(t.line))
            .child(header)
            .child(body)
    }

    fn answer_blocks(
        &self,
        index: usize,
        page: Page,
        blocks: impl IntoIterator<Item = Block>,
        style: TranscriptContext,
        view: WeakEntity<crate::Desktop>,
        folded: bool,
    ) -> Vec<AnyElement> {
        let t = style.theme;
        let mut elements = Vec::new();
        // Allocate one selection ID per text block or table cell.
        let mut part = 0;
        for block in blocks {
            let mut container = div()
                .w_full()
                .text_size(px(t.chat_size))
                .line_height(px(t.chat_size + 10.));
            let id = (index, page.start, part);
            let block = match block {
                Block::Text(text) => text,
                Block::Heading(level, text) => {
                    use pulldown_cmark::HeadingLevel::*;
                    let size = match level {
                        H1 => 19.,
                        H2 => 17.,
                        _ => 16.,
                    } + t.chat_size
                        - ui::BODY;
                    container = markdown::heading(container, size)
                        .line_height(px(size + 8.))
                        .when(!folded && (page.start != 0 || part > 0), |b| b.mt_2());
                    text
                }
                Block::Image(url, alt) => {
                    elements.push(
                        self.media_view(id, url, alt, style, view.clone())
                            .into_any_element(),
                    );
                    part += 1;
                    continue;
                }
                Block::Code(language, text) => {
                    elements.push(
                        self.code_block(id, language, text, style, view.clone())
                            .into_any_element(),
                    );
                    part += 1;
                    continue;
                }
                Block::Table(table) => {
                    let count = table.rows.len() * table.columns.len();
                    elements.push(
                        self.table(id, page, table, style, view.clone())
                            .into_any_element(),
                    );
                    part += count;
                    continue;
                }
            };
            if folded {
                container = container
                    .flex_shrink_0()
                    .line_height(px(t.chat_size + 10.))
                    .line_clamp(3);
            }
            elements.push(
                self.selectable(id, block, (style, false), container, view.clone())
                    .into_any_element(),
            );
            part += 1;
        }
        elements
    }

    fn assistant_message(
        &self,
        index: usize,
        row: &Row,
        page: Page,
        view: WeakEntity<crate::Desktop>,
        style: TranscriptContext,
        actions: Option<Div>,
    ) -> AnyElement {
        let TranscriptContext { theme: t, lang, .. } = style;
        let first = page.start == 0;
        let last = page.end == row.body.len();
        let mut message = column().id(("message", index)).w_full().flex_1().gap_2();
        if first && row.kind != RowKind::Assistant {
            let header = bar()
                .gap_2()
                .when(matches!(row.kind, RowKind::Question(_)), |b| {
                    b.child(t.muted(lang.get(Key::Question)))
                })
                .when(row.kind == RowKind::Stopped, |b| {
                    b.child(t.muted(lang.get(Key::Stopped)))
                });
            message = message.child(header);
        }
        message = message.children(self.answer_blocks(
            index,
            page,
            markdown(&page.source(&row.body), t),
            style,
            view,
            false,
        ));
        if let RowKind::Question(options) = &row.kind {
            for option in options {
                message = message.child(
                    div()
                        .rounded(px(ui::RADIUS))
                        .bg(rgb(t.faint))
                        .py_1()
                        .px_3()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(option.label.clone()),
                        )
                        .when_some(option.description.clone(), |b, text| b.child(t.muted(text))),
                );
            }
        }
        bar()
            .w_full()
            .group("chat-message")
            .items_start()
            .px_6()
            .when(first, |b| b.pt_2())
            .when(!first && !page.continuation(), |b| b.pt_3())
            .when(last, |b| b.pb_2())
            .child(message.children(actions))
            .into_any_element()
    }
    fn activity_row(
        &self,
        index: usize,
        row: &Row,
        position: usize,
        view: WeakEntity<crate::Desktop>,
        style: TranscriptContext,
        copy: Stateful<Div>,
    ) -> AnyElement {
        let TranscriptContext { theme: t, lang, .. } = style;
        let thinking = matches!(row.kind, RowKind::Thinking(_));
        let expanded = self.expanded.contains(&index);
        let icon = if row.failed {
            Icon::Close
        } else if thinking {
            Icon::NotebookPen
        } else if row.running {
            Icon::Terminal
        } else {
            Icon::Check
        };
        let toggle = view.clone();
        let label = activity_label(row, lang);
        let inspect = view.clone();
        let inspect_tool = move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
            let _ = inspect.update(cx, |app, cx| {
                if style.current(app).is_some() {
                    app.inspect_tool(index, w, cx);
                }
            });
        };
        let button = bar()
            .id(("expand", index))
            .debug_selector(|| "activity-toggle".into())
            .h(px(ui::CONTROL))
            .flex_1()
            .min_w_0()
            .px_2()
            .on_click(move |_, _, cx| {
                let _ = toggle.update(cx, |app, cx| {
                    let Some(chat) = style.current(app) else {
                        return;
                    };
                    chat.reading.revision += 1;
                    if !chat.reading.expanded.remove(&index) {
                        chat.list.pause_following_tail();
                        chat.reading.expanded.insert(index);
                    }
                    chat.list.remeasure_items(position..position + 1);
                    cx.notify()
                });
            });
        let title = bar()
            .min_w_0()
            .flex_1()
            .when(row.running && !thinking, |b| {
                b.child(lang.get(Key::Running))
            })
            .when(row.failed, |b| b.child(lang.get(Key::Failed)))
            .child(div().min_w_0().truncate().child(label));
        let header = bar()
            .gap_1()
            .text_color(rgb(if row.failed { t.bad } else { t.muted }))
            .child(super::ActivityToggle {
                button,
                title: title.into_any_element(),
                icon,
                cycling: false,
                expanded,
                theme: t,
            })
            .when(!thinking && !row.running, |b| {
                b.child(
                    t.icon_button(
                        ("inspect-tool", index),
                        lang.get(Key::Workspace),
                        Icon::RightPanel.draw(15.),
                    )
                    .w(px(26.))
                    .invisible()
                    .group_hover("activity-row", |b| b.visible())
                    .on_click(inspect_tool),
                )
            })
            .child(
                copy.invisible()
                    .group_hover("activity-row", |b| b.visible()),
            );
        let block = column()
            .group("activity-row")
            .w_full()
            .pl(px(ACTIVITY_INSET))
            .pr_6()
            .child(header);
        if !expanded {
            return block
                .when(row.failed, |b| {
                    b.child(
                        t.muted(row.body.lines().next().unwrap_or_default().to_owned())
                            .px_2()
                            .truncate(),
                    )
                })
                .into_any_element();
        }
        let mut content = block;
        if thinking {
            return content
                .child(
                    self.text(
                        (index, 0, 0),
                        row.body.clone(),
                        vec![(
                            0..row.body.len(),
                            HighlightStyle {
                                color: Some(rgb(t.muted).into()),
                                ..Default::default()
                            },
                        )],
                        (style, false),
                        div()
                            .w_full()
                            .ml_2()
                            .pl_3()
                            .border_l_2()
                            .border_color(rgb(t.line)),
                        view,
                    ),
                )
                .into_any_element();
        }
        if let RowKind::Tool(summary) = &row.kind
            && !summary.is_empty()
        {
            content = content.child(div().px_2().text_size(px(ui::LABEL)).child(summary.clone()));
        }
        if let Some(detail) = &row.detail {
            content = content.child(self.text(
                (index, 0, 1),
                detail.clone(),
                diff(detail, t),
                (style, true),
                div().w_full(),
                view.clone(),
            ));
        }
        if !row.body.is_empty() {
            content = content
                .child(t.muted(lang.get(Key::Tool)).px_2().pt_1())
                .child(self.text(
                    (index, 0, 0),
                    row.body.clone(),
                    vec![],
                    (style, true),
                    div().w_full(),
                    view,
                ));
        }
        content.into_any_element()
    }
    fn table(
        &self,
        (index, offset, first): BlockId,
        page: Page,
        table: Table,
        style: TranscriptContext,
        view: WeakEntity<crate::Desktop>,
    ) -> Stateful<Div> {
        use pulldown_cmark::Alignment;

        let t = style.theme;
        let columns = table.columns.len();
        let header = !page.continuation();
        let last = page.table.is_none_or(|t| t.last);
        let mut grid = column()
            .debug_selector(move || format!("table-grid-{index}-{header}-{first}"))
            .w_full()
            .min_w(px(120. * columns as f32));
        for (r, cells) in table
            .rows
            .into_iter()
            .enumerate()
            .skip(usize::from(!header))
        {
            let mut row = markdown::table_row(r)
                .w_full()
                .id(("row", r))
                .role(Role::Row)
                .when(r == 0, |d| d.bg(rgb(t.surface)))
                .when(r > 0, |d| d.border_t_1().border_color(rgb(t.line)))
                .when(r > 0 && r % 2 == 0, |d| d.bg(rgb(t.faint)));
            for (c, (cell, align)) in cells.into_iter().zip(&table.columns).enumerate() {
                let slot = markdown::table_cell()
                    .overflow_hidden()
                    .when(c > 0, |d| d.border_l_1().border_color(rgb(t.line)))
                    .px_3()
                    .py_2()
                    .text_align(match align {
                        Alignment::Center => TextAlign::Center,
                        Alignment::Right => TextAlign::Right,
                        Alignment::None | Alignment::Left => TextAlign::Left,
                    });
                let cell = self.selectable(
                    (index, offset, first + r * columns + c),
                    cell,
                    (style, false),
                    slot,
                    view.clone(),
                );
                row = row.child(cell.id(("cell", c)).role(if r == 0 {
                    Role::ColumnHeader
                } else {
                    Role::Cell
                }));
            }
            grid = grid.child(row);
        }
        div()
            .id(("table", first))
            .role(Role::Table)
            .w_full()
            .border_l_1()
            .border_r_1()
            .border_color(rgb(t.line))
            .when(header, |d| d.mt_2().border_t_1().rounded_t(px(ui::RADIUS)))
            .when(last, |d| d.mb_2().border_b_1().rounded_b(px(ui::RADIUS)))
            .overflow_x_scroll()
            .when_some(page.table, |d, table| {
                let mut scroll = self.table_scroll.borrow_mut();
                d.track_scroll(scroll.entry((index, table.start)).or_default())
            })
            .child(grid)
    }
}
#[cfg(test)]
mod tests {
    use super::{Block, diff, markdown};

    #[test]
    fn missing_and_invalid_message_times_stay_hidden() {
        let theme = super::Theme::new(gpui::WindowAppearance::Light);
        let mut row = super::Row::new(super::RowKind::User, "Hello");
        for timestamp in [None, Some(0), Some(u64::MAX)] {
            row.timestamp_ms = timestamp;
            assert!(super::message_details(0, &row, theme).is_none());
        }
    }

    #[test]
    fn right_click_selection_stays_in_its_message_and_block() {
        let mut reading = super::Reading::default();
        reading.begin((4, 0, 1), "a中文b".into(), 7..7, 1);
        reading.extend((4, 0, 1), "a中文b", 1..1, false);
        assert_eq!(reading.selected(4), Some("中文"));
        assert_eq!(reading.selected(3), None);
        assert!(reading.contains((4, 0, 1), Some(4)));
        assert!(!reading.contains((4, 0, 2), Some(4)));
        assert!(!reading.contains((4, 425, 1), Some(4)));
        assert!(!reading.contains((4, 0, 1), Some(0)));
        assert!(!reading.contains((4, 0, 1), Some(7)));
    }

    #[test]
    fn thinking_preview_follows_stream_until_a_line_break() {
        let mut body = String::new();
        for (delta, expected) in [
            ("第一句。", "第一句。"),
            ("第二句！", "第一句。第二句！"),
            ("\r", ""),
            ("\n下一", "下一"),
            ("行", "下一行"),
            ("\n\n第三行\n第四行", "第四行"),
            ("\n", ""),
        ] {
            body.push_str(delta);
            assert_eq!(super::current_line(&body), expected);
        }
        let long = "👩‍💻".repeat(80);
        assert_eq!(super::current_line(&long), long);
    }

    #[test]
    fn finished_turn_closes_only_its_own_details() {
        let mut r = super::Reading::default();
        r.expanded.extend([1, 4, 6]);
        r.end_turn(4);
        assert_eq!(r.expanded.into_iter().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn selection_preserves_markdown_inside_and_outside_the_range() {
        let t = super::Theme::new(gpui::WindowAppearance::Light);
        let Block::Text(block) = markdown("**中文** 和 `code` *end*", t).remove(0) else {
            panic!("expected text")
        };
        let start = block.text.find('文').unwrap();
        let end = block.text.find("de").unwrap();
        let styles = super::selection::selection_styles(block.styles, start..end, t);
        let spans: Vec<_> = styles.iter().map(|(r, _)| &block.text[r.clone()]).collect();
        assert_eq!(spans, ["中", "文", " 和 ", "co", "de", "end"]);
        for (range, style) in &styles {
            if (start..end).contains(&range.start) {
                assert_eq!(style.background_color, Some(gpui::rgb(t.highlight).into()));
            }
        }
        assert_eq!(styles[1].1.font_weight, Some(gpui::FontWeight::BOLD));
        assert_eq!(styles[3].1.color, Some(gpui::rgb(t.ink).into()));
        assert_eq!(
            styles[4].1.background_color,
            Some(gpui::rgb(t.faint).into())
        );
        assert_eq!(styles[5].1.font_style, Some(gpui::FontStyle::Italic));
    }

    #[test]
    fn formatted_ranges_preserve_unicode() {
        let t = super::Theme::new(gpui::WindowAppearance::Light);
        let blocks = markdown(
            "# 示例\n\n**中文** 和 `code`\n\n```rust\nlet x = 1;\n```",
            t,
        );
        let Block::Text(block) = &blocks[1] else {
            panic!("expected text")
        };
        let text = &block.text;
        let ranges = &block.styles;
        assert!(text.contains("中文 和 code"));
        assert!(ranges.iter().any(|(r, _)| &text[r.clone()] == "中文"));
        let edits = "- 旧\n+ 新";
        let colors = diff(edits, t);
        assert_eq!(colors.len(), 2);
        assert_eq!(&edits[colors[1].0.clone()], "+ 新");
    }
}
