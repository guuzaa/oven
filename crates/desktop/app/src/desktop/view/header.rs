use super::{Desktop, HoverMenu, Icon, Key, Panel, Session, Tool, sidebar, ui};
use crate::ui::bar;
#[cfg(windows)]
use gpui::WindowControlArea;
use gpui::{
    Context, Div, FontWeight, InteractiveText, MouseButton, Point, SharedString, StyledText,
    Window, div, point, prelude::*, px, rgb,
};

#[cfg(windows)]
impl Desktop {
    pub(super) fn caption_buttons(&self, w: &Window) -> Div {
        use WindowControlArea::{Close, Max, Min};
        let zoom = if w.is_maximized() {
            "\u{e923}"
        } else {
            "\u{e922}"
        };
        let hover = self.theme.hover;
        let buttons = [
            ("window-minimize", Min, Key::MenuMinimize, "\u{e921}"),
            ("window-zoom", Max, Key::MenuZoom, zoom),
            ("window-close", Close, Key::MenuClose, "\u{e8bb}"),
        ];
        // GPUI dispatches native non-client clicks, including WM_CLOSE.
        bar()
            .h_full()
            .gap_0()
            .children(buttons.into_iter().map(|(id, area, label, glyph)| {
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .aria_label(self.t(label))
                    .occlude()
                    .window_control_area(area)
                    .w(px(46.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family("Segoe MDL2 Assets")
                    .text_size(px(10.))
                    .hover(move |b| {
                        if matches!(area, Close) {
                            b.bg(rgb(0xc42b1c)).text_color(rgb(0xffffff))
                        } else {
                            b.bg(rgb(hover))
                        }
                    })
                    .child(glyph)
            }))
    }
}

impl Desktop {
    pub(super) fn header_space(&self) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .on_mouse_down(MouseButton::Left, ui::drag_titlebar)
    }

    fn with_session_title(&self, head: Div, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let title: SharedString = c.title(self.lang).into();
        let open = self.header_menu_open();
        let text = StyledText::new(title.clone());
        let layout = text.layout().clone();
        let label = InteractiveText::new("title-text", text).when(!open, |label| {
            let root = c.root.clone();
            let full = title.clone();
            label.tooltip(move |_, w, cx| {
                (layout.text() != full.as_str()).then(|| {
                    ui::hint(t, format!("{full}\n{}", oven_host::display_path(&root)))(w, cx)
                })
            })
        });
        let anchor = std::rc::Rc::new(std::cell::Cell::new(Point::default()));
        let position = anchor.clone();
        head.on_children_prepainted(move |children, _, _| {
            if let Some(button) = children.first() {
                anchor.set(button.bottom_left() + point(px(0.), px(4.)));
            }
        })
        .child(HoverMenu {
            open,
            theme: t,
            button: bar()
                .id("session-title")
                .debug_selector(|| "session-title".into())
                .aria_label(title)
                .aria_expanded(open)
                .text_size(px(ui::LABEL))
                .min_w_0()
                .flex_shrink(1.)
                .h(px(30.))
                .px_2()
                .gap_1()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .debug_selector(|| "session-title-label".into())
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, _, _, cx| {
                        if !open {
                            s.show_header_menu(position.get());
                            cx.notify();
                        }
                    }),
                ),
        })
    }

    pub(super) fn panel_header(&self, w: &Window) -> Div {
        let inset = if cfg!(windows) {
            px(8.)
        } else {
            sidebar::header_padding(w, self.visible_sidebar(w))
        };
        self.theme.panel_header(inset)
    }

    pub(super) fn header(&self, w: &Window, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let panel = c.background_panel();
        let head = self
            .panel_header(w)
            .debug_selector(|| "session-header".into());
        if matches!(panel, Panel::Session | Panel::Files | Panel::Trace) {
            let head = head
                .when(!c.is_new_session(), |b| self.with_session_title(b, c, cx))
                .child(self.header_space());
            if panel != Panel::Session {
                return head.child(self.panel_button(
                    "session",
                    self.t(Key::Session),
                    Panel::Session,
                    cx,
                ));
            }
            let count = c.frame.history.files.len();
            head.when(count > 0, |b| {
                b.child(
                    t.control("open-changes")
                        .gap_1()
                        .px_2()
                        .aria_label(self.t(Key::Changes))
                        .tooltip(ui::hint(t, self.t(Key::Changes)))
                        .child(Icon::Diff.draw(15.).text_color(rgb(t.muted)))
                        .child(t.muted(count.to_string()))
                        .on_click(
                            cx.listener(|s, _, w, cx| s.select_tool(Some(Tool::Changes), w, cx)),
                        ),
                )
            })
            .when(!c.dock.open, |b| {
                b.child(self.dock_toggle("toggle-workbench", cx))
            })
        } else {
            let label = if panel == Panel::Setup {
                Key::Providers
            } else {
                Key::Back
            };
            head.when(!self.in_settings(), |head| {
                head.child(
                    t.button("close", self.t(label), false)
                        .flex_row_reverse()
                        .gap_2()
                        .child(Icon::Back.draw(16.))
                        .on_click(cx.listener(|s, _, _, cx| s.navigate_back(cx))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, ui::drag_titlebar)
                    .px_2(),
            )
            .when(!self.in_settings(), |head| head.child(t.muted("Esc")))
        }
    }
}
