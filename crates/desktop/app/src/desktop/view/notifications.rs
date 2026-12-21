use super::*;

impl Desktop {
    pub(super) fn toast(&self, cx: &Context<Self>) -> Option<Div> {
        if self.editor.is_some()
            || self.sidebar.filtering
            || self.usage.is_some()
            || self.preview.is_some()
        {
            return None;
        }
        let t = self.theme;
        let content = if let Some(error) = self.open_error(cx) {
            error
        } else {
            let c = self.active_chat()?;
            if self.guide.is_some() || self.preferences.open {
                return None;
            }
            if let Some(error) = self.alert(c, cx) {
                error
            } else {
                self.notice_toast(c.notice()?, cx)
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

    fn notice_toast(&self, text: &str, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let dismiss = t
            .icon_button(
                "dismiss-notice",
                self.t(Key::Dismiss),
                Icon::Close.draw(14.),
            )
            .size(px(26.))
            .on_click(cx.listener(|s, _, _, cx| {
                if let Some(c) = s.active_chat_mut() {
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
            .child(
                div()
                    .min_w_0()
                    .flex_shrink(1.)
                    .truncate()
                    .child(text.to_owned()),
            )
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
                .w_full()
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
            .w_full()
            .px_3()
            .py_1();
        if c.composer.edit.is_none()
            && !c.composer.last.is_empty()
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
}
