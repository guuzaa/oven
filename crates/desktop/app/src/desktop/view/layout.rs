use super::transcript::read_only::Preview;
use super::*;
use crate::model::Page;
use std::{cell::Cell, rc::Rc, time::Instant};

pub(super) const RESIZE_WIDTH: f32 = 10.;
pub(super) const RESIZE_INSET: f32 = RESIZE_WIDTH / 2.;
const RAIL: f32 = 28.;
const MARK: f32 = 17.5;
const MARK_WIDTHS: [f32; 5] = [46., 35., 25., 18., 11.];

pub(super) enum Divider {
    Sidebar,
    Workbench(LocalSessionId),
}

#[derive(Default)]
pub(in crate::desktop) struct SessionLayout {
    sidebar: PanelMotion,
    sidebar_width: Option<Pixels>,
    pub(super) sidebar_drag_offset: Option<Pixels>,
    dock_session: Option<LocalSessionId>,
    pub(super) dock: PanelMotion,
    pub(super) maximize: PanelMotion,
    width: Pixels,
    editor_field: Option<EntityId>,
    pub(super) editor: PanelMotion,
    pub(super) footer_base: Rc<Cell<Pixels>>,
    pub(super) workspace_composer_height: Rc<Cell<Option<Pixels>>>,
    pub(super) composer_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) effort_center: Rc<Cell<Pixels>>,
    drag: Option<Drag>,
    handles: hover::Fade,
    hovered_edge: Option<bool>,
    pub(super) current: Cell<Option<(LocalSessionId, usize)>>,
    pub(super) visible_turns: Cell<(usize, usize)>,
    pub(super) hovered_turn: Option<(LocalSessionId, usize)>,
    pub(in crate::desktop) scroll: UniformListScrollHandle,
}

impl SessionLayout {
    pub(in crate::desktop) fn new(layout: &runtime::preferences::Layout) -> Self {
        Self {
            sidebar: PanelMotion::new(layout.sidebar_open),
            sidebar_width: layout.sidebar_width.map(px),
            width: px(layout.session_width),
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

fn outline_scrollbar(content: Pixels, panel: Pixels, overflow: Pixels) -> bool {
    content > panel * 0.6 && overflow > px(1.)
}

fn resize_indicator(selector: &'static str, color: u32) -> Div {
    div()
        .debug_selector(move || selector.into())
        .w(px(2.))
        .h(px(56.))
        .rounded_full()
        .bg(rgb(color))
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
    fn new_session_page(&self) -> bool {
        self.active_session().is_some_and(|session| {
            session.background_panel() == Panel::Session && session.show_empty_session()
        })
    }

    pub(super) fn advance_panels(&mut self, w: &mut Window, cx: &App) {
        let now = cx.background_executor().now();
        let session = self.active_session();
        let snap = cx.reduce_motion() || session.is_none_or(|c| c.pending().is_some());
        let settings = self.in_settings();
        let welcome = session.is_none() && !self.navigation.loading();
        let compact_agents = self.compact_agents(w);
        let show_sidebar = (self.sidebar.open || welcome) && !compact_agents;
        let dock = session
            .filter(|c| c.background_panel() == Panel::Session)
            .map(|c| &c.dock);
        let open = dock.is_some_and(|d| d.open);
        let maximized = dock.is_some_and(|d| d.maximized);
        let id = dock.and(self.active);
        let new_session = self.new_session_page();
        let editor = session.map(|c| c.composer_field().entity_id());
        let expanded = session.is_some_and(|c| c.composer.expanded && c.panel() == Panel::Session);
        let layout = &mut self.session_layout;
        if (!show_sidebar || settings) && layout.sidebar_drag_offset.take().is_some() {
            layout.sidebar_width = cx
                .global::<runtime::preferences::Layout>()
                .sidebar_width
                .map(px);
        }
        if new_session {
            if layout.drag.take().is_some() {
                layout.width = px(cx.global::<runtime::preferences::Layout>().session_width);
            }
            layout.handles = hover::Fade::default();
            layout.hovered_edge = None;
        }
        layout
            .sidebar
            .advance(show_sidebar, snap || settings || compact_agents, now, w);
        // A new session or incoming question has its own field and layout.
        if layout.editor_field != editor {
            layout.workspace_composer_height.set(None);
        }
        layout.editor.advance(
            expanded,
            cx.reduce_motion() || layout.editor_field != editor,
            now,
            w,
        );
        layout.editor_field = editor;
        let snap = snap || layout.dock_session != id;
        layout.dock_session = id;
        layout.dock.advance(open, snap, now, w);
        layout.maximize.advance(maximized, snap, now, w);
    }

    pub(super) fn sidebar_width(&self, w: &Window) -> Pixels {
        let preferred = if self.in_settings() {
            None
        } else {
            self.session_layout.sidebar_width
        };
        ui::sidebar_width(w.viewport_size().width, preferred)
    }

    pub(super) fn visible_sidebar(&self, w: &Window) -> Pixels {
        let width = self.sidebar_width(w);
        if self.in_settings() {
            width
        } else {
            width * self.session_layout.sidebar.fraction()
        }
    }

    pub(super) fn panel_divider(
        &self,
        divider: Divider,
        edge: Pixels,
        min_left: Pixels,
        overlay: Option<Div>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (id, label, selector) = match divider {
            Divider::Sidebar => (
                "resize-sidebar",
                Key::ResizeSidebar,
                "sidebar-width-indicator",
            ),
            Divider::Workbench(_) => (
                "resize-workbench",
                Key::ResizeTool,
                "workbench-width-indicator",
            ),
        };
        let hover = hover::HoverGroup::default();
        let indicator = resize_indicator(selector, self.theme.focus);
        let left = (edge - px(RESIZE_INSET)).max(min_left);
        let handle = div()
            .id(id)
            .debug_selector(move || id.into())
            .absolute()
            .top_0()
            .bottom_0()
            .left(left)
            .w(edge - left + px(RESIZE_INSET))
            .occlude()
            .aria_label(self.t(label))
            .cursor_col_resize()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    let offset = e.position.x - edge;
                    match divider {
                        Divider::Sidebar if e.click_count == 2 => {
                            s.session_layout.sidebar_width = None;
                            s.remember_layout(cx, |layout| layout.sidebar_width = None);
                        }
                        Divider::Sidebar => s.session_layout.sidebar_drag_offset = Some(offset),
                        Divider::Workbench(id) => {
                            let Some(session) = s.sessions.get_mut(&id) else {
                                return;
                            };
                            if e.click_count == 2 {
                                let width = runtime::preferences::Layout::default().workbench_width;
                                session.dock.width = px(width);
                                s.remember_layout(cx, |layout| layout.workbench_width = width);
                            } else {
                                session.dock.drag_offset = Some(offset);
                            }
                        }
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        if let Some(overlay) = overlay {
            overlay
                .child(hover.row(handle.child(indicator)))
                .into_any_element()
        } else {
            let handle = handle.child(hover.controls(div().child(indicator)));
            hover.row(handle).into_any_element()
        }
    }

    pub(super) fn sidebar_drag_layer(
        &self,
        visible: Pixels,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if self.session_layout.sidebar.fraction() < 1. {
            return None;
        }
        let overlay = self.session_layout.sidebar_drag_offset.map(|offset| {
            resize_overlay(
                cx,
                move |s, x, w, cx| {
                    let width = ui::sidebar_width(w.viewport_size().width, Some(x - offset));
                    s.session_layout.sidebar_width = Some(width);
                    cx.notify();
                },
                |s, cx| {
                    s.session_layout.sidebar_drag_offset = None;
                    let width = s.session_layout.sidebar_width.map(f32::from);
                    s.remember_layout(cx, |layout| layout.sidebar_width = width);
                    cx.notify();
                },
            )
        });
        Some(self.panel_divider(Divider::Sidebar, visible, px(0.), overlay, cx))
    }

    fn available_width(&self, w: &Window) -> Pixels {
        w.viewport_size().width - self.visible_sidebar(w) - self.dock_reserved(w)
    }

    pub(super) fn session_width(&self, w: &Window) -> Pixels {
        let width = if self.new_session_page() {
            px(ui::CONTENT)
        } else {
            self.session_layout.width
        };
        constrain(width, self.available_width(w))
    }

    pub(super) fn session_body(
        &self,
        w: &Window,
        session: &Session,
        content: Div,
        cx: &Context<Self>,
    ) -> Div {
        let width = self.session_width(w);
        let mut body = content.w_full().max_w(width).relative();
        let column_view = column().relative().flex_1().items_center();
        if self.new_session_page() {
            return column_view.child(body);
        }
        let opacity = self.session_layout.handles.opacity(w, cx);
        for right in [false, true] {
            let t = self.theme;
            let active = self.session_layout.drag.is_some_and(|d| d.right == right);
            let handle = div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(RESIZE_WIDTH))
                .when(right, |b| b.right_0())
                .when(!right, |b| b.left_0())
                .id(("session-width", right as usize))
                .debug_selector(move || {
                    if right {
                        "session-right"
                    } else {
                        "session-left"
                    }
                    .into()
                })
                .aria_label(self.t(Key::ResizeSession))
                .cursor_col_resize()
                .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
                .flex()
                .items_center()
                .justify_center()
                .on_hover(cx.listener(move |s, inside: &bool, _, cx| {
                    let layout = &mut s.session_layout;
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
                    let color = if active || self.session_layout.hovered_edge == Some(right) {
                        t.focus
                    } else {
                        t.line
                    };
                    b.child(
                        resize_indicator("session-width-indicator", color).opacity(if active {
                            1.
                        } else {
                            opacity
                        }),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if e.click_count == 2 {
                            s.session_layout.width = px(ui::CONTENT);
                            s.finish_session_resize(cx);
                            return;
                        }
                        s.session_layout.handles.set(true, cx);
                        s.session_layout.drag = Some(Drag {
                            start: e.position.x,
                            width,
                            right,
                        });
                        cx.notify();
                    }),
                );
            body = body.child(handle);
        }
        column_view.child(body).when(
            session.background_panel() == Panel::Session && !session.composer.expanded,
            |b| b.children(self.outline(w, session, cx)),
        )
    }

    fn finish_session_resize(&mut self, cx: &mut Context<Self>) {
        self.session_layout.drag = None;
        self.remember_layout(cx, |layout| {
            layout.session_width = self.session_layout.width.into()
        });
        self.session_layout
            .handles
            .set(self.session_layout.hovered_edge.is_some(), cx);
        cx.notify();
    }

    pub(super) fn resize_layer(&self, cx: &Context<Self>) -> Option<Div> {
        let drag = self.session_layout.drag?;
        Some(resize_overlay(
            cx,
            move |s, x, w, cx| {
                s.session_layout.width = drag.resized(x, s.available_width(w));
                cx.notify();
            },
            Self::finish_session_resize,
        ))
    }

    fn outline(&self, w: &Window, c: &Session, cx: &Context<Self>) -> Option<Div> {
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
        let layout = &self.session_layout;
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
        let gutter = (self.available_width(w) - self.session_width(w)) * 0.5;
        let width = if layout
            .hovered_turn
            .is_some_and(|(session, _)| session == id)
        {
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
        let layout = &self.session_layout;
        let (id, _) = layout.current.get().unwrap();
        let count = self.sessions[&id].activity.turns.len();
        let weak = cx.weak_entity();
        uniform_list("session-turns", count, move |range, _, cx| {
            let Some(owner) = weak.upgrade() else {
                return vec![];
            };
            let s = owner.read(cx);
            range.map(|i| s.turn_marker(id, i, weak.clone())).collect()
        })
        .scrollable_with(&layout.scroll)
        .scrollbar_when(|scroll, w| {
            let overflow = scroll.max_offset().y;
            let content = scroll.bounds().size.height + overflow;
            // The enclosing session panel clips this overlay, including below the title bar.
            outline_scrollbar(content, w.content_mask().bounds.size.height, overflow)
        })
        .size_full()
    }

    fn turn_marker(&self, id: LocalSessionId, i: usize, view: WeakEntity<Self>) -> Stateful<Div> {
        let t = self.theme;
        let preview = view.clone();
        let hover = view.clone();
        let (first, last) = self.session_layout.visible_turns.get();
        let distance = self
            .session_layout
            .hovered_turn
            .filter(|(session, _)| *session == id)
            .map(|(_, index)| index.abs_diff(i));
        let width = MARK_WIDTHS[distance.unwrap_or(4).min(4)];
        let opacity = match distance {
            Some(0) => 1.,
            None if (first..=last).contains(&i) => 0.38,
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
                    let hovered = &mut s.session_layout.hovered_turn;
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
                    .h(px(if distance == Some(0) { 3. } else { 2. }))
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
                    let c = &s.sessions[&id];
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
    title: String,
    reply: Preview,
}

impl TurnPreview {
    // Keep cached markers independent of token updates. Take a snapshot
    // only when the user actually opens the tooltip.
    fn new(desktop: &Desktop, id: LocalSessionId, index: usize) -> Option<Self> {
        let session = desktop.sessions.get(&id)?;
        let turn = session.activity.turns.get(index)?;
        let rows = &session.frame.history.blocks;
        let mut title = match rows[turn.user].kind {
            BlockKind::Watch(id, key) => crate::model::watch::label(desktop.lang, id, key),
            _ => rows[turn.user]
                .body
                .trim()
                .chars()
                .take(220)
                .collect::<String>()
                .replace(['\r', '\n'], " "),
        };
        if title.is_empty() {
            title = desktop.lang.get(Key::Image).to_owned();
        }
        let saved = turn
            .reply
            .into_iter()
            .flat_map(|last| Page::answer(rows, last));
        let live = if turn.reply.is_none() && index + 1 == session.activity.turns.len() {
            session
                .frame
                .live
                .iter()
                .enumerate()
                .rev()
                .find(|(_, r)| r.kind == BlockKind::Assistant)
                .map(|(i, r)| (rows.len() + i, r.as_ref()))
        } else {
            None
        };
        let sources = saved.chain(live).filter_map(|(i, row)| {
            let slice = session.activity.render_slices(i, row).next()?;
            Some(&row.body[slice.start..slice.end])
        });
        Some(Self {
            t: desktop.theme,
            title,
            reply: Preview::new(sources, desktop.theme),
        })
    }
}

impl Render for TurnPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.t;
        column()
            .debug_selector(|| "turn-preview".into())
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
                    .child(self.title.clone()),
            )
            .children(self.reply.render(t))
    }
}

#[cfg(test)]
mod tests {
    use super::{Drag, RAIL, px};

    #[test]
    fn outline_needs_both_length_and_more_than_one_pixel_of_overflow() {
        let visible =
            |height, overflow| super::outline_scrollbar(px(height), px(100.), px(overflow));
        assert!(!visible(59., 2.));
        assert!(!visible(60., 2.));
        assert!(!visible(61., 1.));
        assert!(visible(61., 1.5));
    }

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
