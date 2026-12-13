use super::*;

use super::super::sessions::{Item, Target};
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
            .w(px(276.))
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
                                    s.clear_search(cx);
                                    s.sidebar_open = false;
                                    s.refocus = true;
                                    cx.notify()
                                })),
                        )
                    }),
            );
        side = side
            .child(
                bar()
                    .pl_2()
                    .gap_1()
                    .child(
                        div()
                            .text_color(rgb(t.muted))
                            .flex_1()
                            .text_size(px(13.))
                            .child(self.t(Key::Projects)),
                    )
                    .child(
                        t.control("filter-projects")
                            .w(px(29.))
                            .when(self.filtering, |b| b.bg(rgb(t.selected)))
                            .child(Icon::Filter.draw(17.))
                            .on_click(cx.listener(|s, _, w, cx| {
                                if s.filtering {
                                    s.clear_search(cx);
                                    s.refocus = true;
                                    cx.notify()
                                } else {
                                    s.show_search(w, cx)
                                }
                            })),
                    )
                    .child(
                        t.control("add-project")
                            .w(px(29.))
                            .child(Icon::FolderAdd.draw(17.))
                            .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
                    ),
            )
            .when(self.filtering, |b| {
                b.child(
                    bar()
                        .h(px(34.))
                        .px_2()
                        .rounded_lg()
                        .bg(rgb(t.hover))
                        .child(Icon::Search.draw(15.))
                        .child(div().flex_1().min_w_0().child(self.search.clone()))
                        .child(
                            t.control("close-filter")
                                .w(px(20.))
                                .child(Icon::Close.draw(14.))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.clear_search(cx);
                                    s.refocus = true;
                                    cx.notify()
                                })),
                        ),
                )
            })
            .child(self.project_tree(cx));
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

    fn project_tree(&self, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let mut tree = column()
            .id("project-tree")
            .flex_1()
            .overflow_y_scroll()
            .gap(px(2.));
        let groups = self.groups(cx);
        if groups.is_empty() && self.filtering {
            tree = tree.child(t.muted(self.t(Key::NoMatch)).p_2());
        }
        for (i, group) in groups.iter().enumerate() {
            let path = group.root.clone();
            let toggle = path.clone();
            let icon = if group.expanded {
                Icon::FolderOpen
            } else {
                Icon::Folder
            };
            let current = self.active.is_some_and(|j| self.chats[&j].root == path);
            let mut folder = column().id(("project", i)).flex_shrink_0().child(
                bar()
                    .group("folder")
                    .gap_0()
                    .h(px(34.))
                    .rounded(px(8.))
                    .hover(move |b| b.bg(rgb(t.hover)))
                    .child(
                        bar()
                            .id("toggle")
                            .flex_1()
                            .flex_shrink(1.)
                            .min_w_0()
                            .h_full()
                            .px_2()
                            .gap_2()
                            .cursor_pointer()
                            .text_size(px(14.))
                            .when(current, |b| b.font_weight(FontWeight::MEDIUM))
                            .child(icon.draw(17.).text_color(rgb(t.muted)))
                            .child(div().flex_1().truncate().child(group.name.clone()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                let searching = !s.search.read(cx).text.trim().is_empty();
                                s.groups.take();
                                s.clear_search(cx);
                                if searching || !s.expanded.remove(&toggle) {
                                    s.expanded.insert(toggle.clone());
                                    s.load_history(vec![toggle.clone()], cx);
                                }
                                s.refocus = true;
                                cx.notify()
                            })),
                    )
                    .child(
                        t.control("new-chat")
                            .w(px(28.))
                            .h(px(28.))
                            .when(!current, |b| {
                                b.invisible().group_hover("folder", |b| b.visible())
                            })
                            .child(Icon::New.draw(15.))
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.open(path.clone(), None, cx)),
                            ),
                    ),
            );
            if group.expanded {
                if group.chats.is_empty() {
                    let root = group.root.clone();
                    folder = folder.child(
                        t.nav("empty-new", Icon::New, self.t(Key::New))
                            .text_color(rgb(t.muted))
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.open(root.clone(), None, cx)),
                            ),
                    );
                }
                for (j, item) in group.chats.iter().enumerate() {
                    folder = folder.child(self.session_row(j, item.clone(), cx))
                }
                folder = folder.pb_2()
            }
            tree = tree.child(folder);
        }
        tree
    }

    fn session_row(
        &self,
        index: usize,
        item: std::rc::Rc<Item>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let (selected, status) = match &item.target {
            Target::Live(i) => {
                let chat = &self.chats[i];
                (
                    self.active == Some(*i) && !self.preferences.open,
                    if chat.pending().is_some() {
                        Some(Key::Waiting)
                    } else if chat.frame.levels.phase.is_active() {
                        Some(Key::Running)
                    } else {
                        None
                    },
                )
            }
            Target::Saved(..) => (false, None),
        };
        let caption = status.map(|key| self.t(key).to_owned()).or_else(|| {
            item.modified
                .map(|time| self.lang.age(time.elapsed().unwrap_or_default().as_secs()))
        });
        let color = if status.is_some() || selected {
            t.accent
        } else {
            t.muted
        };
        t.control(("session", index))
            .justify_start()
            .px_2()
            .gap_2()
            .when(selected, |b| b.bg(rgb(t.selected)))
            .child(
                div()
                    .w(px(17.))
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .size(px(6.))
                            .rounded_full()
                            .bg(rgb(color))
                            .when(!selected && status.is_none(), |d| d.opacity(0.45)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(item.title.clone()),
            )
            .when_some(caption, |b, text| {
                b.child(
                    t.muted(text)
                        .flex_shrink_0()
                        .when(status.is_some(), |b| b.text_color(rgb(t.accent))),
                )
            })
            .on_click(cx.listener(move |s, _, _, cx| s.select_session(item.target.clone(), cx)))
    }
}
