use super::*;

pub(in crate::desktop) fn inline_error(
    t: Theme,
    lang: Locale,
    message: &Caption,
    owner: WeakEntity<Desktop>,
) -> Div {
    bar()
        .min_w_0()
        .child(
            t.muted(message.render(lang))
                .min_w_0()
                .flex_1()
                .text_color(rgb(t.bad)),
        )
        .when_some(message.details(), |b, details| {
            b.child(error_actions(t, lang, owner, "copy-details", details, true))
        })
}

fn error_actions(
    t: Theme,
    lang: Locale,
    owner: WeakEntity<Desktop>,
    copy_id: &'static str,
    details: Arc<str>,
    preview: bool,
) -> Div {
    bar()
        .gap_0()
        .when(preview, |actions| {
            let owner = owner.clone();
            let details = details.clone();
            actions.child(
                t.icon_button(
                    "view-details",
                    lang.get(Key::ErrorDetails),
                    Icon::About.draw(15.),
                )
                .debug_selector(|| "view-details".into())
                .size(px(28.))
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |app, cx| {
                        app.text_preview = Some(TextPreview::new(details.clone(), None));
                        cx.notify();
                    });
                }),
            )
        })
        .child(
            t.icon_button(copy_id, lang.get(Key::CopyError), Icon::Copy.draw(15.))
                .debug_selector(move || copy_id.into())
                .size(px(28.))
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |app, cx| app.copy_text(details.to_string(), cx));
                }),
        )
}

impl Desktop {
    pub(in crate::desktop::view) fn inline_error(
        &self,
        message: &Caption,
        cx: &Context<Self>,
    ) -> Div {
        inline_error(self.theme, self.lang, message, cx.weak_entity())
    }

    pub(in crate::desktop) fn copy_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.copy_item(ClipboardItem::new_string(text), cx);
    }

    pub(in crate::desktop) fn copy_item(&mut self, item: ClipboardItem, cx: &mut Context<Self>) {
        cx.write_to_clipboard(item);
        // Replacing the task restarts the timeout for consecutive copies.
        let timer = cx.background_executor().timer(Duration::from_millis(1500));
        self.copy_feedback = Some(cx.spawn(async move |view, cx| {
            timer.await;
            let _ = view.update(cx, |s, cx| {
                s.copy_feedback = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    // Non-interactive so another selection can start immediately, including
    // when an error banner or a text preview is open underneath.
    pub(super) fn copied_toast(&self) -> Div {
        let t = self.theme;
        column()
            .absolute()
            .left_0()
            .right_0()
            .top(px(8.))
            .items_center()
            .child(
                bar()
                    .debug_selector(|| "copied-toast".into())
                    .px_3()
                    .py_2()
                    .bg(rgb(t.page))
                    .text_size(px(ui::LABEL))
                    .rounded(px(ui::PANEL_RADIUS))
                    .border_1()
                    .border_color(rgb(t.line))
                    .shadow_md()
                    .child(Icon::Check.draw(15.).text_color(rgb(t.accent)))
                    .child(self.t(Key::Copied)),
            )
    }

    pub(super) fn toast(&self, cx: &Context<Self>) -> Option<Div> {
        if self.editor.is_some()
            || self.sidebar.filtering
            || self.schedules.is_some()
            || self.usage.is_some()
            || self.preview.is_some()
        {
            return None;
        }
        let t = self.theme;
        let content = if let Some(error) = self.open_error(cx) {
            error
        } else {
            let c = self.active_session()?;
            if self.guide.is_some() || self.preferences.open {
                return None;
            }
            if let Some(error) = self.alert(c, cx) {
                error
            } else if let Some(text) = c.notice() {
                self.notice_toast(text, cx)
            } else if c.needs_sandbox_help() {
                self.sandbox_help(cx)
            } else {
                return None;
            }
        };
        Some(
            column()
                .absolute()
                .left_0()
                .right_0()
                .top(px(ui::HEADER + 6.))
                .items_center()
                .child(
                    content
                        .debug_selector(|| "global-toast".into())
                        .text_size(px(ui::LABEL))
                        .max_w(px(540.))
                        .rounded(px(ui::PANEL_RADIUS))
                        .border_1()
                        .border_color(rgb(t.line))
                        .shadow_md()
                        .occlude(),
                ),
        )
    }

    fn sandbox_help(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        bar()
            .px_3()
            .py_1()
            .gap_2()
            .bg(rgb(t.page))
            .child(Icon::Shield.draw(16.).text_color(rgb(t.muted)))
            .child(
                div()
                    .min_w_0()
                    .flex_shrink(1.)
                    .child(self.t(Key::PermissionUnavailable)),
            )
            .child(
                self.action(
                    "sandbox-details",
                    self.t(Key::PermissionInfo),
                    false,
                    cx,
                    |c, _| c.open_permission_details(),
                )
                .debug_selector(|| "sandbox-details".into())
                .flex_shrink_0(),
            )
            .child(
                self.bind_action(
                    t.icon_button(
                        "dismiss-sandbox",
                        self.t(Key::Dismiss),
                        Icon::Close.draw(14.),
                    )
                    .size(px(26.)),
                    cx,
                    |c, _| c.dismiss_sandbox_help(),
                ),
            )
    }

    fn notice_toast(&self, text: &str, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let text = match text.strip_prefix("model switched to ") {
            Some(model) if self.lang != Locale::En => {
                let model =
                    model.replacen(" (effort: ", &format!(" ({} · ", self.t(Key::Effort)), 1);
                format!("{} {model}", self.t(Key::ModelSwitched))
            }
            _ => text.to_owned(),
        };
        let dismiss = t
            .icon_button(
                "dismiss-notice",
                self.t(Key::Dismiss),
                Icon::Close.draw(14.),
            )
            .size(px(26.))
            .on_click(cx.listener(|s, _, _, cx| {
                if let Some(c) = s.active_session_mut() {
                    c.dismiss_notice();
                }
                cx.notify();
            }));
        bar()
            .px_3()
            .py_1()
            .gap_2()
            .bg(rgb(t.page))
            .child(Icon::About.draw(16.).text_color(rgb(t.muted)))
            .child({
                let body = div().min_w_0().flex_shrink(1.);
                if oven_app::PermissionSettings::notice_duration(&text).is_some() {
                    body.child(text)
                } else {
                    body.truncate().child(t.marquee(text))
                }
            })
            .child(dismiss)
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
        error: &Caption,
        max_height: f32,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let message = error.render(self.lang);
        let details = error.details();
        let preview = details.is_some();
        let details = details.unwrap_or_else(|| message.as_str().into());
        bar()
            .bg(rgb(t.removed))
            .text_color(rgb(t.bad))
            .child(
                div()
                    .id(id)
                    .flex_shrink(1.)
                    .min_w_0()
                    .scrollable()
                    .max_h(px(max_height))
                    .child(message),
            )
            .child(error_actions(
                t,
                self.lang,
                cx.weak_entity(),
                copy_id,
                details,
                preview,
            ))
    }

    fn open_error(&self, cx: &Context<Self>) -> Option<Div> {
        let t = self.theme;
        let message = self.error.as_ref()?;
        Some(
            self.error_bar("open-error", "copy-open-error", message, 60., cx)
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

    fn alert(&self, c: &Session, cx: &Context<Self>) -> Option<Div> {
        let restore =
            c.showing_draft() && c.can_restore(cx) && c.panel() == Panel::Session && c.idle();
        let mut alert = if let Some(error) = c.error() {
            let height = if c.pending().is_some() { 34. } else { 64. };
            self.error_bar("issue", "copy-issue", error, height, cx)
        } else if restore {
            bar()
                .bg(rgb(self.theme.page))
                .child(self.theme.muted(self.t(Key::ReplyInterrupted)))
        } else {
            return None;
        };
        if restore {
            alert = alert.child(
                self.action("restore", self.t(Key::Restore), false, cx, |c, cx| {
                    if c.idle() {
                        c.restore_submission(cx);
                    }
                })
                .debug_selector(|| "restore-draft".into()),
            );
        }
        let close = if c.error().is_some() {
            self.action("clear", self.t(Key::Dismiss), false, cx, |c, _| {
                c.dismiss_error()
            })
            .debug_selector(|| "dismiss-error".into())
        } else {
            self.action(
                "discard-draft",
                self.t(Key::DiscardEdits),
                false,
                cx,
                Session::discard_submission,
            )
            .debug_selector(|| "discard-draft".into())
        };
        Some(alert.px_3().py_1().child(close))
    }
}
