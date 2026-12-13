use super::*;

use super::super::sessions::{Target, project_name};
impl Desktop {
    pub(super) fn welcome(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        column().flex_1().items_center().justify_center().child(
            column()
                .w(px(380.))
                .items_center()
                .gap_4()
                .child(
                    div()
                        .size(px(72.))
                        .rounded(px(21.))
                        .bg(rgb(t.bubble))
                        .text_color(rgb(t.accent))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::Folder.draw(34.)),
                )
                .child(heading(self.t(Key::Choose)))
                .child(
                    div()
                        .text_center()
                        .text_color(rgb(t.muted))
                        .line_height(px(23.))
                        .child(self.t(Key::ChooseHint)),
                )
                .child(
                    t.button("welcome-open", self.t(Key::Open), true)
                        .h(px(39.))
                        .px_5()
                        .gap_3()
                        .child(
                            div()
                                .text_size(px(12.))
                                .child(if cfg!(target_os = "macos") {
                                    "⌘ O"
                                } else {
                                    "Ctrl O"
                                }),
                        )
                        .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
                ),
        )
    }
    pub(super) fn sidebar(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut side = column()
            .w(px(252.))
            .flex_shrink_0()
            .px(px(14.))
            .pb_3()
            .gap_2()
            .child(
                bar()
                    .h(px(56.))
                    .px_2()
                    .text_color(rgb(t.ink))
                    .child(div().text_color(rgb(t.accent)).child(Icon::Oven.draw(24.)))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Oven"),
                    )
                    .when(self.active.is_some(), |b| {
                        b.child(
                            t.control("hide-sidebar")
                                .w(px(30.))
                                .child(Icon::Sidebar.draw(17.))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.project_menu = false;
                                    s.sidebar_open = false;
                                    s.refocus = true;
                                    cx.notify()
                                })),
                        )
                    }),
            );
        if let Some(i) = self.active {
            let path = self.chats[i].root.clone();
            side = side
                .child(
                    column()
                        .flex_shrink_0()
                        .child(
                            t.nav("folder", Icon::Folder, project_name(&path))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(
                                    if self.project_menu {
                                        Icon::Up
                                    } else {
                                        Icon::Down
                                    }
                                    .draw(13.),
                                )
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.project_menu = !s.project_menu;
                                    if let Some(i) = s.active {
                                        s.chats[i].mode_cursor = None
                                    }
                                    s.refocus = true;
                                    cx.notify()
                                })),
                        )
                        .when(self.project_menu, |b| {
                            b.on_mouse_down_out(cx.listener(|s, _, _, cx| {
                                s.project_menu = false;
                                cx.notify()
                            }))
                            .child(
                                self.project_list(cx)
                                    .max_h(px(208.))
                                    .bg(rgb(t.page))
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(rgb(t.line))
                                    .p_1(),
                            )
                        }),
                )
                .child(
                    t.nav("new", Icon::New, self.t(Key::New))
                        .text_color(rgb(t.accent))
                        .on_click(cx.listener(move |s, _, _, cx| s.open(path.clone(), None, cx))),
                )
                .child(
                    bar()
                        .px_2()
                        .h(px(34.))
                        .text_color(rgb(t.muted))
                        .rounded(px(9.))
                        .bg(rgb(t.hover))
                        .child(Icon::Search.draw(16.))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_color(rgb(t.ink))
                                .child(self.search.clone()),
                        )
                        .when(!self.search.read(cx).text.is_empty(), |b| {
                            b.child(
                                t.control("clear-search")
                                    .w(px(20.))
                                    .child(Icon::Close.draw(14.))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.search.update(cx, |f, cx| f.set(String::new(), cx));
                                        cx.notify()
                                    })),
                            )
                        }),
                )
                .child(self.sessions(i, cx));
        } else {
            side = side.child(self.project_list(cx).flex_1())
        }
        let mut tools = bar()
            .gap_2()
            .px_2()
            .text_size(px(11.))
            .text_color(rgb(t.muted));
        for (name, ok) in &self.tools {
            tools = tools.child(
                div()
                    .when(!*ok, |d| d.text_color(rgb(t.bad)))
                    .child(if *ok {
                        name.to_string()
                    } else {
                        format!("{} {}", name, self.t(Key::Missing))
                    }),
            )
        }
        side.child(
            column()
                .gap_1()
                .pt_2()
                .border_t_1()
                .border_color(rgb(t.line))
                .when(self.active.is_some(), |b| {
                    b.child(
                        t.nav("open", Icon::Folder, self.t(Key::Open))
                            .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
                    )
                })
                .child(
                    t.nav("preferences", Icon::Settings, self.t(Key::Preferences))
                        .when(self.preferences.open, |b| b.bg(rgb(t.selected)))
                        .child(t.muted(if cfg!(target_os = "macos") {
                            "⌘ ,"
                        } else {
                            "Ctrl ,"
                        }))
                        .on_click(cx.listener(|s, _, _, cx| s.show_settings(cx))),
                )
                .child(tools),
        )
    }

    fn project_list(&self, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let mut list = column().id("recent").overflow_y_scroll().gap_1();
        if !self.recent.is_empty() {
            list = list.child(t.muted(self.t(Key::Recent)).px_2().py_1());
        }
        for (j, path) in self.recent.iter().cloned().enumerate() {
            let current = self.active.is_some_and(|i| self.chats[i].root == path);
            list = list.child(
                t.control(("recent", j))
                    .justify_start()
                    .h(px(46.))
                    .px_2()
                    .child(Icon::Folder.draw(15.))
                    .child(
                        column()
                            .flex_1()
                            .child(div().truncate().child(project_name(&path)))
                            .child(t.muted(path.display().to_string()).truncate()),
                    )
                    .when(current, |b| {
                        b.bg(rgb(t.bubble)).child(Icon::Check.draw(14.))
                    })
                    .on_click(cx.listener(move |s, _, _, cx| s.switch_project(path.clone(), cx))),
            );
        }
        if self.active.is_some() {
            list = list.child(
                t.nav("pick-folder", Icon::New, self.t(Key::Open))
                    .text_color(rgb(t.accent))
                    .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
            )
        }
        list
    }
    fn sessions(&self, i: usize, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;

        let mut rows = column()
            .id("sessions")
            .flex_1()
            .overflow_y_scroll()
            .gap(px(1.));
        let mut any = false;
        let mut history = false;
        for (j, (target, title)) in self.matches(i, cx).enumerate() {
            let Target::Live(j) = target else {
                if !history {
                    rows = rows.child(t.muted(self.t(Key::History)).mt_2().py_2().px_2());
                    history = true;
                }
                rows = rows.child(t.nav(("saved", j), Icon::History, title).on_click(
                    cx.listener(move |s, _, _, cx| s.select_session(target.clone(), cx)),
                ));
                continue;
            };
            let c = &self.chats[j];
            if !any {
                rows = rows.child(t.muted(self.t(Key::Chats)).px_2().py_2());
                any = true
            }
            let status = if c.frame.pending.is_some() {
                Some(Key::Waiting)
            } else if c.frame.levels.phase.is_active() {
                Some(Key::Running)
            } else {
                None
            };
            rows = rows.child(
                t.nav(("chat", j), Icon::Chat, title)
                    .when(i == j, |b| {
                        b.bg(rgb(t.selected)).font_weight(FontWeight::MEDIUM)
                    })
                    .when_some(status, |b, k| {
                        b.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(t.accent))
                                .child(self.t(k)),
                        )
                    })
                    .on_click(cx.listener(move |s, _, _, cx| s.activate(j, cx))),
            );
        }
        if !any && !history {
            rows = rows.child(t.muted(self.t(Key::NoMatch)).p_2())
        }
        rows
    }
}
