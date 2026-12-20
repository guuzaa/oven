use super::*;
use crate::desktop::onboarding::{Guide, Step};

impl Desktop {
    pub(super) fn onboarding(&self, w: &Window, guide: &Guide, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut page = column()
            .size_full()
            .bg(rgb(t.page))
            .items_center()
            .child(
                div()
                    .w_full()
                    .h(px(ui::HEADER))
                    .flex_shrink_0()
                    .on_mouse_down(MouseButton::Left, ui::drag_titlebar),
            )
            .children(self.open_error(cx));
        if self.navigation.loading() || guide.form.configuring {
            let message = if guide.form.configuring {
                Key::Connecting
            } else {
                Key::Opening
            };
            return page.child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(Icon::Oven.draw(36.))
                    .child(t.muted(self.t(message))),
            );
        }
        if guide.step == Step::Welcome {
            return page
                .child(
                    column()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .child(Icon::Oven.draw(60.).text_color(rgb(t.ink)))
                        .child(
                            heading(self.t(Key::WelcomeOven))
                                .mt_3()
                                .text_size(px(30.))
                                .line_height(px(40.)),
                        )
                        .child(
                            div()
                                .max_w(px(470.))
                                .text_center()
                                .text_color(rgb(t.muted))
                                .child(self.t(Key::GuideIntro)),
                        )
                        .child(
                            t.button("guide-start", self.t(Key::BeginSetup), true)
                                .debug_selector(|| "guide-start".into())
                                .mt_5()
                                .h(px(40.))
                                .px_6()
                                .text_size(px(14.))
                                .child(Icon::Forward.draw(15.).text_color(rgb(t.page)))
                                .on_click(
                                    cx.listener(|s, _, _, cx| s.guide_step(Step::Providers, cx)),
                                ),
                        )
                        .child(
                            t.button("guide-later", self.t(Key::Later), false)
                                .debug_selector(|| "guide-later".into())
                                .when(guide.cursor == Some(1), |b| t.focused_row(b))
                                .text_color(rgb(t.muted))
                                .on_click(cx.listener(|s, _, _, cx| s.skip_guide(cx))),
                        ),
                )
                .pb(px(ui::HEADER))
                .child(self.welcome_language(guide, cx));
        }
        page = page.child(self.guide_nav(guide, cx));
        let content = match guide.step {
            Step::Welcome => unreachable!(),
            Step::Providers => self.guide_choices(w, guide, cx),
            Step::Setup => self
                .provider_form(w, &guide.form, &[], cx)
                .when_some(guide.issue, |b, issue| {
                    b.child(
                        div()
                            .px_6()
                            .py_1()
                            .text_color(rgb(t.bad))
                            .text_size(px(ui::LABEL))
                            .child(self.t(issue)),
                    )
                })
                .child(
                    bar()
                        .border_t_1()
                        .border_color(rgb(t.line))
                        .p_4()
                        .gap_3()
                        .child(t.muted(self.t(Key::GuideVerify)).flex_1().min_w_0())
                        .child(
                            t.button("guide-verify", self.t(Key::VerifySave), true)
                                .debug_selector(|| "guide-verify".into())
                                .h(px(36.))
                                .on_click(cx.listener(|s, _, _, cx| s.guide_verify(cx))),
                        ),
                ),
            Step::Project => self.guide_project(guide, cx),
        };
        page.child(content.w_full().max_w(px(584.))).pb_5()
    }

    fn welcome_language(&self, guide: &Guide, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let open = guide.language_cursor.is_some();
        let trigger = t
            .control("guide-language")
            .occlude()
            .debug_selector(|| "guide-language".into())
            .aria_label(format!("{} · {}", self.t(Key::Language), self.lang.name()))
            .aria_expanded(open)
            .px_3()
            .when(open || guide.cursor == Some(2), |b| t.focused_row(b))
            .child(Icon::Language.draw(16.).text_color(rgb(t.muted)))
            .child(self.lang.name())
            .child(
                if open { Icon::Up } else { Icon::Down }
                    .draw(14.)
                    .text_color(rgb(t.muted)),
            )
            .on_click(cx.listener(|s, _, _, cx| s.toggle_guide_language(cx)));
        let field = column()
            .absolute()
            .right_4()
            .top(px((ui::HEADER - ui::CONTROL) / 2.))
            .items_end()
            .gap_1()
            .child(trigger);
        let Some(cursor) = guide.language_cursor else {
            return field;
        };
        let mut options = column()
            .w(px(168.))
            .p_1()
            .bg(rgb(t.page))
            .rounded(px(ui::RADIUS))
            .shadow_lg()
            .border_1()
            .border_color(rgb(t.line))
            .occlude();
        for (i, lang) in Locale::ALL.into_iter().enumerate() {
            options = options.child(
                t.button(("guide-locale", i), lang.name(), false)
                    .debug_selector(move || format!("guide-locale-{}", lang.code()))
                    .px_2()
                    .justify_between()
                    .aria_selected(lang == self.lang)
                    .when(lang == self.lang, |b| b.child(Icon::Check.draw(14.)))
                    .when(i == cursor, |b| b.bg(rgb(t.selected)))
                    .on_click(cx.listener(move |s, _, _, cx| s.guide_language(lang, cx))),
            );
        }
        field
            .child(options)
            .on_mouse_down_out(cx.listener(|s, _, _, cx| s.toggle_guide_language(cx)))
    }

    fn guide_nav(&self, guide: &Guide, cx: &Context<Self>) -> Div {
        let project = guide.step == Step::Project;
        let t = self.theme;
        let progress = bar()
            .gap_3()
            .child(if guide.configured {
                Icon::Check.draw(15.).into_any_element()
            } else {
                div().child("1").into_any_element()
            })
            .child(self.t(if guide.configured {
                Key::ModelReady
            } else {
                Key::ConnectModel
            }))
            .child(div().w(px(32.)).h(px(1.)).bg(rgb(t.line)))
            .child(
                bar()
                    .when(!project, |b| b.text_color(rgb(t.muted)))
                    .child("2")
                    .child(self.t(Key::ChooseProject)),
            );
        bar()
            .w_full()
            .max_w(px(720.))
            .px_6()
            .pb_4()
            .justify_between()
            .child(
                t.control("guide-back")
                    .px_2()
                    .aria_label(self.t(Key::GoBack))
                    .child(Icon::Back.draw(15.))
                    .child(self.t(Key::GoBack))
                    .on_click(cx.listener(|s, _, _, cx| s.guide_back(cx))),
            )
            .child(
                progress
                    .text_size(px(ui::LABEL))
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(
                t.button(
                    "guide-skip",
                    self.t(if guide.configured && !project {
                        Key::ChooseProject
                    } else {
                        Key::Skip
                    }),
                    false,
                )
                .debug_selector(|| "guide-skip".into())
                .text_color(rgb(t.muted))
                .on_click(cx.listener(|s, _, _, cx| s.guide_next(cx))),
            )
    }

    fn guide_choices(&self, w: &Window, guide: &Guide, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let catalog = oven_models::snapshot();
        let mut list = column()
            .id("guide-providers")
            .track_scroll(&guide.scroll)
            .flex_1()
            .overflow_y_scroll()
            .gap_1();
        let mut custom_row = None;
        for (i, provider) in guide.providers(cx).into_iter().enumerate() {
            let custom = provider.slug().is_empty();
            let title = if custom {
                self.t(Key::CustomProvider).to_owned()
            } else {
                catalog.provider_title(&provider)
            };
            let hint = if custom {
                self.t(Key::CustomHint)
            } else {
                catalog.connection(&provider).model.unwrap_or_default()
            };
            let focused = guide.cursor == Some(i);
            let row = t
                .nav(
                    ("guide-provider", i),
                    Icon::provider(provider.slug()),
                    title,
                )
                .h(px(40.))
                .aria_selected(focused)
                .when(focused, |b| t.focused_row(b))
                .child(t.muted(hint).truncate())
                .child(Icon::Forward.draw(15.))
                .on_click(cx.listener(move |s, _, _, cx| s.guide_provider(provider.clone(), cx)));
            if custom {
                custom_row = Some(
                    row.debug_selector(|| "guide-custom".into())
                        .border_1()
                        .border_color(rgb(t.line)),
                );
            } else {
                list = list.child(row);
            }
        }
        column()
            .flex_1()
            .px_6()
            .py_3()
            .gap_3()
            .child(heading(self.t(Key::Providers)))
            .child(t.muted(self.t(Key::GuideProvider)))
            .child(t.field(&guide.filter, w, cx))
            .child(list)
            .children(custom_row)
    }

    fn guide_project(&self, guide: &Guide, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let recent = &self.sidebar.recent;
        let mut list = column()
            .id("guide-recent")
            .track_scroll(&guide.scroll)
            .overflow_y_scroll()
            .max_h(px(210.))
            .gap_1();
        for (i, path) in recent.iter().enumerate() {
            let path = path.clone();
            let title = path.display().to_string();
            let focused = guide.cursor == Some(i);
            list = list.child(
                t.nav(("guide-recent", i), Icon::Folder, title.clone())
                    .tooltip(ui::hint(t, title))
                    .h(px(36.))
                    .aria_selected(focused)
                    .when(focused, |b| t.focused_row(b))
                    .on_click(cx.listener(move |s, _, _, cx| s.switch_project(path.clone(), cx))),
            );
        }
        column()
            .flex_1()
            .px_6()
            .justify_center()
            .gap_3()
            .on_drop(cx.listener(|s, paths: &ExternalPaths, _, cx| s.guide_drop(paths.paths(), cx)))
            .child(
                column()
                    .flex_shrink_0()
                    .items_center()
                    .gap_3()
                    .py_4()
                    .child(Icon::FolderOpen.draw(40.).text_color(rgb(t.ink)))
                    .child(heading(self.t(Key::ProjectRequired)))
                    .child(t.muted(self.t(Key::ChooseHint)).text_center())
                    .child(
                        t.button("guide-open", self.t(Key::Open), true)
                            .debug_selector(|| "guide-open".into())
                            .h(px(38.))
                            .px_6()
                            .mt_2()
                            .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
                    )
                    .child(t.muted(self.t(Key::OrDropFolder))),
            )
            .when(!recent.is_empty(), |b| {
                b.child(t.muted(self.t(Key::MenuRecent))).child(list)
            })
    }
}
