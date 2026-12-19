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

use super::*;
use crate::model::{Row, RowKind};
use crate::ui::{self, Icon, Theme, bar, column, heading};
use oven_app::AgentMode;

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
            .filter(|c| c.panel() == self.panel)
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
        button.on_click(cx.listener(move |s, _, _, cx| {
            if s.active != Some(i) {
                return;
            }
            s.chat_action(i, cx, &action);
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
        let button = |id: &'static str, icon: Icon, label, shortcut: &str| {
            t.icon_button(
                id,
                format!("{} · {shortcut}", self.t(label)),
                icon.draw(18.).text_color(rgb(t.muted)),
            )
            .px_2()
            .gap(px(6.))
            .text_color(rgb(t.muted))
            .child(self.t(label))
        };
        bar()
            .gap_1()
            .child(
                button("preferences", Icon::Settings, Key::Preferences, settings)
                    .debug_selector(|| "settings-nav".into())
                    .when(self.in_settings(), |b| {
                        b.bg(rgb(t.selected)).text_color(rgb(t.accent))
                    })
                    .on_click(cx.listener(|s, _, _, cx| s.show_settings(cx))),
            )
            .child(
                button("usage", Icon::Usage, Key::TraceUsage, usage)
                    .debug_selector(|| "usage-nav".into())
                    .on_click(cx.listener(|s, _, _, cx| s.show_usage(cx))),
            )
    }

    fn select_header_tab(
        &mut self,
        chat: ChatId,
        target: Panel,
        selected: bool,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(chat) || selected {
            return;
        }
        if target == Panel::Trace {
            self.load_trace(chat, cx);
        } else {
            self.open_panel(target, cx);
        }
    }

    fn retry_open(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.failed_open.take() {
            self.start_open(request, cx)
        }
    }

    fn header(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let visible = self.visible_sidebar(w);
        let mut head = bar()
            .debug_selector(|| "chat-header".into())
            .w_full()
            .h(px(ui::HEADER))
            .px_4()
            .gap_1()
            .pl(sidebar::header_padding(w, visible))
            .border_b_1()
            .border_color(rgb(t.line));
        let panel = c.background_panel();
        if matches!(panel, Panel::Chat | Panel::Files | Panel::Trace) {
            let fraction = visible / sidebar::width(w);
            let compact = w.viewport_size().width < px(800. + 120. * fraction);
            let title = self.sidebar.title(c, self.lang);
            head = head.child(
                column()
                    .id("chat-title")
                    .debug_selector(|| "chat-title".into())
                    .flex_1()
                    .px_2()
                    .h_full()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, ui::drag_titlebar)
                    .tooltip(ui::hint(t, format!("{title}\n{}", c.root.display())))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(ui::LABEL))
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .when_some(c.notice(), |b, notice| {
                        b.child(t.muted(notice.to_owned()).truncate().line_height(px(17.)))
                    }),
            );
            for (target, id, label, icon) in [
                (
                    Panel::Chat,
                    "conversation",
                    self.t(Key::Conversation),
                    Icon::Chat,
                ),
                (Panel::Files, "files", self.t(Key::Changes), Icon::Files),
                (Panel::Trace, "trace", self.t(Key::Trace), Icon::Trace),
            ] {
                let selected = panel == target;
                let color = if selected { t.brand } else { t.muted };
                let hint = if target == Panel::Files {
                    format!("{label} · {}", c.frame.history.files.len())
                } else {
                    label.to_owned()
                };
                let chat = self.active.unwrap();
                let tab = t
                    .control(id)
                    .aria_label(hint.clone())
                    .tooltip(ui::hint(t, hint))
                    .aria_selected(selected)
                    .px_3()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(color))
                    .child(icon.draw(15.).text_color(rgb(color)))
                    .when(!compact, |b| b.child(label))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.select_header_tab(chat, target, selected, cx);
                    }));
                head = head.child(tab.with_spring(
                    id,
                    SpringAnimation::new(ui::PANEL_SPRING).to(if selected { 1. } else { 0. }),
                    move |tab, opacity| tab.bg(rgb(t.selected).opacity(opacity)),
                ));
            }
            head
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
        self.restore_focus(w, cx);
        self.theme = Theme::current(w, cx);
        let t = self.theme;
        self.advance_sidebar(w, cx);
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
            .when(cfg!(windows), |root| {
                root.child(
                    self.app_button(cx)
                        .absolute()
                        .left_4()
                        .top(px((ui::HEADER - ui::CONTROL) / 2.))
                        .occlude(),
                )
            })
            .when(active.is_some(), |root| {
                root.child(self.sidebar_toggle(w, visible, cx))
            })
            .children(self.resize_layer(cx))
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
        root.when_some(self.preview.clone(), |root, image| {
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
        })
    }
}
