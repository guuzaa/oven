use super::{Chat, Desktop, Icon, Key, Panel, Tool, sidebar, ui};
#[cfg(windows)]
use crate::ui::bar;
#[cfg(windows)]
use gpui::WindowControlArea;
use gpui::{
    Context, Div, FontWeight, MouseButton, Point, Window, div, point, prelude::*, px, relative, rgb,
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
    fn header_space(&self, c: &Chat) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .on_mouse_down(MouseButton::Left, ui::drag_titlebar)
            .when_some(c.notice(), |b, notice| {
                b.child(
                    self.theme
                        .muted(notice.to_owned())
                        .truncate()
                        .line_height(px(17.)),
                )
            })
    }

    fn with_chat_title(&self, head: Div, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let title = c.title(self.lang);
        let open = self.header_menu_open();
        let anchor = std::rc::Rc::new(std::cell::Cell::new(Point::default()));
        let position = anchor.clone();
        head.when(cfg!(windows), |b| b.pl(px(8.)))
            .on_children_prepainted(move |children, _, _| {
                if let Some(button) = children.first() {
                    anchor.set(button.bottom_left() + point(px(0.), px(4.)));
                }
            })
            .child(
                t.control("chat-title")
                    .debug_selector(|| "chat-title".into())
                    .aria_label(title.clone())
                    .aria_expanded(open)
                    .when(c.notice().is_some(), |b| b.max_w(relative(0.55)))
                    .min_w_0()
                    .flex_shrink(1.)
                    .rounded_full()
                    .h(px(30.))
                    .gap_2()
                    .px_2()
                    .when(open, |b| b.bg(rgb(t.hover)))
                    .when(!open, |b| {
                        b.tooltip(ui::hint(t, format!("{title}\n{}", c.root.display())))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(ui::LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(Icon::Down.draw(13.).text_color(rgb(t.ink)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, _, cx| {
                            if !open {
                                s.show_header_menu(position.get());
                                cx.notify();
                            }
                        }),
                    ),
            )
    }

    pub(super) fn header(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let visible = self.visible_sidebar(w);
        let panel = c.background_panel();
        let head = t.chat_header(sidebar::header_padding(w, visible));
        if matches!(panel, Panel::Chat | Panel::Files | Panel::Trace) {
            let head = head
                .when(!c.is_new_conversation(), |b| self.with_chat_title(b, c, cx))
                .child(self.header_space(c));
            if panel != Panel::Chat {
                return head.child(self.panel_button(
                    "conversation",
                    self.t(Key::Conversation),
                    Panel::Chat,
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
                b.child(self.dock_toggle("toggle-workspace", cx))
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
                    .px_2()
                    .when_some(c.notice(), |slot, text| {
                        slot.child(
                            t.muted(text.to_owned())
                                .text_color(rgb(t.accent))
                                .truncate(),
                        )
                    }),
            )
            .when(!self.in_settings(), |head| head.child(t.muted("Esc")))
        }
    }
}
