use super::*;
use std::{cell::Cell, rc::Rc, time::Instant};

const RAIL: f32 = 28.;
const MARK: f32 = 17.5;
const MARK_WIDTHS: [f32; 5] = [46., 35., 25., 18., 11.];

#[derive(Default)]
pub(in crate::desktop) struct ChatLayout {
    sidebar: PanelMotion,
    dock_chat: Option<ChatId>,
    pub(super) dock: PanelMotion,
    pub(super) maximize: PanelMotion,
    width: Pixels,
    editor_field: Option<EntityId>,
    pub(super) editor: PanelMotion,
    pub(super) footer_base: Rc<Cell<Pixels>>,
    pub(super) composer_top: Rc<Cell<Option<Pixels>>>,
    drag: Option<Drag>,
    handles: hover::Fade,
    hovered_edge: Option<bool>,
    pub(super) current: Cell<Option<(ChatId, usize)>>,
    pub(super) visible_turns: Cell<(usize, usize)>,
    pub(super) hovered_turn: Option<(ChatId, usize)>,
    pub(in crate::desktop) scroll: UniformListScrollHandle,
}

impl ChatLayout {
    pub(in crate::desktop) fn new(layout: &runtime::preferences::Layout) -> Self {
        Self {
            sidebar: PanelMotion::new(layout.sidebar_open),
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

pub(super) fn resize_overlay(
    cx: &Context<Desktop>,
    resize: impl Fn(&mut Desktop, Pixels, &Window, &mut Context<Desktop>) + 'static,
    finish: impl Fn(&mut Desktop, &mut Context<Desktop>) + Copy + 'static,
) -> Div {
    let end =
        move |s: &mut Desktop, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Desktop>| {
            finish(s, cx);
        };
    div()
        .absolute()
        .inset_0()
        .occlude()
        .cursor_col_resize()
        .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, w, cx| {
            if e.dragging() {
                resize(s, e.position.x, w, cx);
            } else {
                finish(s, cx);
            }
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(end))
        .on_mouse_up_out(MouseButton::Left, cx.listener(end))
}

#[derive(Default)]
pub(super) struct PanelMotion {
    state: SpringState,
    frame: Option<Instant>,
}

impl PanelMotion {
    fn new(open: bool) -> Self {
        Self {
            state: SpringState {
                position: if open { 1. } else { 0. },
                velocity: 0.,
            },
            frame: None,
        }
    }

    pub(super) fn fraction(&self) -> f32 {
        self.state.position.clamp(0., 1.)
    }

    fn advance(&mut self, open: bool, snap: bool, now: Instant, w: &mut Window) {
        let target = if open { 1. } else { 0. };
        if self.frame.is_none() && self.state.position == target {
            return;
        }
        if let Some(last) = self.frame {
            self.state = ui::PANEL_SPRING.step(self.state, target, (now - last).as_secs_f32());
        }
        if snap || ui::PANEL_SPRING.is_settled(self.state, target, 0.001) {
            *self = Self::new(open);
        } else {
            self.frame = Some(now);
            w.request_animation_frame();
        }
    }
}

impl Desktop {
    fn new_chat_page(&self) -> bool {
        self.active_chat()
            .is_some_and(|chat| chat.background_panel() == Panel::Chat && chat.show_empty_chat())
    }

    pub(super) fn advance_panels(&mut self, w: &mut Window, cx: &App) {
        let now = cx.background_executor().now();
        let chat = self.active_chat();
        let snap = cx.reduce_motion() || chat.is_none_or(|c| c.pending().is_some());
        let settings = self.in_settings();
        let welcome = chat.is_none() && !self.navigation.loading();
        let show_sidebar = self.sidebar.open || welcome;
        let dock = chat
            .filter(|c| c.background_panel() == Panel::Chat)
            .map(|c| &c.dock);
        let open = dock.is_some_and(|d| d.open);
        let maximized = dock.is_some_and(|d| d.maximized);
        let id = dock.and(self.active);
        let new_chat = self.new_chat_page();
        let editor = chat.map(|c| c.composer_field().entity_id());
        let expanded = chat.is_some_and(|c| c.composer.expanded && c.panel() == Panel::Chat);
        let layout = &mut self.chat_layout;
        if new_chat {
            if layout.drag.take().is_some() {
                layout.width = px(cx.global::<runtime::preferences::Layout>().chat_width);
            }
            layout.handles = hover::Fade::default();
            layout.hovered_edge = None;
        }
        layout
            .sidebar
            .advance(show_sidebar, snap || settings, now, w);
        // A new chat or incoming question has its own field and layout.
        layout.editor.advance(
            expanded,
            cx.reduce_motion() || layout.editor_field != editor,
            now,
            w,
        );
        layout.editor_field = editor;
        let snap = snap || layout.dock_chat != id;
        layout.dock_chat = id;
        layout.dock.advance(open, snap, now, w);
        layout.maximize.advance(maximized, snap, now, w);
    }

    pub(super) fn visible_sidebar(&self, w: &Window) -> Pixels {
        let width = sidebar::width(w);
        if self.in_settings() {
            width
        } else {
            width * self.chat_layout.sidebar.fraction()
        }
    }

    fn available_width(&self, w: &Window) -> Pixels {
        w.viewport_size().width - self.visible_sidebar(w) - self.dock_reserved(w)
    }

    pub(super) fn chat_width(&self, w: &Window) -> Pixels {
        let width = if self.new_chat_page() {
            px(ui::CONTENT)
        } else {
            self.chat_layout.width
        };
        constrain(width, self.available_width(w))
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
        let workspace = column().relative().flex_1().items_center();
        if self.new_chat_page() {
            return workspace.child(body);
        }
        let opacity = self.chat_layout.handles.opacity(w, cx);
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
                .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
                .flex()
                .items_center()
                .justify_center()
                .on_hover(cx.listener(move |s, inside: &bool, _, cx| {
                    let layout = &mut s.chat_layout;
                    if *inside {
                        layout.hovered_edge = Some(right);
                    } else if layout.hovered_edge == Some(right) {
                        layout.hovered_edge = None;
                    }
                    layout
                        .handles
                        .set(layout.drag.is_some() || layout.hovered_edge.is_some(), cx);
                    cx.notify();
                }))
                .when_some(opacity, |b, opacity| {
                    b.child(
                        div()
                            .debug_selector(|| "chat-width-indicator".into())
                            .opacity(if active { 1. } else { opacity })
                            .w(px(2.))
                            .h(px(56.))
                            .rounded_full()
                            .bg(rgb(
                                if active || self.chat_layout.hovered_edge == Some(right) {
                                    t.focus
                                } else {
                                    t.line
                                },
                            )),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                        s.chat_layout.handles.set(true, cx);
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
        workspace.child(body).when(
            chat.background_panel() == Panel::Chat && !chat.composer.expanded,
            |b| b.children(self.outline(w, chat, cx)),
        )
    }

    fn finish_chat_resize(&mut self, cx: &mut Context<Self>) {
        self.chat_layout.drag = None;
        self.remember_layout(cx, |layout| {
            layout.chat_width = self.chat_layout.width.into()
        });
        self.chat_layout
            .handles
            .set(self.chat_layout.hovered_edge.is_some(), cx);
        cx.notify();
    }

    pub(super) fn resize_layer(&self, cx: &Context<Self>) -> Option<Div> {
        let drag = self.chat_layout.drag?;
        Some(resize_overlay(
            cx,
            move |s, x, w, cx| {
                s.chat_layout.width = drag.resized(x, s.available_width(w));
                cx.notify();
            },
            Self::finish_chat_resize,
        ))
    }

    fn outline(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Option<Div> {
        let id = self.active?;
        let turns = &c.activity.turns;
        let count = turns.len();
        if count == 0 || (count == 1 && c.list.max_offset_for_scrollbar().y <= px(0.)) {
            return None;
        }
        let top = c.list.logical_scroll_top().item_ix;
        let first = turns
            .partition_point(|turn| turn.item <= top)
            .saturating_sub(1);
        let following = c.list.is_following_tail();
        let current = if following { count - 1 } else { first };
        let layout = &self.chat_layout;
        let last = if following {
            current
        } else {
            first
                + turns[first + 1..]
                    .iter()
                    .take_while(|turn| c.list.item_is_below_viewport(turn.item) == Some(false))
                    .count()
        };
        layout.visible_turns.set((first, last));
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
        let gutter = (self.available_width(w) - self.chat_width(w)) * 0.5;
        let width = if layout.hovered_turn.is_some_and(|(chat, _)| chat == id) {
            gutter.min(px(56.))
        } else {
            px(RAIL)
        };
        Some(
            column()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(width)
                .justify_center()
                .child(rail),
        )
    }

    pub(super) fn turn_rail(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let layout = &self.chat_layout;
        let (id, _) = layout.current.get().unwrap();
        let count = self.chats[&id].activity.turns.len();
        let weak = cx.weak_entity();
        uniform_list("conversation-turns", count, move |range, _, cx| {
            let Some(owner) = weak.upgrade() else {
                return vec![];
            };
            let s = owner.read(cx);
            range.map(|i| s.turn_marker(id, i, weak.clone())).collect()
        })
        .track_scroll(&layout.scroll)
        .size_full()
    }

    fn turn_marker(&self, id: ChatId, i: usize, view: WeakEntity<Self>) -> Stateful<Div> {
        let t = self.theme;
        let preview = view.clone();
        let hover = view.clone();
        let (first, last) = self.chat_layout.visible_turns.get();
        let distance = self
            .chat_layout
            .hovered_turn
            .filter(|(chat, _)| *chat == id)
            .map(|(_, index)| index.abs_diff(i));
        let width = MARK_WIDTHS[distance.unwrap_or(4).min(4)];
        let opacity = match distance {
            Some(0) => 1.,
            None if (first..=last).contains(&i) => 0.6,
            _ => 0.2,
        };
        bar()
            .id(("turn", i))
            .debug_selector(move || format!("turn-marker-{i}"))
            .h(px(MARK))
            .w_full()
            .pl(px(9.))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(format!("{} {}", self.t(Key::Outline), i + 1))
            .on_hover(move |inside, _, cx| {
                let _ = hover.update(cx, |s, cx| {
                    let hovered = &mut s.chat_layout.hovered_turn;
                    if *inside {
                        *hovered = Some((id, i));
                    } else if *hovered == Some((id, i)) {
                        *hovered = None;
                    } else {
                        return;
                    }
                    cx.notify();
                });
            })
            .child(
                div()
                    .debug_selector(move || format!("turn-line-{i}"))
                    .w(px(width))
                    .h(px(if distance == Some(0) { 4. } else { 3.5 }))
                    .bg(rgb(t.ink))
                    .opacity(opacity),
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
                    let Some(turn) = c.activity.turns.get(i) else {
                        return;
                    };
                    // The first row already carries the header inset.
                    let inset = if turn.item == 0 {
                        px(0.)
                    } else {
                        px(ui::HEADER)
                    };
                    c.list.scroll_to(ListOffset {
                        item_ix: turn.item,
                        offset_in_item: -inset,
                    });
                    cx.notify();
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
