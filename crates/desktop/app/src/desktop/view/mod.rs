mod composer;
pub(super) mod conversation;
mod header;
pub(super) mod layout;
mod markdown;
mod message_actions;
mod onboarding;
mod preferences;
mod regions;
pub(super) use regions::Regions;
mod sidebar;
pub(in crate::desktop) mod transcript;
mod usage;
mod workspace;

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

    fn error_bar(
        &self,
        id: &'static str,
        copy_id: &'static str,
        message: String,
        max_height: f32,
    ) -> Div {
        let t = self.theme;
        bar()
            .bg(rgb(t.removed))
            .text_color(rgb(t.bad))
            .child(
                div()
                    .id(id)
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .max_h(px(max_height))
                    .child(message.clone()),
            )
            .child(
                t.icon_button(copy_id, self.t(Key::CopyError), Icon::Copy.draw(15.))
                    .w(px(30.))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(message.clone()))
                    }),
            )
    }

    fn open_error(&self, cx: &Context<Self>) -> Option<Div> {
        let t = self.theme;
        let message = self.error.as_ref()?.render(self.lang);
        Some(
            self.error_bar("open-error", "copy-open-error", message, 60.)
                .p_2()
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
        )
    }

    fn alert(&self, c: &Chat, cx: &Context<Self>) -> Option<Div> {
        let message = c.error()?.render(self.lang);
        let max_height = if c.pending().is_some() { 34. } else { 64. };
        let mut alert = self
            .error_bar("issue", "copy-issue", message, max_height)
            .mx_5()
            .px_3()
            .py_1()
            .rounded_lg();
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

    fn main_panel(&self, w: &Window, active: Option<&Chat>, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut main = column()
            .flex_1()
            .relative()
            .rounded_tl(px(ui::PANEL_RADIUS))
            .rounded_bl(px(ui::PANEL_RADIUS))
            .bg(rgb(t.page))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_tl(px(ui::PANEL_RADIUS))
                    .rounded_bl(px(ui::PANEL_RADIUS))
                    .border_t_1()
                    .border_l_1()
                    .border_b_1()
                    .border_color(rgb(t.line).opacity(0.7)),
            );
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
        main = main.children(self.open_error(cx));
        if let Some(chat) = active {
            if !chat.in_settings() {
                main = main.children(self.alert(chat, cx));
            }
            main = main.child(self.workspace(w, chat, cx));
        } else if !self.navigation.loading() {
            main = main.child(self.welcome(cx));
        }
        main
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
            Panel::Chat => {
                let body = if chat.show_empty_chat() {
                    self.empty_chat(chat, cx).into_any_element()
                } else {
                    self.messages(chat, cx)
                };
                column()
                    .flex_1()
                    .child(body)
                    .child(self.composer(w, chat, cx))
            }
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
        self.sync_pictures(cx);
        self.advance_sidebar(w, cx);
        self.sync_workspace_focus(w, cx);
        self.restore_focus(w, cx);
        let visible = self.visible_sidebar(w);
        let active = self.active_chat();
        let root = div()
            .size_full()
            .flex()
            .bg(rgb(t.surface))
            .text_color(rgb(t.ink))
            .text_size(px(14.))
            .line_height(px(21.))
            .when_some(
                cx.global::<runtime::preferences::General>()
                    .font_family
                    .clone(),
                |root, family| root.font_family(family),
            )
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key));
        let root = if let Some(guide) = &self.guide {
            root.child(self.onboarding(w, guide, cx))
        } else if self.in_settings() {
            for chat in self.chats.values() {
                chat.dock.browser.hide();
            }
            root.capture_key_down(cx.listener(Self::app_menu_key))
                .child(self.settings_page(w, cx))
        } else {
            let mut main = self.main_panel(w, active, cx);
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
            root.capture_key_down(cx.listener(Self::app_menu_key))
                .capture_key_down(cx.listener(Self::menu_key))
                .capture_key_down(cx.listener(Self::image_key))
                .capture_key_down(cx.listener(Self::mention_key))
                .capture_any_mouse_up(cx.listener(|app, e: &MouseUpEvent, _, _| {
                    if e.button == MouseButton::Left && app.active.is_some() {
                        app.reading_mut().end_drag();
                    }
                }))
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
                .when(self.sidebar.filtering, |root| {
                    root.child(self.search_overlay(cx))
                })
                .children(self.popup(cx))
                .children(self.message_editor(w, cx))
                .when_some(self.usage.as_ref(), |root, panel| {
                    root.child(self.usage_overlay(panel, w, cx))
                })
        };
        #[cfg(test)]
        let root = root
            .children(probe)
            .children(scenarios::observation::probe(cx));
        let root = self.menu_bar(root, w, cx).children(self.app_popup(w, cx));
        let root = root.when_some(self.preview.clone(), |root, image| {
            root.child(self.image_preview(image, cx))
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
            if self.guide.is_none()
                && self.editor.is_none()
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
