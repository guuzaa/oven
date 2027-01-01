use super::*;
use crate::desktop::onboarding::{Guide, Step};

impl Desktop {
    pub(super) fn onboarding(&self, w: &Window, guide: &Guide, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut page = column().size_full().bg(rgb(t.page)).items_center().child(
            div()
                .w_full()
                .h(px(ui::HEADER))
                .flex_shrink_0()
                .on_mouse_down(MouseButton::Left, ui::drag_titlebar),
        );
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
                        .child(Icon::Oven.tinted(60., t.ink))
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
                            self.button("guide-start", Key::BeginSetup, true)
                                .mt_5()
                                .h(px(40.))
                                .px_6()
                                .text_size(px(14.))
                                .child(Icon::Forward.tinted(15., t.page))
                                .on_click(
                                    cx.listener(|s, _, _, cx| s.guide_step(Step::Providers, cx)),
                                ),
                        )
                        .child(
                            self.button("guide-later", Key::Later, false)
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
                .provider_form(w, &guide.form, cx)
                .children(guide.issue.map(|issue| {
                    div()
                        .px_6()
                        .py_1()
                        .text_color(rgb(t.bad))
                        .text_size(px(ui::LABEL))
                        .child(self.t(issue))
                }))
                .child(
                    bar()
                        .border_t_1()
                        .border_color(rgb(t.line))
                        .p_4()
                        .gap_3()
                        .child(t.muted(self.t(Key::GuideVerify)).flex_1().min_w_0())
                        .child(
                            self.button("guide-verify", Key::VerifySave, true)
                                .h(px(36.))
                                .on_click(cx.listener(|s, _, _, cx| s.guide_verify(cx))),
                        ),
                ),
            Step::Workspace => self.workspace_chooser(Some(guide), cx),
        };
        page.child(content.w_full().max_w(px(584.))).pb_5()
    }

    fn welcome_language(&self, guide: &Guide, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let open = guide.language_cursor.is_some();
        let trigger = t
            .control("guide-language")
            .occlude()
            .aria_label(format!("{} · {}", self.t(Key::Language), self.lang.name()))
            .aria_expanded(open)
            .px_3()
            .when(open || guide.cursor == Some(2), |b| t.focused_row(b))
            .child(Icon::Language.tinted(16., t.muted))
            .child(self.lang.name())
            .child(menu_arrow(t.muted, 14., open))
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
        let mut options = t.menu_surface(column()).w(px(168.));
        for (i, lang) in Locale::ALL.into_iter().enumerate() {
            options = options.child(
                t.menu_option(
                    ("guide-locale", i),
                    lang.name(),
                    lang == self.lang,
                    i == cursor,
                )
                .debug_selector(move || format!("guide-locale-{}", lang.code()))
                .on_click(cx.listener(move |s, _, _, cx| s.guide_language(lang, cx))),
            );
        }
        field
            .child(options)
            .on_mouse_down_out(cx.listener(|s, _, _, cx| s.toggle_guide_language(cx)))
    }

    fn guide_nav(&self, guide: &Guide, cx: &Context<Self>) -> Div {
        let workspace = guide.step == Step::Workspace;
        let t = self.theme;
        let progress = bar()
            .gap_3()
            .child(if guide.configured {
                Icon::Check.draw(15.).into_any_element()
            } else {
                div().child("1").into_any_element()
            })
            .child(
                self.lang
                    .choose(guide.configured, Key::ModelReady, Key::ConnectModel),
            )
            .child(div().w(px(32.)).h(px(1.)).bg(rgb(t.line)))
            .child(
                bar()
                    .when(!workspace, |b| b.text_color(rgb(t.muted)))
                    .child("2")
                    .child(self.t(Key::ChooseWorkspace)),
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
                    self.lang.choose(
                        guide.configured && !workspace,
                        Key::ChooseWorkspace,
                        Key::Skip,
                    ),
                    false,
                )
                .text_color(rgb(t.muted))
                .on_click(cx.listener(|s, _, _, cx| s.guide_next(cx))),
            )
    }

    fn guide_choices(&self, w: &Window, guide: &Guide, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let catalog = oven_models::snapshot();
        let mut list = column()
            .id("guide-providers")
            .scrollable_with(&guide.picker.scroll)
            .flex_1()
            .gap_1();
        let providers = guide.providers(cx);
        let selected = guide.picker.selected(&providers, true, cx);
        if providers.len() == 1 {
            list = list.child(self.no_providers(&guide.picker, cx));
        }
        let mut custom_row = None;
        for (i, provider) in providers.into_iter().enumerate() {
            let custom = provider.slug().is_empty();
            let focused = selected == Some(i);
            let row = self
                .provider_row(None, &catalog, &provider, i, focused)
                .h(px(40.))
                .on_click(cx.listener(move |s, _, _, cx| s.guide_provider(provider.clone(), cx)));
            if custom {
                custom_row = Some(
                    row.debug_selector(|| "guide-custom".into())
                        .when(!focused, |b| b.border_color(rgb(t.line))),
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
            .child(self.billing_filters(&guide.picker, cx))
            .child(t.field(&guide.picker.query, w, cx))
            .child(list)
            .children(custom_row)
    }

    pub(super) fn workspace_chooser(&self, guide: Option<&Guide>, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let recent = self.recent_workspaces();
        let shortcut = bindings::current(cx).primary(Shortcut::Open);
        let id = if guide.is_some() {
            "guide-open"
        } else {
            "open-workspace"
        };
        let open = t
            .base_control(id, t.pressed)
            .aria_label(self.t(Key::Open))
            .aria_description(self.t(Key::ChooseHint))
            .mt_2()
            .h(px(38.))
            .px_4()
            .bg(rgb(t.primary))
            .text_color(rgb(t.page))
            .font_weight(FontWeight::MEDIUM)
            .child(Icon::FolderOpen.tinted(17., t.page))
            .child(self.t(Key::Open))
            .when(!shortcut.is_empty(), |b| {
                b.child(div().text_size(px(12.)).opacity(0.8).child(shortcut))
            })
            .on_click(cx.listener(|s, _, _, cx| s.choose(cx)));
        let icon = if guide.is_some() {
            Icon::FolderOpen
        } else {
            Icon::Oven
        };
        let intro = column()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .child(icon.tinted(40., t.ink))
            .child(heading(self.t(Key::WorkspaceRequired)).text_center())
            .child(
                t.muted(self.t(Key::ChooseHint))
                    .max_w(px(420.))
                    .text_center(),
            )
            .child(open)
            .child(t.muted(self.t(Key::OrDropFolder)));
        let panel = column()
            .debug_selector(|| "workspace-chooser".into())
            .flex_1()
            .px_6()
            .items_center()
            .justify_center()
            .gap_6()
            .drag_over::<ExternalPaths>(move |area, _, _, _| area.bg(rgb(t.faint)))
            .on_drop(
                cx.listener(|s, paths: &ExternalPaths, _, cx| s.drop_workspace(paths.paths(), cx)),
            )
            .child(intro);
        if recent.is_empty() {
            return panel;
        }
        let mut list = column().w_full().gap_1();
        for (i, path) in recent.iter().enumerate() {
            let selected = self.sidebar.recent_cursor.as_ref() == Some(path);
            let full = oven_host::display_path(path);
            let path = path.clone();
            let row = t
                .control(("recent-workspace", i))
                .aria_label(full.clone())
                .aria_selected(selected)
                .tooltip(ui::hint(t, full))
                .justify_start()
                .h(px(36.))
                .px_2()
                .gap_2()
                .border_1()
                .border_color(transparent_black())
                .when(selected, |b| t.focused_row(b))
                .child(Icon::Folder.tinted(16., t.muted))
                .child(
                    t.row_label(crate::desktop::sidebar::name(&path))
                        .max_w(relative(0.55))
                        .font_weight(FontWeight::MEDIUM),
                )
                .children(path.parent().map(|parent| {
                    t.muted_marquee(oven_host::display_path(parent))
                        .min_w_0()
                        .truncate()
                        .text_ellipsis_start()
                        .flex_1()
                }))
                .child(Icon::Forward.tinted(14., t.muted).ml_auto())
                .on_click(cx.listener(move |s, _, _, cx| s.switch_workspace(path.clone(), cx)));
            list = list.child(row);
        }
        let list = if let Some(guide) = guide {
            list.id("guide-recent")
                .scrollable_with(&guide.scroll)
                .max_h(px(168.))
                .into_any_element()
        } else {
            list.into_any_element()
        };
        panel.child(
            column()
                .w_full()
                .max_w(px(420.))
                .gap_1()
                .child(t.muted(self.t(Key::MenuRecent)).px_2())
                .child(list),
        )
    }
}
