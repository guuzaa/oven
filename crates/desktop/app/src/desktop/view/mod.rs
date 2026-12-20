mod composer;
pub(super) mod conversation;
pub(super) mod layout;
mod markdown;
mod mcp_settings;
mod memory;
mod message_actions;
mod model_menu;
mod model_picker;
mod patch;
mod preferences;
mod progress;
mod regions;
pub(super) use regions::Regions;
mod request;
mod settings;
mod sidebar;
mod trace;
pub(in crate::desktop) mod transcript;
mod usage;
mod workspace;

use super::*;
use crate::model::{Row, RowKind};
use crate::ui::{self, Icon, Theme, bar, column, heading};
use oven_app::AgentMode;

#[cfg(windows)]
impl Desktop {
    fn caption_buttons(&self, w: &Window) -> Div {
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

fn local_timestamp(ms: u64, format: &str) -> Option<String> {
    // Legacy history entries use zero when the timestamp is unknown.
    if ms == 0 {
        return None;
    }
    let date = chrono::DateTime::from_timestamp_millis(ms.try_into().ok()?)?;
    Some(
        date.with_timezone(&chrono::Local)
            .format(format)
            .to_string(),
    )
}

#[derive(Clone, Copy, PartialEq)]
struct TranscriptContext {
    chat: ChatId,
    panel: Panel,
    lang: Locale,
    theme: Theme,
}
impl Desktop {
    // GPUI updates only the sprite between presents. All visible indicators
    // share the scene clock and respect the system's reduced-motion setting.
    fn answer_dots(&self) -> Stateful<Div> {
        bar()
            .id("answer-dots")
            .aria_label(self.t(Key::Running))
            .gap(px(3.))
            .flex_shrink_0()
            .children((0..3).map(|_| {
                div()
                    .size(px(5.))
                    .rounded_full()
                    .bg(rgb(self.theme.accent))
                    .opacity(0.35)
            }))
            .child(
                Icon::Dot
                    .draw(5.)
                    .absolute()
                    .left_0()
                    .text_color(rgb(self.theme.accent))
                    .with_timed_transformation(
                        TimedTransformation::new(Duration::from_millis(1000))
                            .to(Transformation::translate(point(px(16.), px(0.))))
                            .alternate()
                            .with_max_fps(4.),
                    ),
            )
    }
}

impl TranscriptContext {
    fn current(self, desktop: &mut Desktop) -> Option<&mut Chat> {
        if desktop.active != Some(self.chat) {
            return None;
        }
        desktop
            .chats
            .get_mut(&self.chat)
            .filter(|c| c.shows(self.panel))
    }
}
impl Desktop {
    fn t(&self, key: Key) -> &'static str {
        self.lang.get(key)
    }

    fn action(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        primary: bool,
        cx: &Context<Self>,
        action: impl Fn(&mut Chat, &mut App) + 'static,
    ) -> Stateful<Div> {
        self.bind_action(self.theme.button(id, label, primary), cx, action)
    }

    fn bind_action(
        &self,
        button: Stateful<Div>,
        cx: &Context<Self>,
        action: impl Fn(&mut Chat, &mut App) + 'static,
    ) -> Stateful<Div> {
        let i = self.active.unwrap();
        button.on_click(cx.listener(move |s, _, w, cx| {
            if s.active != Some(i) {
                return;
            }
            let focused_dock = s.chats[&i].dock.focus.contains_focused(w, cx);
            s.chat_action(i, cx, &action);
            if focused_dock && s.chats[&i].dock.open && s.chats[&i].panel() == Panel::Chat {
                s.refocus = false;
            }
            cx.notify();
        }))
    }

    fn panel_button(
        &self,
        id: &'static str,
        title: impl Into<SharedString>,
        panel: Panel,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let i = self.active.unwrap();
        self.theme
            .button(id, title, false)
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.active != Some(i) {
                    return;
                }
                s.open_panel(panel, cx);
            }))
    }

    fn utility_buttons(&self, cx: &Context<Self>) -> Div {
        let t = self.sidebar_theme();
        let (settings, usage) = if cfg!(target_os = "macos") {
            ("⌘ ,", "⌘ ⇧ U")
        } else {
            ("Ctrl ,", "Ctrl Shift U")
        };
        t.utilities(
            self.lang,
            Some((settings, usage)),
            self.in_settings(),
            |settings, usage| {
                (
                    settings.on_click(cx.listener(|s, _, _, cx| s.show_settings(cx))),
                    usage.on_click(cx.listener(|s, _, _, cx| s.show_usage(cx))),
                )
            },
        )
    }

    fn retry_open(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.failed_open.take() {
            self.start_open(request, cx)
        }
    }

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

    fn header(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Div {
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

    fn copy_error(&self, id: &'static str, message: String) -> Stateful<Div> {
        self.theme
            .icon_button(id, self.t(Key::CopyError), Icon::Copy.draw(15.))
            .w(px(30.))
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(message.clone()))
            })
    }

    fn alert(&self, c: &Chat, cx: &Context<Self>) -> Option<Div> {
        let t = self.theme;
        let message = c.error()?.render(self.lang);
        let mut alert = bar()
            .mx_5()
            .px_3()
            .py_1()
            .rounded_lg()
            .bg(rgb(t.removed))
            .text_color(rgb(t.bad))
            .child(
                div()
                    .id("issue")
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .max_h(px(if c.pending().is_some() { 34. } else { 64. }))
                    .child(message.clone()),
            )
            .child(self.copy_error("copy-issue", message));
        if !c.composer.last.is_empty()
            && c.panel() == Panel::Chat
            && c.idle()
            && c.composer.draft.read(cx).text.is_empty()
            && c.composer.attachments.is_empty()
        {
            alert =
                alert.child(
                    self.action("restore", self.t(Key::Restore), false, cx, |c, cx| {
                        if c.composer.draft.read(cx).text.is_empty() && c.idle() {
                            c.composer
                                .draft
                                .update(cx, |f, cx| f.set(c.composer.last.clone(), cx))
                        }
                    }),
                );
        }
        Some(alert.child(
            self.action("clear", self.t(Key::Dismiss), false, cx, |c, _| {
                c.dismiss_error()
            }),
        ))
    }

    fn workspace(&self, w: &Window, chat: &Chat, cx: &Context<Self>) -> Div {
        let content = match chat.background_panel() {
            Panel::Providers => self.providers(w, chat, cx),
            Panel::Setup => self.setup(w, chat, cx),
            Panel::Models => self.models(w, chat, cx),
            Panel::Trace => column().flex_1().child(self.trace_panel(chat, cx)),
            Panel::Patch => self.patch_panel(chat, cx),
            Panel::Files => column()
                .flex_1()
                .child(
                    bar()
                        .px_6()
                        .py_3()
                        .child(heading(self.t(Key::Changes)))
                        .child(div().flex_1())
                        .child(self.patch_button(self.t(Key::GitDiff), cx)),
                )
                .child(self.messages(chat, cx)),
            Panel::Chat if chat.show_empty_chat() => self.empty_chat(w, chat, cx),
            Panel::Chat => column()
                .flex_1()
                .child(self.messages(chat, cx))
                .child(self.composer(w, chat, cx)),
        };
        let review = matches!(chat.background_panel(), Panel::Files | Panel::Trace);
        let content = content.when(
            review
                && w.viewport_size().height >= px(700.)
                && chat.idle()
                && chat.pending().is_none(),
            |b| b.child(self.composer(w, chat, cx)),
        );
        if review || chat.background_panel() == Panel::Chat {
            return self.chat_workspace(w, chat, content, cx);
        }
        column()
            .flex_1()
            .items_center()
            .child(content.w_full().max_w(px(900.)))
    }

    fn restore_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.refocus) {
            return;
        }
        let returning = if self.usage.is_some() || self.in_settings() {
            self.remember_workspace_focus(w, cx);
            None
        } else {
            self.workspace_return
                .take()
                .and_then(|focus| focus.upgrade())
        };
        if self.usage.is_some() {
            self.focus.focus(w, cx);
            return;
        }
        if self.preferences.open {
            if let Some(id) = self.memory_chat()
                && let Some(field) = self.chats[&id].notes.focus()
            {
                field.read(cx).focus.clone().focus(w, cx);
            } else if let Some(ext) = &self.preferences.extension
                && ext.editing
                && !ext.busy
            {
                ext.fields[0].read(cx).focus.clone().focus(w, cx);
            } else {
                self.focus.focus(w, cx);
            }
            return;
        }
        let Some(i) = self.active else {
            self.focus.focus(w, cx);
            return;
        };
        let c = &self.chats[&i];
        if c.panel() == Panel::Chat
            && c.dock.open
            && !c.model_menu
            && c.mode_cursor.is_none()
            && let Some(focus) = returning
            && (focus == c.dock.focus || focus == c.dock.target(cx))
        {
            focus.focus(w, cx);
            return;
        }
        if c.panel() == Panel::Chat
            && c.dock.open
            && c.pending().is_some()
            && c.dock.focus.contains_focused(w, cx)
        {
            // A background request must not turn workspace keystrokes into a response.
            return;
        }
        if c.panel() == Panel::Chat && c.dock.open && self.dock_reserved(w) == px(0.) {
            c.dock.target(cx).focus(w, cx);
            return;
        }
        let input = match c.panel() {
            Panel::Setup => {
                if let Some(field) = &c.setup.invalid {
                    c.setup.reveal(field, w);
                    Some(field)
                } else {
                    c.setup.fields().first().copied()
                }
            }
            Panel::Chat if c.model_menu => Some(&c.model),
            Panel::Models => Some(&c.model),
            Panel::Providers => Some(&c.provider_filter),
            Panel::Files | Panel::Patch | Panel::Trace => None,
            Panel::Chat if c.mode_cursor.is_some() => None,
            Panel::Chat => match c.pending() {
                Some(p) if p.free => Some(&c.prompt.answer),
                Some(_) => None,
                None => Some(&c.composer.draft),
            },
        };
        input
            .map(|e| e.read(cx).focus.clone())
            .unwrap_or_else(|| self.focus.clone())
            .focus(w, cx)
    }
}

impl Render for Desktop {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        let probe = self
            .render_check
            .as_mut()
            .and_then(|check| check.paint_probe(self.active.map(|id| &self.chats[&id])));
        self.theme = crate::ui::current_theme(w, cx);
        let t = self.theme;
        self.advance_sidebar(w, cx);
        self.sync_workspace_focus(w, cx);
        self.restore_focus(w, cx);
        let visible = self.visible_sidebar(w);
        let active = self.active.map(|i| &self.chats[&i]);
        let mut main = column().flex_1().bg(rgb(t.page)).overflow_hidden();
        if active.is_some() {
            main = main.child(self.regions.header.element(
                self,
                w,
                cx,
                div().h(px(ui::HEADER)).flex_shrink_0(),
            ));
        }
        if self.navigation.loading() || self.branching {
            main = main.child(t.muted(self.t(Key::Opening)).p_3());
        }
        if let Some(error) = &self.error {
            main = main.child(
                bar()
                    .bg(rgb(t.removed))
                    .text_color(rgb(t.bad))
                    .p_2()
                    .child(
                        div()
                            .id("open-error")
                            .max_h(px(60.))
                            .overflow_y_scroll()
                            .flex_1()
                            .child(error.render(self.lang)),
                    )
                    .child(self.copy_error("copy-open-error", error.render(self.lang)))
                    .when(self.failed_open.is_some(), |b| {
                        b.child(
                            t.button("retry", self.t(Key::Retry), false)
                                .on_click(cx.listener(|s, _, _, cx| s.retry_open(cx))),
                        )
                    })
                    .child(
                        t.icon_button("dismiss", self.t(Key::Dismiss), Icon::Close.draw(16.))
                            .w(px(30.))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.error = None;
                                s.failed_open = None;
                                cx.notify()
                            })),
                    ),
            );
        }
        if let Some(chat) = active {
            if !chat.in_settings() {
                main = main.children(self.alert(chat, cx));
            }
            main = main.child(self.workspace(w, chat, cx));
        } else {
            main = main.child(self.welcome(cx));
        }
        let dock = self.dock_view(w, cx);
        if dock.is_some() && self.dock_reserved(w) == px(0.) {
            main = main
                .relative()
                .child(div().absolute().inset_0().occlude().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, w, cx| {
                        s.toggle_dock(w, cx);
                        cx.stop_propagation();
                    }),
                ));
        }
        let root = div()
            .size_full()
            .flex()
            .bg(rgb(t.surface))
            .text_color(rgb(t.ink))
            .text_size(px(14.))
            .line_height(px(21.))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::app_menu_key))
            .capture_key_down(cx.listener(Self::menu_key))
            .capture_key_down(cx.listener(Self::image_key))
            .capture_key_down(cx.listener(Self::mention_key))
            .on_key_down(cx.listener(Self::key))
            .when(visible > px(0.), |root| {
                root.child(self.sidebar_frame(w, visible, cx))
            })
            .child(main)
            .children(dock)
            .when(!cfg!(windows) && active.is_some(), |root| {
                root.child(self.sidebar_toggle(w, visible, cx))
            })
            .children(self.resize_layer(cx))
            .children(self.dock_drag_layer(w, cx))
            .children(self.popup(cx))
            .children(self.message_editor(w, cx))
            .when_some(self.usage.as_ref(), |root, panel| {
                root.child(self.usage_overlay(panel, cx))
            })
            .when(self.in_settings(), |root| {
                root.child(self.settings_overlay(w, cx))
            });
        #[cfg(test)]
        let root = root
            .children(probe)
            .children(scenarios::observation::probe(cx));
        let root = self.menu_bar(root, w, cx).children(self.app_popup(w, cx));
        let root = root.when_some(self.preview.clone(), |root, image| {
            root.child(
                ui::backdrop(0x000000dd)
                    .id("full-image")
                    .p_8()
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.preview = None;
                        cx.notify();
                    }))
                    .child(images::picture(image, true, self.lang).size_full()),
            )
        });
        #[cfg(windows)]
        let root = {
            let mut title = bar()
                .h(px(super::app_menu::TITLE_HEIGHT))
                .gap_0()
                .bg(rgb(t.surface))
                .text_color(rgb(t.muted))
                .text_size(px(ui::LABEL))
                .line_height(px(18.));
            if self.editor.is_none()
                && self.usage.is_none()
                && self.preview.is_none()
                && !self.in_settings()
            {
                title = title
                    .child(self.sidebar_toggle(w, visible, cx))
                    .children(self.menu_buttons(cx));
            }
            title = title
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .window_control_area(WindowControlArea::Drag),
                )
                .when(!w.is_fullscreen(), |title| {
                    title.child(self.caption_buttons(w).text_color(rgb(t.ink)))
                });
            column()
                .size_full()
                .child(title)
                .child(root.relative().flex_1().min_h_0())
        };
        root
    }
}
