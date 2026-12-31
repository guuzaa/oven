use super::markdown::{self, RenderBlock, Styles, Table, markdown};
use super::{
    Activity, Block, BlockKind, Icon, Key, Session, Theme, TranscriptContext, bar, column,
};
use super::{branch_arrow, hover::HoverGroup, menu_arrow};
use crate::{
    desktop::session::activity::RenderSlice, i18n::Locale, model::outcome::TaskSource, ui,
};
use oven_app::NodeInfo;
use std::sync::Arc;
mod answers;
mod comparison;
mod files;
#[cfg(target_os = "macos")]
mod glyphs;
mod marker_layer;
mod marks;
mod media;
use super::glass;
pub(in crate::desktop) use marks::Marks;
mod passage;
pub(super) mod read_only;
mod results;
mod selection;
mod stream;
mod syntax;
mod user;
mod waiting;
pub use files::FileList;
use gpui::{prelude::*, *};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};

const ACTIVITY_INSET: f32 = 32.;
pub(super) const BUBBLE_WIDTH: f32 = 0.7;

fn message_time_label(
    date: chrono::DateTime<chrono::Local>,
    now: chrono::DateTime<chrono::Local>,
    lang: Locale,
) -> String {
    use chrono::Datelike;
    let seconds = (now - date).num_seconds().max(0) as u64;
    if seconds < 86_400 {
        return lang.age(seconds);
    }
    if date.iso_week() == now.iso_week() {
        let days = match lang {
            Locale::Zh => [
                "星期一",
                "星期二",
                "星期三",
                "星期四",
                "星期五",
                "星期六",
                "星期日",
            ],
            Locale::En => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
            Locale::Ja => [
                "月曜日",
                "火曜日",
                "水曜日",
                "木曜日",
                "金曜日",
                "土曜日",
                "日曜日",
            ],
            Locale::Ko => [
                "월요일",
                "화요일",
                "수요일",
                "목요일",
                "금요일",
                "토요일",
                "일요일",
            ],
        };
        let day = days[date.weekday().num_days_from_monday() as usize];
        return format!("{day} {}", date.format("%H:%M"));
    }
    date.format("%Y-%m-%d %H:%M").to_string()
}

fn message_time(index: usize, row: &Block, t: Theme, lang: Locale) -> Option<Stateful<Div>> {
    let date = super::local_datetime(row.timestamp_ms?)?;
    let label = message_time_label(date, chrono::Local::now(), lang);
    let exact = date.format("%Y-%m-%d %H:%M:%S").to_string();
    Some(
        t.muted(label)
            .id(("message-time", index))
            .debug_selector(move || format!("message-time-{index}"))
            .min_w_0()
            .truncate()
            .tooltip(ui::hint(t, exact)),
    )
}

fn message_menu(
    index: usize,
    row: &Block,
    target: WeakEntity<crate::Desktop>,
    style: TranscriptContext,
) -> Stateful<Div> {
    let TranscriptContext { theme: t, lang, .. } = style;
    let mut label = lang.get(Key::MessageActions).to_string();
    if let Some(model) = row.model.as_deref() {
        label.push_str(&format!(" · {model}"));
    }

    t.icon_button(("message-more", index), label, "⋯")
        .debug_selector(move || format!("message-more-{index}"))
        .w(px(28.))
        .text_color(rgb(t.muted))
        .on_click(move |_, w, cx| {
            let _ = target.update(cx, |app, cx| {
                if style.current(app).is_some() {
                    app.show_menu(
                        w.mouse_position(),
                        crate::desktop::menu::Subject::MessageMore(index),
                    );
                    cx.notify();
                }
            });
        })
}

fn activity_label(row: &Block, lang: crate::i18n::Locale) -> String {
    match &row.kind {
        BlockKind::Thinking(Some(ms)) if *ms < 1000 => {
            format!("{} · {ms} ms", lang.get(Key::Thought))
        }
        BlockKind::Thinking(Some(ms)) => {
            format!("{} · {:.1} s", lang.get(Key::Thought), *ms as f64 / 1000.)
        }
        BlockKind::Thinking(None) => lang.get(Key::Thought).to_owned(),
        BlockKind::Tool(s) => Activity::tool_label(s, lang),
        _ => lang.get(Key::Tool).to_owned(),
    }
}

fn activity_state(row: &Block) -> (Icon, Option<Key>) {
    if matches!(row.kind, BlockKind::Thinking(_)) {
        return (Icon::Brain, None);
    }
    let status = row
        .tool_status
        .or(row.failed.then_some(Key::Failed))
        .or(row.running.then_some(Key::Running));
    match status {
        Some(_) => (Icon::Terminal, status),
        None => (Icon::Check, None),
    }
}

fn current_line(text: &str) -> &str {
    text.rsplit(['\n', '\r']).next().unwrap_or_default()
}

pub(super) fn activity_preview() -> Div {
    bar()
        .w_full()
        .h(px(40.))
        .pl(px(ACTIVITY_INSET + 8.))
        .pr_6()
        .overflow_hidden()
}

pub(super) fn thinking_preview(text: &str, style: TranscriptContext) -> AnyElement {
    let t = style.theme;
    activity_preview()
        .child(
            Icon::Brain
                .draw(15.)
                .text_color(rgb(t.accent))
                .debug_selector(|| "thought-icon".into()),
        )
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

// Logical message, source slice offset and block (or table cell) within the slice.
use crate::ui::input::inline::{BlockId, Quote};

#[derive(Default)]
pub struct Reading {
    #[cfg(target_os = "macos")]
    glyphs: RefCell<glyphs::Warmup>,
    pub(in crate::desktop) glass: std::rc::Rc<glass::Glass>,
    pub(super) revision: u64,
    media: media::Cache,
    expanded: HashSet<usize>,
    file_lists: HashMap<usize, bool>,
    user_slices: HashMap<usize, usize>,
    table_scroll: RefCell<HashMap<(usize, usize), ScrollHandle>>,
    selection: Option<selection::Selection>,
    quotes: Vec<Quote>,
    pub(in crate::desktop) recovered_sides: Vec<Quote>,
    side_drafts: Vec<(crate::desktop::LocalSessionId, Quote)>,
    marks: Marks,
    reveal: Option<(BlockId, usize)>,
}
impl Reading {
    pub fn end_turn(&mut self, start: usize) {
        self.revision += 1;
        self.media.clear_from(start);
        self.file_lists.retain(|&i, _| i < start);
        self.expanded.retain(|&i| i < start);
        self.table_scroll.get_mut().retain(|&(i, _), _| i < start);
    }
}

impl Session {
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
        row: &Block,
        (position, slice): (usize, RenderSlice),
        view: WeakEntity<crate::Desktop>,
        style: TranscriptContext,
        can_branch: bool,
    ) -> AnyElement {
        let TranscriptContext { theme: t, lang, .. } = style;
        if matches!(row.kind, BlockKind::Assistant | BlockKind::Stopped)
            && (slice.end < row.body.len() || row.running || !self.activity.is_final_reply(index))
        {
            return self
                .reading
                .assistant_message(index, row, slice, view, style, None)
                .into_any_element();
        }
        let hover = HoverGroup::default();
        let mut actions = bar().gap_0().min_w_0().flex_shrink(1.);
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
        let message = match &row.kind {
            BlockKind::Watch(id, key) => bar()
                .debug_selector(move || format!("watch-notice-{index}"))
                .px_6()
                .py_2()
                .child(Icon::Clock.draw(14.).text_color(rgb(t.muted)))
                .child(
                    t.muted(crate::model::watch::label(lang, *id, *key))
                        .min_w_0()
                        .truncate(),
                ),
            BlockKind::User | BlockKind::Reply | BlockKind::Skipped => {
                let controls = hover.controls(actions.child(copy));
                let message = if row.kind == BlockKind::Skipped {
                    bar()
                        .justify_end()
                        .px_6()
                        .py_2()
                        .child(t.muted(lang.get(Key::Skipped)))
                } else {
                    self.user_message((index, position), row, slice, view, style, controls)
                };
                message.when_some(message_time(index, row, t, lang), |b, time| {
                    let time = div().line_height(px(16.)).child(time.flex_shrink_0());
                    b.pb(px(20.))
                        .child(hover.controls(time.absolute().right_6().bottom_0()))
                })
            }
            BlockKind::Assistant | BlockKind::Stopped | BlockKind::Question(_) => {
                let final_reply = self.activity.is_final_reply(index);
                let actions = bar()
                    .gap_0()
                    .min_w_0()
                    .flex_shrink(1.)
                    .when(final_reply, |b| {
                        b.when_some(message_time(index, row, t, lang), |b, time| {
                            b.child(time.mr_2())
                        })
                    })
                    .child(copy)
                    .child(actions)
                    .when(final_reply, |b| {
                        b.child(message_menu(index, row, view.clone(), style))
                    });
                let actions = bar()
                    .gap_0()
                    .min_w_0()
                    .children(self.retry_stopped(index, can_branch, style, view.clone()))
                    .child(hover.controls(actions));
                let actions = column()
                    .gap_1()
                    .children(self.results((index, position), &view, style))
                    .child(actions);
                self.reading
                    .assistant_message(index, row, slice, view, style, Some(actions))
            }
            BlockKind::Thinking(_) | BlockKind::Tool(_) => {
                self.activity_row((index, position), row, view, style, copy, &hover)
            }
        };
        hover
            .row(message.id(("message-hover", index)))
            .into_any_element()
    }
}

impl Reading {
    pub(super) fn question_body(
        &self,
        index: usize,
        text: String,
        style: TranscriptContext,
        view: WeakEntity<crate::Desktop>,
    ) -> Div {
        let row = Block::new(BlockKind::Question(Vec::new()), text);
        column().gap_2().w_full().children(self.answer_blocks(
            index,
            RenderSlice::whole(&row),
            markdown(&row.body, style.theme),
            style,
            view,
        ))
    }

    fn code_block(
        &self,
        id: BlockId,
        language: String,
        mut code: markdown::RichText,
        style: TranscriptContext,
        view: WeakEntity<crate::Desktop>,
    ) -> Stateful<Div> {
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
                t.muted_marquee(language)
                    .debug_selector(move || format!("code-language-{index}-{part}"))
                    .min_w_0()
                    .font_weight(FontWeight::MEDIUM)
                    .flex_1()
                    .truncate(),
            )
            .child(copy);
        let code_size = (t.session_size - 1.).max(12.);
        let body = self
            .selectable(id, code, (style, true), div(), view)
            .text_size(px(code_size))
            .line_height(px(code_size + 8.))
            .pt_1()
            .pb_2();
        markdown::code_block(column().w_full(), t)
            .id(("code-block", part))
            .debug_selector(move || format!("code-block-{index}-{part}"))
            .border_1()
            .border_color(rgb(t.line))
            .child(header)
            .child(body)
    }

    fn answer_blocks(
        &self,
        index: usize,
        slice: RenderSlice,
        blocks: impl IntoIterator<Item = RenderBlock>,
        style: TranscriptContext,
        view: WeakEntity<crate::Desktop>,
    ) -> Vec<AnyElement> {
        let t = style.theme;
        let mut elements = Vec::new();
        // Allocate one selection ID per text block or table cell.
        let mut part = 0;
        let mut previous_marker = false;
        for block in blocks {
            let follows_marker = std::mem::take(&mut previous_marker);
            let mut container = div()
                .w_full()
                .text_size(px(t.session_size))
                .line_height(px(t.session_size + 10.));
            let id = (index, slice.start, part);
            let mut block = match block {
                RenderBlock::Text(text) => text,
                RenderBlock::Heading(level, text) => {
                    use pulldown_cmark::HeadingLevel::*;
                    let size = match level {
                        H1 => 18.,
                        H2 => 16.,
                        _ => 15.,
                    } + t.session_size
                        - ui::BODY;
                    container = markdown::heading(container, size)
                        .line_height(px(size + 8.))
                        .when(slice.start != 0 || part > 0, |b| b.mt_3());
                    text
                }
                RenderBlock::Image(url, alt) => {
                    elements.push(
                        self.media_view(id, url, alt, style, view.clone())
                            .into_any_element(),
                    );
                    part += 1;
                    continue;
                }
                RenderBlock::Code(language, text) => {
                    elements.push(
                        self.code_block(id, language, text, style, view.clone())
                            .into_any_element(),
                    );
                    part += 1;
                    continue;
                }
                RenderBlock::Table(table) => {
                    let count = table.rows.len() * table.columns.len();
                    elements.push(
                        self.table(id, slice, table, style, view.clone())
                            .into_any_element(),
                    );
                    part += count;
                    continue;
                }
            };
            let marker = block.take_marker();
            if let Some(marker) = marker {
                previous_marker = true;
                let color = if marker.contains('☑') {
                    t.good
                } else {
                    t.muted
                };
                let text = self.selectable(
                    id,
                    block,
                    (style, false),
                    container.flex_1().min_w_0(),
                    view.clone(),
                );
                elements.push(
                    div()
                        .flex()
                        .items_start()
                        .w_full()
                        .pl_2()
                        .gap_1()
                        .when(follows_marker, |d| d.mt(px(-5.)))
                        .text_size(px(t.session_size))
                        .line_height(px(t.session_size + 10.))
                        .child(div().flex_shrink_0().text_color(rgb(color)).child(marker))
                        .child(text)
                        .into_any_element(),
                );
            } else {
                elements.push(
                    self.selectable(id, block, (style, false), container, view.clone())
                        .into_any_element(),
                );
            }
            part += 1;
        }
        elements
    }

    fn assistant_message(
        &self,
        index: usize,
        row: &Block,
        slice: RenderSlice,
        view: WeakEntity<crate::Desktop>,
        style: TranscriptContext,
        actions: Option<Div>,
    ) -> Div {
        let TranscriptContext { theme: t, lang, .. } = style;
        let first = slice.start == 0;
        let last = slice.end == row.body.len();
        let mut message = column()
            .id(("message", index))
            .w_full()
            .flex_1()
            .gap(px(10.));
        if first && matches!(row.kind, BlockKind::Question(_)) {
            message = message.child(bar().child(t.muted(lang.get(Key::Question))));
        }
        let mut blocks = markdown(&slice.source(&row.body), t);
        if row.running
            && last
            && let Some(
                RenderBlock::Text(text)
                | RenderBlock::Heading(_, text)
                | RenderBlock::Code(_, text),
            ) = blocks.last_mut()
        {
            text.streaming = true;
        }
        let reports = if !row.running && style.panel == crate::desktop::Panel::Session {
            media::report_links(index, slice, &blocks, style, &view)
        } else {
            vec![]
        };
        message = message
            .children(self.answer_blocks(index, slice, blocks, style, view))
            .children(reports);
        if last && row.kind == BlockKind::Stopped {
            message = message.child(
                bar()
                    .debug_selector(move || format!("reply-stopped-{index}"))
                    .gap_1()
                    .child(Icon::Stop.draw(11.).text_color(rgb(t.muted)))
                    .child(t.muted(lang.get(Key::Stopped))),
            );
        }
        if let BlockKind::Question(options) = &row.kind {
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
            .items_start()
            .px_6()
            .when(first, |b| b.pt_2())
            .when(!first && !slice.continuation(), |b| {
                if slice.continues_list {
                    // Match the 10 px gap and -5 px margin within a list.
                    b.pt(px(5.))
                } else {
                    b.pt_3()
                }
            })
            .when(last, |b| {
                b.pb(if actions.is_some() { px(16.) } else { px(8.) })
            })
            .child(message.children(actions))
    }
}
impl Session {
    fn task_agent(&self, row: &Block) -> Option<&NodeInfo> {
        let task = row.task()?;
        let levels = &self.frame.levels;
        let mut matches = levels.subagents.iter().filter(|node| {
            node.parent == levels.agent_id
                && node.dialog.spawn_call.is_some()
                && match task {
                    TaskSource::Live(call) => node.dialog.spawn_call == Some(call),
                    TaskSource::Saved { message, ordinal } => {
                        node.dialog.spawn_position == Some((message, ordinal))
                    }
                }
        });
        let node = matches.next()?;
        matches.next().is_none().then_some(node)
    }

    fn task_button(
        &self,
        index: usize,
        row: &Block,
        style: TranscriptContext,
        view: &WeakEntity<crate::Desktop>,
    ) -> Option<Stateful<Div>> {
        let node = self.task_agent(row)?;
        let source = row.outcome.clone()?;
        let id = node.id;
        let call = node.dialog.spawn_call;
        let view = view.clone();
        let t = style.theme;
        let title = format!(
            "{} · {} · {}",
            style.lang.get(Key::Open),
            node.name,
            node.label
        );
        Some(
            t.control(("task-open-agent", index))
                .debug_selector(move || format!("task-open-agent-{}", id.0))
                .aria_label(title.clone())
                .tooltip(ui::hint(t, title))
                .h(px(ui::CONTROL))
                .px_1()
                .gap_1()
                .text_color(rgb(t.muted))
                .child(Icon::Bot.draw(15.))
                .child(t.muted_marquee(node.name.clone()).max_w(px(110.)))
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |desktop, cx| {
                        let Some(session) = style.current(desktop) else {
                            return;
                        };
                        if let Some(current) = Activity::block(&session.frame, index)
                            && current
                                .outcome
                                .as_ref()
                                .is_some_and(|outcome| Arc::ptr_eq(outcome, &source))
                            && session.task_agent(current).is_some_and(|agent| {
                                agent.id == id && agent.dialog.spawn_call == call
                            })
                        {
                            desktop.open_child(style.session, id, cx);
                        }
                    });
                }),
        )
    }

    fn activity_row(
        &self,
        (index, position): (usize, usize),
        row: &Block,
        view: WeakEntity<crate::Desktop>,
        style: TranscriptContext,
        copy: Stateful<Div>,
        hover: &HoverGroup,
    ) -> Div {
        let TranscriptContext { theme: t, lang, .. } = style;
        let thinking = matches!(row.kind, BlockKind::Thinking(_));
        let expanded = self.reading.expanded.contains(&index);
        let (icon, status) = activity_state(row);
        let toggle = view.clone();
        let label = activity_label(row, lang);
        let inspect = view.clone();
        let inspect_tool = move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
            let _ = inspect.update(cx, |app, cx| {
                if style.current(app).is_some() {
                    app.inspect_tool(style.session, index, w, cx);
                }
            });
        };
        let button = bar()
            .id(("expand", index))
            .debug_selector(|| "activity-toggle".into())
            .aria_label(match status {
                Some(status) => format!("{} · {label}", lang.get(status)),
                None => label.clone(),
            })
            .h(px(ui::CONTROL))
            .flex_1()
            .min_w_0()
            .px_2()
            .on_click(move |_, _, cx| {
                let _ = toggle.update(cx, |app, cx| {
                    let Some(session) = style.current(app) else {
                        return;
                    };
                    session.reading.revision += 1;
                    if !session.reading.expanded.remove(&index) {
                        session.list.pause_following_tail();
                        session.reading.expanded.insert(index);
                    }
                    session.list.remeasure_items(position..position + 1);
                    cx.notify()
                });
            });
        let title = bar()
            .min_w_0()
            .flex_1()
            .when_some(status, |b, status| {
                b.child(
                    div()
                        .debug_selector(|| "activity-status".into())
                        .child(lang.get(status)),
                )
            })
            .child(div().min_w_0().truncate().child(t.marquee(label)));
        let tools = bar()
            .gap_1()
            .when(!thinking && !row.running, |b| {
                b.child(
                    t.icon_button(
                        ("inspect-tool", index),
                        lang.get(Key::Workbench),
                        Icon::RightPanel.draw(15.),
                    )
                    .w(px(26.))
                    .on_click(inspect_tool),
                )
            })
            .child(copy);
        let header = bar()
            .gap_1()
            .text_color(rgb(if row.failed { t.bad } else { t.muted }))
            .child(super::HoverToggle {
                button,
                title: title.into_any_element(),
                icon: super::ToggleIcon::Activity(icon),
                expanded,
                theme: t,
            })
            .children(self.task_button(index, row, style, &view))
            .children(media::tool_images(index, &row.images, style, &view))
            .child(hover.controls(tools));
        let block = column()
            .w_full()
            .pl(px(ACTIVITY_INSET))
            .pr_6()
            .child(header);
        if !expanded {
            return block.when(row.failed && row.tool_status.is_none(), |b| {
                b.child(
                    t.muted_marquee(row.body.lines().next().unwrap_or_default().to_owned())
                        .px_2()
                        .truncate(),
                )
            });
        }
        let mut content = block;
        if thinking {
            return content.child(
                self.reading.text(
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
            );
        }
        if let BlockKind::Tool(summary) = &row.kind
            && !summary.is_empty()
        {
            content = content.child(div().px_2().text_size(px(ui::LABEL)).child(summary.clone()));
        }
        if let Some(detail) = &row.detail {
            content = content.child(self.reading.text(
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
                .child(self.reading.text(
                    (index, 0, 0),
                    row.body.clone(),
                    vec![],
                    (style, true),
                    div().w_full(),
                    view,
                ));
        }
        content
    }
}
impl Reading {
    fn table(
        &self,
        (index, offset, first): BlockId,
        slice: RenderSlice,
        mut table: Table,
        style: TranscriptContext,
        view: WeakEntity<crate::Desktop>,
    ) -> Stateful<Div> {
        use pulldown_cmark::Alignment;

        let t = style.theme;
        let columns = table.columns.len();
        let header = !slice.continuation();
        let last = slice.table.is_none_or(|t| t.last);
        let mut grid = column()
            .debug_selector(move || format!("table-grid-{index}-{header}-{first}"))
            .w_full()
            .text_size(px(t.session_size))
            .line_height(px(t.session_size + 10.))
            .min_w(px((8. * t.session_size).max(120.) * columns as f32));
        for (r, cells) in table
            .rows
            .into_iter()
            .enumerate()
            .skip(usize::from(!header))
        {
            let mut pictures = table.images.remove(&r).map(media::RowPictures::new);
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
                let id = (index, offset, first + r * columns + c);
                let button = pictures
                    .as_mut()
                    .and_then(|row| row.button(c, &cell.text, id, style, view.clone()));
                let mut cell = match &button {
                    Some((_, true)) => slot,
                    Some((_, false)) => {
                        slot.child(self.selectable(id, cell, (style, false), div(), view.clone()))
                    }
                    None => self.selectable(id, cell, (style, false), slot, view.clone()),
                };
                if let Some((button, _)) = button {
                    let line = bar().child(button);
                    cell = cell.child(match align {
                        Alignment::Center => line.justify_center(),
                        Alignment::Right => line.justify_end(),
                        Alignment::None | Alignment::Left => line,
                    });
                }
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
            .when_some(slice.table, |d, table| {
                let mut scroll = self.table_scroll.borrow_mut();
                d.track_scroll(scroll.entry((index, table.start)).or_default())
            })
            .child(grid)
    }
}
#[cfg(test)]
mod tests {
    use super::{RenderBlock, diff, markdown};

    #[test]
    fn failed_and_stopped_tools_never_show_a_success_check() {
        use super::{Block, BlockKind, Icon, Key, activity_state};
        let mut tool = Block::new(BlockKind::Tool("read".into()), "could not read file");
        tool.failed = true;
        for status in [None, Some(Key::TraceRejected), Some(Key::Stopped)] {
            tool.tool_status = status;
            let (icon, displayed) = activity_state(&tool);
            assert!(matches!(icon, Icon::Terminal));
            assert_eq!(displayed, status.or(Some(Key::Failed)));
        }
        tool.failed = false;
        tool.tool_status = None;
        assert!(matches!(activity_state(&tool), (Icon::Check, None)));
    }

    #[test]
    fn message_times_prioritize_age_then_the_local_calendar_week() {
        use super::{Locale, message_time_label};
        use chrono::{Local, TimeDelta, TimeZone};
        let date = Local.with_ymd_and_hms(2026, 1, 5, 13, 45, 0).unwrap();
        let label =
            |seconds| message_time_label(date, date + TimeDelta::seconds(seconds), Locale::Zh);
        assert_eq!(label(0), "刚刚");
        assert_eq!(label(60), "1 分钟前");
        assert_eq!(label(86_399), "23 小时前");
        assert_eq!(label(86_400), "星期一 13:45");
        assert_eq!(label(6 * 86_400), "星期一 13:45");
        assert_eq!(label(7 * 86_400 - 1), "2026-01-05 13:45");
        assert_eq!(label(7 * 86_400), "2026-01-05 13:45");

        let sunday = Local.with_ymd_and_hms(2026, 1, 4, 23, 45, 0).unwrap();
        let monday = Local.with_ymd_and_hms(2025, 12, 29, 13, 45, 0).unwrap();
        let new_year = Local.with_ymd_and_hms(2026, 1, 1, 13, 45, 0).unwrap();
        let previous_year = Local.with_ymd_and_hms(2025, 1, 1, 13, 45, 0).unwrap();
        assert_eq!(
            message_time_label(previous_year, new_year, Locale::En),
            "2025-01-01 13:45"
        );
        for (lang, day) in [
            (Locale::Zh, "星期一"),
            (Locale::En, "Mon"),
            (Locale::Ja, "月曜日"),
            (Locale::Ko, "월요일"),
        ] {
            assert_eq!(message_time_label(sunday, date, lang), lang.age(14 * 3600));
            assert_eq!(
                message_time_label(sunday, sunday + TimeDelta::days(1), lang),
                "2026-01-04 23:45"
            );
            assert_eq!(
                message_time_label(monday, new_year, lang),
                format!("{day} 13:45")
            );
            assert_eq!(message_time_label(monday, date, lang), "2025-12-29 13:45");
        }
    }

    #[test]
    fn missing_and_invalid_message_times_stay_hidden() {
        let theme = super::Theme::new(gpui::WindowAppearance::Light);
        let mut row = super::Block::new(super::BlockKind::User, "Hello");
        for timestamp in [None, Some(0), Some(u64::MAX)] {
            row.timestamp_ms = timestamp;
            assert!(super::message_time(0, &row, theme, super::Locale::En).is_none());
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
        r.file_lists.extend([(2, false), (5, true)]);
        r.end_turn(4);
        assert_eq!(r.file_lists.into_iter().collect::<Vec<_>>(), [(2, false)]);
        assert_eq!(r.expanded.into_iter().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn selection_preserves_markdown_inside_and_outside_the_range() {
        let t = super::Theme::new(gpui::WindowAppearance::Light);
        let RenderBlock::Text(block) = markdown("**中文** 和 `code` *end*", t).remove(0) else {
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
        assert_eq!(styles[1].1.font_weight, Some(gpui::FontWeight::SEMIBOLD));
        assert_eq!(styles[3].1.color, None);
        assert_eq!(styles[4].1.color, None);
        assert_eq!(styles[4].1.background_color, None);
        assert_eq!(&block.text[block.inline[0].clone()], "code");
        assert_eq!(styles[5].1.font_style, Some(gpui::FontStyle::Italic));
    }

    #[test]
    fn formatted_ranges_preserve_unicode() {
        let t = super::Theme::new(gpui::WindowAppearance::Light);
        let blocks = markdown(
            "# 示例\n\n**中文** 和 `code`\n\n```rust\nlet x = 1;\n```",
            t,
        );
        let RenderBlock::Text(block) = &blocks[1] else {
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
