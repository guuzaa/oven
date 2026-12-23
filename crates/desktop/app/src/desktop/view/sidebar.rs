use super::*;

use super::super::{
    sessions::{Group, Item, Target},
    sidebar::SearchTarget,
};

enum SessionRow {
    Search,
    Tree { last: bool },
}

fn session_branch(t: Theme, selected: bool, last: bool) -> Div {
    let line = rgb(t.ink).opacity(0.12);
    let branch = if selected {
        rgb(t.ink).opacity(0.42)
    } else {
        line
    };
    // Align the 1px trunk with the folder icon centered at 16.5px.
    column()
        .absolute()
        .left(px(16.))
        .top_0()
        .bottom_0()
        .w(px(10.))
        .child(
            div()
                .h(relative(0.5))
                .border_l_1()
                .border_b_1()
                .border_color(branch)
                .when(last, |b| {
                    b.rounded_bl(px(4.))
                        .debug_selector(|| "session-tree-end".into())
                }),
        )
        .when(!last, |b| {
            b.child(div().flex_1().border_l_1().border_color(line))
        })
}

fn visible_sessions<T>(
    items: &[T],
    limit: usize,
    active: impl Fn(&T) -> bool,
) -> impl Iterator<Item = (usize, &T)> {
    let mut remaining = limit.saturating_sub(items.iter().filter(|item| active(item)).count());
    items.iter().enumerate().filter(move |(_, item)| {
        if active(item) {
            return true;
        }
        if remaining == 0 {
            return false;
        }
        remaining -= 1;
        true
    })
}

pub(super) fn width(w: &Window) -> Pixels {
    ui::sidebar_width(w.viewport_size().width)
}

const TOGGLE_WIDTH: f32 = 32.;
pub(super) const INSET: f32 = 16.;

fn toggle_left(w: &Window, visible: Pixels) -> Pixels {
    let min_x = if cfg!(target_os = "macos") && !w.is_fullscreen() {
        88. // Clear the traffic lights.
    } else {
        INSET
    };
    (visible - px(INSET + TOGGLE_WIDTH)).max(px(min_x))
}

pub(super) fn header_padding(w: &Window, visible: Pixels) -> Pixels {
    if cfg!(windows) {
        return px(INSET);
    }
    (toggle_left(w, visible) + px(TOGGLE_WIDTH + 4.) - visible).max(px(INSET))
}

impl Desktop {
    pub(super) fn sidebar_theme(&self) -> Theme {
        #[cfg(target_os = "macos")]
        if self.glass.is_some() {
            return self.theme.on_glass();
        }
        self.theme
    }

    pub(super) fn sidebar_toggle(
        &self,
        w: &Window,
        visible: Pixels,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let open = self.sidebar.open;
        let (icon, label) = if open {
            (Icon::SidebarOpen, Key::HideSidebar)
        } else {
            (Icon::Sidebar, Key::ShowSidebar)
        };
        self.theme
            .panel_toggle("toggle-sidebar", self.t(label), icon, open)
            .when(!cfg!(windows), |b| {
                b.absolute()
                    .left(toggle_left(w, visible))
                    .top(px((ui::HEADER - ui::CONTROL) / 2.))
            })
            .when(cfg!(windows), |b| b.mx_1().h(px(28.)))
            .w(px(TOGGLE_WIDTH))
            .occlude()
            .on_click(cx.listener(|s, _, w, cx| s.toggle_sidebar(w, cx)))
    }

    pub(super) fn sidebar_frame(&self, w: &Window, visible: Pixels, cx: &Context<Self>) -> Div {
        let full = width(w);
        let content = self
            .regions
            .sidebar
            .element(self, w, cx, div().w(full).flex_shrink_0());
        let frame = div().flex().w(visible).flex_shrink_0().overflow_hidden();
        let panel = div().flex().w(full).flex_shrink_0().ml(visible - full);
        #[cfg(target_os = "macos")]
        if let Some(glass) = &self.glass {
            // Keep the native surface still. Only the clip and GPUI content move.
            return frame
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(full)
                        .child(glass.clone()),
                )
                .child(panel.occlude().bg(self.theme.glass_tint()).child(content));
        }
        frame.child(panel.child(content))
    }

    pub(super) fn sidebar(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.sidebar_theme();
        let mut side = ui::sidebar(width(w))
            .when(cfg!(windows), |side| side.pt_2())
            .when(!cfg!(windows), |side| {
                side.child(
                    bar()
                        .h(px(ui::HEADER))
                        .on_mouse_down(MouseButton::Left, ui::drag_titlebar),
                )
            });
        if self.in_settings() {
            return side.child(self.settings_navigation(cx));
        }
        side = side
            .child(
                bar()
                    .pl_2()
                    .gap_1()
                    .child(
                        div()
                            .text_color(rgb(t.muted))
                            .flex_1()
                            .text_size(px(ui::LABEL))
                            .child(self.t(Key::Projects)),
                    )
                    .child(
                        t.icon_button(
                            "filter-projects",
                            self.t(Key::Search),
                            Icon::Search.draw(16.),
                        )
                        .debug_selector(|| "search-button".into())
                        .w(px(29.))
                        .on_click(cx.listener(|s, _, w, cx| s.show_search(w, cx))),
                    )
                    .child(
                        t.icon_button("add-project", self.t(Key::Open), Icon::FolderAdd.draw(17.))
                            .w(px(29.))
                            .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
                    ),
            )
            .child(self.project_tree(cx));
        side.child(self.utility_buttons(cx))
    }

    fn project_folder(&self, i: usize, group: &Group, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.sidebar_theme();
        let path = group.root.clone();
        let toggle = path.clone();
        let delete = path.clone();
        let icon = if group.expanded {
            Icon::FolderOpen
        } else {
            Icon::Folder
        };
        column().id(("project", i)).flex_shrink_0().child(
            bar()
                .group("project-row")
                .debug_selector(move || format!("project-row-{i}"))
                .gap_0()
                .h(px(ui::CONTROL))
                .rounded(px(ui::RADIUS))
                .hover(move |b| b.bg(rgb(t.hover)))
                .child(
                    bar()
                        .id("toggle")
                        .role(Role::Button)
                        .aria_label(group.name.clone())
                        .tooltip(ui::hint(t, oven_host::display_path(&group.root)))
                        .aria_expanded(group.expanded)
                        .flex_1()
                        .flex_shrink(1.)
                        .min_w_0()
                        .h_full()
                        .px_2()
                        .gap_2()
                        .cursor_pointer()
                        .text_size(px(ui::LABEL))
                        .child(icon.draw(17.).text_color(rgb(t.muted)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(group.name.clone()),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if s.sidebar.toggle_folder(&toggle) {
                                s.load_history(vec![toggle.clone()], cx);
                            }
                            cx.notify()
                        })),
                )
                .child(
                    t.icon_button("project-actions", self.t(Key::ProjectActions), "⋯")
                        .invisible()
                        .group_hover("project-row", |b| b.visible())
                        .w(px(28.))
                        .h(px(28.))
                        .text_color(rgb(t.muted))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.show_menu(w.mouse_position(), menu::Subject::Project(delete.clone()));
                            cx.notify();
                        })),
                )
                .child(
                    t.icon_button(
                        "new-chat",
                        self.t(Key::New),
                        Icon::Plus.draw(16.).text_color(rgb(t.muted)),
                    )
                    .w(px(28.))
                    .h(px(28.))
                    .invisible()
                    .group_hover("project-row", |b| b.visible())
                    .on_click(cx.listener(move |s, _, _, cx| s.open(path.clone(), None, cx))),
                ),
        )
    }

    pub(super) fn search_overlay(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let actions = self.search_actions(cx);
        let groups = self.sidebar.results(&self.chats, self.lang, cx);
        let header = bar()
            .h(px(50.))
            .px_4()
            .gap_3()
            .border_b_1()
            .border_color(rgb(t.line))
            .child(Icon::Search.draw(17.).text_color(rgb(t.muted)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(self.sidebar.search.clone()),
            )
            .child(
                t.icon_button("close-filter", self.t(Key::Dismiss), Icon::Close.draw(15.))
                    .w(px(26.))
                    .on_click(cx.listener(|s, _, w, cx| s.dismiss_search(w, cx))),
            );
        let mut body = column().flex_1().min_h_0().p_1().overflow_hidden();
        if !actions.is_empty() {
            body = body.child(t.muted(self.t(Key::QuickActions)).px_2().py_1());
            for (i, key) in actions.into_iter().enumerate() {
                let (icon, action) = if key == Key::New {
                    (Icon::New, Shortcut::New)
                } else {
                    (Icon::FolderOpen, Shortcut::Open)
                };
                let shortcut = bindings::current(cx).primary(action);
                let selected = self.sidebar.search_target == Some(SearchTarget::Action(key));
                body = body.child(
                    t.control(("quick-action", i))
                        .px_2()
                        .gap_2()
                        .aria_label(self.t(key))
                        .aria_selected(selected)
                        .when(selected, |b| b.bg(rgb(t.selected)))
                        .child(icon.draw(16.))
                        .child(div().flex_1().child(self.t(key)))
                        .when(!shortcut.is_empty(), |row| row.child(t.shortcut(shortcut)))
                        .on_click(cx.listener(move |s, _, w, cx| s.run_search_action(key, w, cx))),
                );
            }
        } else if groups.is_empty() {
            body = body.child(t.muted(self.t(Key::NoMatch)).p_4());
        }
        if !groups.is_empty() {
            body = body.child(self.search_results(groups, cx));
        }
        let mut footer = bar().border_t_1().border_color(rgb(t.line)).p_1().gap_1();
        for (i, key) in [Key::NoteAll, Key::MenuChat, Key::QuickActions]
            .into_iter()
            .enumerate()
        {
            let selected = self.sidebar.scope == key;
            footer = footer.child(
                t.button(("search-scope", i), self.t(key), false)
                    .debug_selector(move || format!("search-scope-{i}"))
                    .aria_selected(selected)
                    .when(selected, |b| b.bg(rgb(t.selected)))
                    .when(!selected, |b| b.text_color(rgb(t.muted)))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.sidebar.scope = key;
                        s.sidebar.reset_results();
                        s.sidebar.search.read(cx).focus.clone().focus(w, cx);
                        cx.notify();
                    })),
            );
        }
        ui::overlay()
            .child(
                ui::backdrop(0x00000033)
                    .id("search-backdrop")
                    .occlude()
                    .on_click(cx.listener(|s, _, w, cx| s.dismiss_search(w, cx))),
            )
            .child(
                t.modal_surface()
                    .id("search-dialog")
                    .debug_selector(|| "search-dialog".into())
                    .occlude()
                    .size_full()
                    .max_w(px(680.))
                    .max_h(px(446.))
                    .rounded(px(ui::PANEL_RADIUS))
                    .overflow_hidden()
                    .child(header)
                    .child(body)
                    .child(footer),
            )
    }

    fn search_result_row(
        &self,
        i: usize,
        group: &Group,
        start: usize,
        row: usize,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if row == start {
            let t = self.theme;
            let path = group.root.clone();
            let highlighted =
                self.sidebar.search_target == Some(SearchTarget::NewChat(path.clone()));
            bar()
                .id(("search-project", i))
                .h(px(ui::CONTROL))
                .px_2()
                .gap_2()
                .rounded(px(ui::RADIUS))
                .text_size(px(ui::LABEL))
                .text_color(rgb(t.muted))
                .child(Icon::Folder.draw(15.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(group.name.clone()),
                )
                .when(highlighted, |b| b.bg(rgb(t.selected)))
                .child(
                    t.button("search-new-chat", self.t(Key::New), false)
                        .on_click(cx.listener(move |s, _, _, cx| s.open(path.clone(), None, cx))),
                )
        } else {
            self.session_row(
                row,
                group.chats[row - start - 1].clone(),
                SessionRow::Search,
                cx,
            )
        }
    }

    fn search_results(&self, groups: &[Group], cx: &Context<Self>) -> impl IntoElement + use<> {
        let count = groups.iter().map(Group::row_count).sum();
        uniform_list(
            "project-results",
            count,
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let groups = s.sidebar.results(&s.chats, s.lang, cx);
                let mut rows = Vec::with_capacity(range.len());
                let mut start = 0;
                for (i, group) in groups.iter().enumerate() {
                    if start >= range.end {
                        break;
                    }
                    let end = start + group.row_count();
                    for row in start.max(range.start)..end.min(range.end) {
                        let content = s.search_result_row(i, group, start, row, cx);
                        rows.push(
                            column()
                                .id(("result", row))
                                .w_full()
                                .h(px(ui::CONTROL + 2.))
                                .child(content),
                        );
                    }
                    start = end;
                }
                rows
            }),
        )
        .track_scroll(&self.sidebar.result_scroll)
        .flex_1()
        .w_full()
    }

    fn project_tree(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.sidebar_theme();
        let groups = self.groups(cx);
        let mut tree = column()
            .id("project-tree")
            .track_scroll(&self.sidebar.tree_scroll)
            .flex_1()
            .overflow_y_scroll()
            .gap(px(2.));

        for (i, group) in groups.iter().enumerate() {
            let mut folder = self.project_folder(i, group, cx);
            if !group.expanded {
                tree = tree.child(folder);
                continue;
            }
            let limit = self.sidebar.session_limit(&group.root);
            let mut shown = 0;
            let mut sessions = visible_sessions(&group.chats, limit, |item| {
                matches!(item.target, Target::Live(id) if self.active == Some(id))
                    || self.sidebar.status(&item.target, &self.chats).is_some()
                    || self.sidebar.unread(&item.target, &self.chats).is_some()
            })
            .peekable();
            while let Some((j, item)) = sessions.next() {
                let row = SessionRow::Tree {
                    last: sessions.peek().is_none(),
                };
                folder = folder.child(self.session_row(j, item.clone(), row, cx));
                shown += 1;
            }
            if shown < group.chats.len() {
                let root = group.root.clone();
                folder = folder.child(
                    t.control("more-sessions")
                        .debug_selector(|| "more-sessions".into())
                        .justify_start()
                        .px_2()
                        .gap_2()
                        .text_color(rgb(t.muted))
                        .child(Icon::Down.draw(17.))
                        .child(self.t(Key::More))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.sidebar.show_more(root.clone(), shown);
                            cx.notify();
                        })),
                );
            }
            tree = tree.child(folder.pb_1());
        }
        tree.into_any_element()
    }

    fn session_row(
        &self,
        index: usize,
        item: std::rc::Rc<Item>,
        row: SessionRow,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let search_result = matches!(row, SessionRow::Search);
        let t = if search_result {
            self.theme
        } else {
            self.sidebar_theme()
        };
        let selected = !search_result
            && matches!(item.target, Target::Live(id) if self.active == Some(id) && !self.in_settings());
        let status = self
            .sidebar
            .status(&item.target, &self.chats)
            .or_else(|| self.sidebar.unread(&item.target, &self.chats));
        let unread = matches!(status, Some(Key::Unread | Key::Failed));
        let color = match status {
            Some(Key::Failed) => t.bad,
            Some(Key::Unread) => t.good,
            _ => t.accent,
        };
        let caption = status.map(|key| self.t(key).to_owned()).or_else(|| {
            item.modified
                .map(|time| self.lang.age(time.elapsed().unwrap_or_default().as_secs()))
        });
        let highlighted = search_result
            && self
                .sidebar
                .search_target
                .as_ref()
                .is_some_and(|target| target.matches(&item.target));
        let remote_draft =
            matches!(&item.target, Target::Saved(root, id) if self.sidebar.remote_draft(root, id));
        let right = item.clone();
        let more = item.clone();
        t.control(("session", index))
            .group("session-row")
            .debug_selector(move || format!("session-row-{index}"))
            .aria_label(if let Some(key) = status {
                format!("{} · {}", item.title, self.t(key)).into()
            } else {
                item.title.clone()
            })
            .tooltip(ui::hint(t, item.title.clone()))
            .aria_selected(selected || highlighted)
            .when(highlighted, |b| b.bg(rgb(t.selected)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.show_menu(e.position, menu::Subject::Session(right.clone()));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .justify_start()
            .pl(px(33.))
            .pr_1()
            .gap_1()
            .text_color(rgb(if selected { t.ink } else { t.muted }))
            .when(selected, |b| b.bg(rgb(t.selected)))
            .children(match row {
                SessionRow::Tree { last } => Some(session_branch(t, selected, last)),
                SessionRow::Search => None,
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(item.title.clone()),
            )
            .when(item.pinned, |row| {
                row.child(div().text_color(rgb(t.accent)).child(Icon::Pin.draw(14.)))
            })
            .when(matches!(status, Some(Key::Running)), |b| {
                b.child(self.answer_dots())
            })
            .when(unread, |b| {
                b.child(
                    div()
                        .flex_shrink_0()
                        .size(px(6.))
                        .rounded_full()
                        .bg(rgb(color)),
                )
            })
            .when_some(
                caption.filter(|_| !matches!(status, Some(Key::Running))),
                |b, text| {
                    b.child(
                        t.muted(text)
                            .flex_shrink_0()
                            .when(status.is_some(), |b| b.text_color(rgb(color)))
                            .when(status.is_none(), |b| {
                                b.invisible().group_hover("session-row", |b| b.visible())
                            }),
                    )
                },
            )
            .child(
                t.icon_button("session-actions", self.t(Key::ChatActions), "⋯")
                    .when(remote_draft, |b| b.hidden())
                    .w(px(24.))
                    .h(px(24.))
                    .when(!selected && !highlighted, |b| {
                        b.invisible().group_hover("session-row", |b| b.visible())
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.show_menu(w.mouse_position(), menu::Subject::Session(more.clone()));
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .on_click(cx.listener(move |s, _, _, cx| s.select_session(item.target.clone(), cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::visible_sessions;
    use crate::desktop::sidebar::SESSION_PAGE;

    #[test]
    fn recent_sessions_reserve_space_for_active_chats_in_sorted_order() {
        let sessions: Vec<_> = (0..14).collect();
        let shown = |limit, from| {
            visible_sessions(&sessions, limit, |i| *i >= from)
                .map(|(_, item)| *item)
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(SESSION_PAGE, 14), [0, 1, 2, 3, 4, 5]);
        assert_eq!(shown(SESSION_PAGE, 12), [0, 1, 2, 3, 12, 13]);
        assert_eq!(shown(SESSION_PAGE, 7), [7, 8, 9, 10, 11, 12, 13]);
        assert_eq!(shown(12, 12), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13]);
        assert_eq!(shown(18, 7), sessions);
    }
}
