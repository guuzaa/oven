use super::*;
use std::{cell::Cell, rc::Rc, time::Instant};

const RAIL: f32 = 28.;
const MARK: f32 = 16.;

#[derive(Default)]
pub(in crate::desktop) struct ChatLayout {
    sidebar_hidden: SpringState,
    sidebar_frame: Option<Instant>,
    width: Pixels,
    pub(super) composer_top: Rc<Cell<Option<Pixels>>>,
    drag: Option<Drag>,
    handles_until: Option<Instant>,
    pub(super) current: Cell<Option<(ChatId, usize)>>,
    pub(in crate::desktop) scroll: UniformListScrollHandle,
}

impl ChatLayout {
    pub(in crate::desktop) fn new(layout: &runtime::preferences::Layout) -> Self {
        Self {
            sidebar_hidden: SpringState {
                position: if layout.sidebar_open { 0. } else { 1. },
                velocity: 0.,
            },
            width: px(layout.chat_width),
            ..Default::default()
        }
    }
}

#[derive(Clone, Copy)]
struct Drag {
    start: Pixels,
    width: Pixels,
    right: bool,
}

fn constrain(width: Pixels, available: Pixels) -> Pixels {
    let max = (available - px(2. * RAIL)).max(px(0.));
    width.max(px(480.)).min(max)
}

impl Drag {
    fn resized(self, x: Pixels, available: Pixels) -> Pixels {
        // Keep the column centered while the grabbed edge tracks the pointer.
        let delta = if self.right {
            x - self.start
        } else {
            self.start - x
        };
        constrain(self.width + delta * 2., available)
    }
}

impl Desktop {
    pub(super) fn advance_sidebar(&mut self, w: &mut Window, cx: &App) {
        let welcome = self.active.is_none() && !self.navigation.loading();
        let target = if self.sidebar.open || welcome { 0. } else { 1. };
        let layout = &mut self.chat_layout;
        if layout.sidebar_frame.is_none() && layout.sidebar_hidden.position == target {
            return;
        }
        let now = cx.background_executor().now();
        let state = &mut layout.sidebar_hidden;
        if let Some(last) = layout.sidebar_frame {
            *state = ui::PANEL_SPRING.step(*state, target, (now - last).as_secs_f32());
        }
        if cx.reduce_motion()
            || self
                .active
                .is_none_or(|id| self.chats[&id].pending().is_some())
            || ui::PANEL_SPRING.is_settled(*state, target, 0.001)
        {
            *state = SpringState {
                position: target,
                velocity: 0.,
            };
            layout.sidebar_frame = None;
        } else {
            layout.sidebar_frame = Some(now);
            w.request_animation_frame();
        }
    }

    pub(super) fn visible_sidebar(&self, w: &Window) -> Pixels {
        sidebar::width(w) * (1. - self.chat_layout.sidebar_hidden.position)
    }

    fn available_width(&self, w: &Window) -> Pixels {
        w.viewport_size().width - self.visible_sidebar(w) - self.dock_reserved(w)
    }

    pub(super) fn chat_width(&self, w: &Window) -> Pixels {
        constrain(self.chat_layout.width, self.available_width(w))
    }

    fn expire_resize_handles(&mut self, cx: &mut Context<Self>) -> Option<Instant> {
        let deadline = self.chat_layout.handles_until?;
        if deadline > Instant::now() {
            return Some(deadline);
        }
        self.chat_layout.handles_until = None;
        cx.notify();
        None
    }

    fn show_resize_handles(&mut self, cx: &mut Context<Self>) {
        let mut until = Instant::now() + Duration::from_millis(1500);
        // Pointer movement extends the same timer without repainting each time.
        if self.chat_layout.handles_until.replace(until).is_some() {
            return;
        }
        cx.notify();
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(until.saturating_duration_since(Instant::now()))
                    .await;
                let Ok(Some(next)) = view.update(cx, Self::expire_resize_handles) else {
                    break;
                };
                until = next;
            }
        })
        .detach();
    }

    pub(super) fn chat_workspace(
        &self,
        w: &Window,
        chat: &Chat,
        content: Div,
        cx: &Context<Self>,
    ) -> Div {
        let width = self.chat_width(w);
        let mut body = content.w_full().max_w(width).relative();
        for right in [false, true] {
            let t = self.theme;
            let active = self.chat_layout.drag.is_some_and(|d| d.right == right);
            let handle = div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(10.))
                .when(right, |b| b.right_0())
                .when(!right, |b| b.left_0())
                .id(("chat-width", right as usize))
                .debug_selector(move || if right { "chat-right" } else { "chat-left" }.into())
                .aria_label(self.t(Key::ResizeChat))
                .cursor_col_resize()
                .group("resize-chat")
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_move(cx.listener(|s, _: &MouseMoveEvent, _, cx| {
                    s.show_resize_handles(cx);
                }))
                .when(active || self.chat_layout.handles_until.is_some(), |b| {
                    b.child(
                        div()
                            .w(px(2.))
                            .h(px(56.))
                            .rounded_full()
                            .bg(rgb(if active { t.focus } else { t.line }))
                            .group_hover("resize-chat", move |b| b.bg(rgb(t.focus))),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                        s.chat_layout.drag = Some(Drag {
                            start: e.position.x,
                            width,
                            right,
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
            body = body.child(handle);
        }
        column()
            .relative()
            .flex_1()
            .items_center()
            .child(body)
            .when(chat.background_panel() == Panel::Chat, |b| {
                b.children(self.outline(w, chat, cx))
            })
    }

    fn finish_chat_resize(&mut self, cx: &mut Context<Self>) {
        self.chat_layout.drag = None;
        self.remember_layout(cx, |layout| {
            layout.chat_width = self.chat_layout.width.into()
        });
        self.show_resize_handles(cx);
        cx.notify();
    }

    pub(super) fn resize_layer(&self, cx: &Context<Self>) -> Option<Div> {
        let drag = self.chat_layout.drag?;
        let end = |s: &mut Desktop, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Desktop>| {
            s.finish_chat_resize(cx);
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .cursor_col_resize()
                .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, w, cx| {
                    if e.dragging() {
                        s.chat_layout.width = drag.resized(e.position.x, s.available_width(w));
                        cx.notify();
                    } else {
                        s.finish_chat_resize(cx);
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(end))
                .on_mouse_up_out(MouseButton::Left, cx.listener(end)),
        )
    }

    fn outline(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Option<Div> {
        let id = self.active?;
        let turns = &c.activity.turns;
        let count = turns.len();
        if count == 0 || (count == 1 && c.list.max_offset_for_scrollbar().y <= px(0.)) {
            return None;
        }
        let top = c.list.logical_scroll_top().item_ix;
        let current = if c.list.is_following_tail() {
            count - 1
        } else {
            turns
                .partition_point(|turn| turn.item <= top)
                .saturating_sub(1)
        };
        let layout = &self.chat_layout;
        if layout.current.replace(Some((id, current))) != Some((id, current)) {
            layout
                .scroll
                .scroll_to_item(current, ScrollStrategy::Center);
        }
        let rail = div()
            .w_full()
            .h(px(count as f32 * MARK))
            .max_h(relative(0.65))
            .child(self.regions.outline.element(self, w, cx, div().size_full()));
        Some(
            column()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(RAIL))
                .justify_center()
                .child(rail),
        )
    }

    pub(super) fn turn_rail(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let layout = &self.chat_layout;
        let (id, current) = layout.current.get().unwrap();
        let count = self.chats[&id].activity.turns.len();
        let weak = cx.weak_entity();
        uniform_list("conversation-turns", count, move |range, _, cx| {
            let Some(owner) = weak.upgrade() else {
                return vec![];
            };
            let s = owner.read(cx);
            range
                .map(|i| s.turn_marker(id, i, current, weak.clone()))
                .collect()
        })
        .track_scroll(&layout.scroll)
        .size_full()
    }

    fn turn_marker(
        &self,
        id: ChatId,
        i: usize,
        current: usize,
        view: WeakEntity<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let preview = view.clone();
        let selected = i == current;
        bar()
            .id(("turn", i))
            .debug_selector(move || format!("turn-marker-{i}"))
            .h(px(MARK))
            .w_full()
            .justify_center()
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(format!("{} {}", self.t(Key::Outline), i + 1))
            .group("turn-marker")
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .w(px(26.))
                    .h(px(5.))
                    .group_hover("turn-marker", move |b| b.bg(rgb(t.focus)))
                    .child(
                        div()
                            .rounded_full()
                            .h(px(if selected { 4. } else { 3. }))
                            .w(px(if selected { 24. } else { 14. }))
                            .bg(rgb(if selected { t.ink } else { t.muted }))
                            .opacity(if selected { 1. } else { 0.5 })
                            .group_hover("turn-marker", |b| b.opacity(0.)),
                    ),
            )
            .tooltip(move |_, cx| {
                let Some(owner) = preview.upgrade() else {
                    return cx.new(|_| EmptyView).into();
                };
                let Some(snapshot) = TurnPreview::new(owner.read(cx), id, i) else {
                    return cx.new(|_| EmptyView).into();
                };
                cx.new(|_| snapshot).into()
            })
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |s, cx| {
                    if s.active != Some(id) {
                        return;
                    }
                    let c = &s.chats[&id];
                    if let Some(turn) = c.activity.turns.get(i) {
                        c.list.scroll_to(ListOffset {
                            item_ix: turn.item,
                            offset_in_item: px(0.),
                        });
                        cx.notify();
                    }
                });
            })
    }
}

struct TurnPreview {
    t: Theme,
    lang: Locale,
    user: Arc<Row>,
    reply: Option<Arc<Row>>,
}

impl TurnPreview {
    // Keep cached markers independent of token updates. Take a snapshot
    // only when the user actually opens the tooltip.
    fn new(desktop: &Desktop, id: ChatId, index: usize) -> Option<Self> {
        let chat = desktop.chats.get(&id)?;
        let turn = chat.activity.turns.get(index)?;
        let rows = &chat.frame.history.rows;
        let reply = turn.reply.map(|i| rows[i].clone()).or_else(|| {
            if index + 1 != chat.activity.turns.len() {
                return None;
            }
            chat.frame
                .live
                .iter()
                .rev()
                .find(|r| r.kind == RowKind::Assistant)
                .cloned()
        });
        Some(Self {
            t: desktop.theme,
            lang: desktop.lang,
            user: rows[turn.user].clone(),
            reply,
        })
    }
}

impl Render for TurnPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.t;
        let excerpt = |row: &Row| {
            row.body
                .trim()
                .chars()
                .take(220)
                .collect::<String>()
                .replace(['\r', '\n'], " ")
        };
        let mut title = excerpt(&self.user);
        if title.is_empty() {
            title = self.lang.get(Key::Image).to_owned();
        }
        column()
            .w(px(320.))
            .p_3()
            .gap_1()
            .rounded(px(ui::PANEL_RADIUS))
            .bg(rgb(t.page))
            .border_1()
            .border_color(rgb(t.line))
            .shadow_lg()
            .text_size(px(ui::LABEL))
            .line_height(px(19.))
            .text_color(rgb(t.ink))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .when_some(self.reply.as_deref(), |b, row| {
                b.child(
                    div()
                        .line_clamp(3)
                        .overflow_hidden()
                        .text_color(rgb(t.muted))
                        .child(excerpt(row)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Drag, RAIL, px};
    #[test]
    fn drag_tracks_both_edges_and_fits_small_windows() {
        for right in [false, true] {
            let drag = Drag {
                start: px(400.),
                width: px(768.),
                right,
            };
            let sign = if right { 1. } else { -1. };
            assert_eq!(drag.resized(px(400. + 50. * sign), px(1200.)), px(868.));
            assert_eq!(drag.resized(px(400. - 50. * sign), px(1200.)), px(668.));
            assert_eq!(
                drag.resized(px(400. + 500. * sign), px(900.)),
                px(900. - 2. * RAIL)
            );
            assert_eq!(drag.resized(px(400. - 500. * sign), px(900.)), px(480.));
            assert_eq!(drag.resized(px(400.), px(360.)), px(360. - 2. * RAIL));
        }
    }
}
