mod composer;
pub(super) mod conversation;
mod markdown;
mod memory;
mod message_actions;
mod patch;
mod preferences;
mod progress;
mod request;
mod settings;
mod sidebar;
mod trace;
pub(in crate::desktop) mod transcript;

use super::*;
use crate::model::{Row, RowKind};
use crate::ui::{Icon, Theme, bar, column, heading};
use oven_app::AgentMode;

#[derive(Clone, Copy, PartialEq)]
struct TranscriptContext {
    chat: ChatId,
    panel: Panel,
    lang: Locale,
    theme: Theme,
}
impl Desktop {
    // Share one timer across all visible indicators. When no indicator is
    // rendered, the last tick expires without scheduling another wakeup.
    fn answer_dots(&self, cx: &Context<Self>) -> Stateful<Div> {
        if !self.tick_pending.replace(true) {
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let _ = view.update(cx, |s, cx| {
                    s.tick_pending.set(false);
                    s.dot = (s.dot + 1) % 3;
                    cx.notify();
                });
            })
            .detach();
        }
        bar()
            .id("answer-dots")
            .aria_label(self.t(Key::Running))
            .gap(px(3.))
            .flex_shrink_0()
            .children((0..3).map(|i| {
                div()
                    .size(px(5.))
                    .rounded_full()
                    .bg(rgb(self.theme.accent))
                    .opacity(if i == self.dot { 1. } else { 0.35 })
            }))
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
        let i = self.active.unwrap();
        self.theme
            .button(id, label, primary)
            .on_click(cx.listener(move |s, _, _, cx| {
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

    fn header(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut head = bar()
            .h(px(60.))
            .px_4()
            .gap_1()
            .border_b_1()
            .border_color(rgb(t.line));
        if !self.sidebar.open {
            head = head.child(
                t.control("show-sidebar")
                    .aria_label(self.t(Key::ShowSidebar))
                    .w(px(32.))
                    .child(Icon::Sidebar.draw(18.))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.sidebar.open = true;
                        cx.notify()
                    })),
            );
        }
        let panel = c.background_panel();
        if panel == Panel::Chat {
            // Reuse the subtitle slot so a notice cannot move a pending approval.
            let subtitle = match c.notice() {
                Some(text) => t
                    .muted(text.to_owned())
                    .text_color(rgb(t.accent))
                    .truncate(),
                None => t
                    .muted(c.root.display().to_string())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start(),
            };
            head.child(
                column()
                    .flex_1()
                    .px_2()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(c.title(self.lang)),
                    )
                    .child(subtitle.line_height(px(17.))),
            )
            .child(
                self.trace_button("trace", "Trace", cx)
                    .flex_row_reverse()
                    .child(Icon::Trace.draw(16.)),
            )
            .child(
                self.panel_button("files", self.t(Key::Changes), Panel::Files, cx)
                    .aria_label(format!(
                        "{} {}",
                        self.t(Key::Changes),
                        c.frame.history.files.len()
                    ))
                    .gap_2()
                    .child(
                        div()
                            .px_2()
                            .rounded_full()
                            .bg(rgb(t.surface))
                            .text_size(px(12.))
                            .when(!c.frame.history.files.is_empty(), |b| {
                                b.bg(rgb(t.selected)).text_color(rgb(t.accent))
                            })
                            .child(c.frame.history.files.len().to_string()),
                    )
                    .child(Icon::Files.draw(16.)),
            )
            .when(!self.sidebar.open, |head| {
                head.child(
                    t.button("config", self.t(Key::Preferences), false)
                        .on_click(cx.listener(|s, _, _, cx| s.show_settings(cx)))
                        .gap_2()
                        .flex_row_reverse()
                        .child(Icon::Settings.draw(16.)),
                )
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
            .control(id)
            .w(px(30.))
            .aria_label(self.t(Key::CopyError))
            .child(Icon::Copy.draw(15.))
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
            && c.composer.images.is_empty()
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

    fn restore_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.refocus) {
            return;
        }
        if self.preferences.open {
            if let Some(ext) = &self.preferences.extension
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
            Panel::Memory => c.notes.focus(),
            Panel::Models => Some(&c.model),
            Panel::Files | Panel::Patch | Panel::Trace | Panel::Providers => None,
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
        let sample = self
            .render_check
            .as_ref()
            .and_then(|check| check.stage)
            .map(|stage| (stage, std::time::Instant::now()));
        self.restore_focus(w, cx);
        self.theme = Theme::new(w.appearance());
        let t = self.theme;
        let mut main = column().flex_1().bg(rgb(t.page)).overflow_hidden();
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
                                .on_click(cx.listener(|s, _, _, cx| {
                                    if let Some(request) = s.failed_open.take() {
                                        s.start_open(request, cx)
                                    }
                                })),
                        )
                    })
                    .child(
                        t.control("dismiss")
                            .aria_label(self.t(Key::Dismiss))
                            .w(px(30.))
                            .child(Icon::Close.draw(16.))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.error = None;
                                s.failed_open = None;
                                cx.notify()
                            })),
                    ),
            );
        }
        let active = self.active.map(|i| &self.chats[&i]);
        if let Some(chat) = active {
            main = main.child(self.header(chat, cx));
            if !chat.in_settings() {
                main = main.children(self.alert(chat, cx));
            }
            let content = match chat.background_panel() {
                Panel::Providers => self.providers(chat, cx),
                Panel::Setup => self.setup(w, chat, cx),
                Panel::Models => self.models(w, chat, cx),
                Panel::Memory => self.notes_panel(w, chat, cx),
                Panel::Trace => self.trace_panel(chat, cx),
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
                Panel::Chat => column()
                    .flex_1()
                    .child(self.messages(chat, cx))
                    .child(self.composer(w, chat, cx)),
            };
            main = main.child(
                column()
                    .flex_1()
                    .items_center()
                    .child(content.w_full().max_w(px(900.))),
            );
        } else {
            main = main.child(self.welcome(cx))
        }
        div()
            .size_full()
            .flex()
            .bg(rgb(t.surface))
            .text_color(rgb(t.ink))
            .text_size(px(14.))
            .line_height(px(21.))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::menu_key))
            .capture_key_down(cx.listener(Self::image_key))
            .capture_key_down(cx.listener(Self::mention_key))
            .on_key_down(cx.listener(Self::key))
            .when(self.sidebar.open || self.active.is_none(), |root| {
                root.child(self.sidebar(w, cx))
            })
            .child(main)
            .children(self.popup(cx))
            .children(self.message_editor(w, cx))
            .when(self.in_settings(), |root| {
                root.child(self.settings_overlay(w, cx))
            })
            .when_some(sample, |root, (stage, start)| {
                root.child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, _, _| {
                            eprintln!("render {stage} {}", start.elapsed().as_micros());
                        },
                    )
                    .absolute()
                    .size_full(),
                )
            })
            .when_some(self.preview.clone(), |root, image| {
                root.child(
                    div()
                        .id("full-image")
                        .absolute()
                        .inset_0()
                        .bg(rgba(0x000000dd))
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
