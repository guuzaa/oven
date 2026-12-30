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
            if self.guide.is_some() || self.preferences.open || self.skills.is_some() {
                return None;
            }
            if let Some(error) = self.alert(c, cx) {
                error
            } else if let Some(text) = c.notice() {
                let receipt = c
                    .frame
                    .notice
                    .as_ref()
                    .and_then(|(raw, _)| oven_app::PermissionReceipt::from_notice(raw));
                if let Some(receipt) = receipt {
                    self.permission_tip(c, Some(receipt), cx)?
                } else {
                    self.notice_toast(c, text, cx)
                }
            } else if c.needs_sandbox_help() && !c.saved_sandbox() {
                self.permission_tip(c, None, cx)?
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

    fn permission_tip(
        &self,
        c: &Session,
        receipt: Option<oven_app::PermissionReceipt>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let t = self.theme;
        let p = &c.frame.levels.permissions;
        let settings = p.settings;
        let epoch = p.controller_epoch;
        let (label, details) = match receipt {
            Some(receipt) => (
                permissions::receipt_label(c, receipt, self.lang)?,
                "permission-receipt-details",
            ),
            None => (
                self.t(permissions::workspace_hint(&c.frame.levels))
                    .to_owned(),
                "sandbox-details",
            ),
        };
        let elevated = settings.profile == oven_app::PermissionProfile::FullAccess
            || settings.allow_host_exception;
        let at = c.frame.notice.as_ref().map(|(_, at)| *at);
        let current = move |c: &Session| {
            let p = &c.frame.levels.permissions;
            p.controller_epoch == epoch
                && p.settings == settings
                && if receipt.is_some() {
                    c.notice().is_some() && c.frame.notice.as_ref().map(|(_, at)| *at) == at
                } else {
                    c.needs_sandbox_help()
                }
        };
        Some(
            bar()
                .px_3()
                .py_1()
                .gap_2()
                .bg(rgb(t.page))
                .child(Icon::Shield.draw(16.).text_color(rgb(t.muted)))
                .child(
                    div()
                        .debug_selector(|| "permission-tip".into())
                        .min_w_0()
                        .flex_shrink(1.)
                        .line_clamp(2)
                        .child(label),
                )
                .when(elevated, |bar| {
                    bar.child(
                        self.action(
                            "permission-receipt-revoke",
                            self.t(Key::PermissionRevoke),
                            false,
                            cx,
                            move |c, _| {
                                if current(c) && c.slash("permissions", "workspace".into()) {
                                    c.dismiss_notice();
                                }
                            },
                        )
                        .debug_selector(|| "permission-receipt-revoke".into())
                        .flex_shrink_0(),
                    )
                })
                .when(
                    c.pending().is_none()
                        && (receipt.is_some()
                            || !c.saved_sandbox()
                            || p.host_exception_allowed
                            || !p.sandbox_unsupported),
                    |bar| {
                        bar.child(
                            self.action(
                                details,
                                self.t(Key::PermissionInfo),
                                false,
                                cx,
                                move |c, _| {
                                    if current(c) {
                                        c.open_permission_details()
                                    }
                                },
                            )
                            .debug_selector(move || details.into())
                            .flex_shrink_0(),
                        )
                    },
                )
                .child(
                    self.bind_action(
                        t.icon_button(
                            "dismiss-permission-tip",
                            self.t(Key::Dismiss),
                            Icon::Close.draw(14.),
                        )
                        .size(px(26.)),
                        cx,
                        move |c, _| {
                            if !current(c) {
                                return;
                            }
                            if receipt.is_some() {
                                c.dismiss_notice()
                            } else {
                                c.dismiss_sandbox_help()
                            }
                        },
                    ),
                ),
        )
    }

    pub(super) fn sandbox_recovery(&self, c: &Session, cx: &Context<Self>) -> Option<Div> {
        let id = self.active?;
        let p = &c.frame.levels.permissions;
        let epoch = p.controller_epoch;
        if !self.can_recover_project(id, epoch) || self.guide.is_some() || c.notice().is_some() {
            return None;
        }
        let t = self.theme;
        let message = self.permission_tip(c, None, cx)?;
        use oven_app::trust::Environment;
        let select = |selector: &'static str, label, environment| {
            t.button(selector, self.t(label), false)
                .debug_selector(move || selector.into())
                .on_click(
                    cx.listener(move |s, _, _, cx| s.recover_project(id, epoch, environment, cx)),
                )
        };
        Some(
            column()
                .debug_selector(|| "sandbox-recovery".into())
                .bg(rgb(t.page))
                .py_1()
                .text_size(px(ui::LABEL))
                .rounded(px(ui::PANEL_RADIUS))
                .border_1()
                .border_color(rgb(t.line))
                .occlude()
                .child(message)
                .child(
                    bar()
                        .px_3()
                        .pb_1()
                        .gap_1()
                        .flex_wrap()
                        .justify_end()
                        .when(p.native_allowed, |row| {
                            row.child(select(
                                "sandbox-native",
                                Key::ProjectUseNative,
                                Environment::Native,
                            ))
                        })
                        .child(select(
                            "sandbox-limited",
                            if p.limited_review_allowed {
                                Key::ProjectReviewCommands
                            } else {
                                Key::ProjectFilesOnly
                            },
                            Environment::Limited,
                        )),
                ),
        )
    }

    pub(in crate::desktop) fn open_notice_details(
        &mut self,
        expected: Option<(LocalSessionId, std::time::Instant)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(id) = self.active else { return false };
        let Some(c) = self.active_session() else {
            return false;
        };
        let Some((text, at)) = c.notice_details() else {
            return false;
        };
        if expected.is_some_and(|expected| expected != (id, at))
            || self.error.is_some()
            || (c.showing_draft() && c.can_restore(cx) && c.panel() == Panel::Session && c.idle())
        {
            return false;
        }
        let text = crate::model::watch::notification(self.lang, text)
            .map_or_else(|| text.into(), Into::into);
        self.text_preview = Some(TextPreview::new(text, None));
        self.sessions.get_mut(&id).unwrap().dismiss_notice();
        cx.notify();
        true
    }

    fn notice_toast(&self, c: &Session, text: &str, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let text = match text.strip_prefix("model switched to ") {
            Some(model) if self.lang != Locale::En => {
                let model =
                    model.replacen(" (effort: ", &format!(" ({} · ", self.t(Key::Effort)), 1);
                format!("{} {model}", self.t(Key::ModelSwitched))
            }
            _ => crate::model::watch::notification(self.lang, text)
                .unwrap_or_else(|| text.to_owned()),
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
                    body.id("permission-report")
                        .debug_selector(|| "permission-report".into())
                        .scrollable()
                        .max_h(px(168.))
                        .child(text)
                        .into_any_element()
                } else {
                    body.truncate().child(t.marquee(text)).into_any_element()
                }
            })
            .when_some(c.notice_details(), |bar, (_, at)| {
                let expected = (self.active.unwrap(), at);
                let title = self.t(Key::NoticeDetails);
                let label = if bindings::notice_key_available(cx) {
                    format!("{title} · F6")
                } else {
                    title.into()
                };
                bar.child(
                    t.button("notice-details", label, false)
                        .debug_selector(|| "notice-details".into())
                        .flex_shrink_0()
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.open_notice_details(Some(expected), cx);
                        })),
                )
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

    pub(super) fn draft_retry(
        &self,
        id: LocalSessionId,
        c: &Session,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        (self.reading_id() == Some(id)
            && matches!(c.error(), Some(Caption::Local(Key::DraftLoadFailed)))
            && c.can_retry_draft(cx))
        .then(|| {
            self.theme
                .button("retry-draft", self.t(Key::Retry), false)
                .debug_selector(|| "retry-draft".into())
                .flex_shrink_0()
                .on_click(cx.listener(move |d, _, _, cx| d.retry_draft(id, cx)))
        })
    }

    fn alert(&self, c: &Session, cx: &Context<Self>) -> Option<Div> {
        let restore =
            c.showing_draft() && c.can_restore(cx) && c.panel() == Panel::Session && c.idle();
        let mut alert = if let Some(error) = c.error() {
            let height = if c.pending().is_some() { 34. } else { 64. };
            self.error_bar("issue", "copy-issue", error, height, cx)
                .children(self.draft_retry(self.active?, c, cx))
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
