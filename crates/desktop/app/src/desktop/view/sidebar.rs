use super::*;

use super::super::{
    sessions::{Group, Item, Target},
    sidebar::SearchTarget,
};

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
const INSET: f32 = 16.;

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
        let content = if self.sidebar.filtering {
            self.sidebar(w, cx).into_any_element()
        } else {
            self.regions
                .sidebar
                .element(self, w, cx, div().w(full).flex_shrink_0())
        };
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
        if let Some(id) = self.active {
            let root = self.chats[&id].root.clone();
            side = side.child(
                t.nav("new-current", Icon::New, self.t(Key::New))
                    .child(t.shortcut(if cfg!(target_os = "macos") {
                        "⌘ N"
                    } else {
                        "Ctrl N"
                    }))
                    .on_click(cx.listener(move |s, _, _, cx| s.open(root.clone(), None, cx))),
            );
        }
        side = side
            .when(!self.sidebar.filtering, |side| {
                side.child(
                    t.nav("filter-projects", Icon::Search, self.t(Key::SearchLabel))
                        .tooltip(ui::hint(t, self.t(Key::Search)))
                        .text_color(rgb(t.muted))
                        .child(t.shortcut(if cfg!(target_os = "macos") {
                            "⌘ F"
                        } else {
                            "Ctrl F"
                        }))
                        .on_click(cx.listener(|s, _, w, cx| s.show_search(w, cx))),
                )
            })
            .when(self.sidebar.filtering, |b| {
                b.child(
                    bar()
                        .h(px(ui::CONTROL))
                        .px_2()
                        .rounded(px(ui::RADIUS))
                        .bg(rgb(t.page))
                        .border_1()
                        .border_color(rgb(if self.sidebar.search.read(cx).focus.is_focused(w) {
                            t.focus
                        } else {
                            t.line
                        }))
                        .child(Icon::Search.draw(15.))
                        .child(div().flex_1().min_w_0().child(self.sidebar.search.clone()))
                        .child(
                            t.icon_button(
                                "close-filter",
                                self.t(Key::Dismiss),
                                Icon::Close.draw(14.),
                            )
                            .w(px(24.))
                            .h(px(28.))
                            .on_click(cx.listener(|s, _, w, cx| s.dismiss_search(w, cx))),
                        ),
                )
            })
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
                        t.icon_button("add-project", self.t(Key::Open), Icon::FolderAdd.draw(17.))
                            .w(px(29.))
                            .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
                    ),
            )
            .child(self.project_tree(cx));
        side.child(
            self.utility_buttons(cx)
                .pt_2()
                .border_t_1()
                .border_color(rgb(t.line)),
        )
    }

    fn new_project_chat(&self, root: PathBuf, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.sidebar_theme();
        let highlighted = matches!(&self.sidebar.search_target,
            Some(SearchTarget::NewChat(path)) if path == &root);
        t.nav("empty-new", Icon::New, self.t(Key::New))
            .aria_selected(highlighted)
            .when(highlighted, |b| {
                b.bg(rgb(t.selected)).border_1().border_color(rgb(t.accent))
            })
            .text_color(rgb(t.muted))
            .on_click(cx.listener(move |s, _, _, cx| s.open(root.clone(), None, cx)))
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
        let current = self.active.is_some_and(|j| self.chats[&j].root == path);
        column().id(("project", i)).flex_shrink_0().child(
            bar()
                .gap_0()
                .h(px(ui::CONTROL))
                .rounded(px(ui::RADIUS))
                .hover(move |b| b.bg(rgb(t.hover)))
                .child(
                    bar()
                        .id("toggle")
                        .role(Role::Button)
                        .aria_label(group.name.clone())
                        .tooltip(ui::hint(t, group.root.display().to_string()))
                        .aria_expanded(group.expanded)
                        .flex_1()
                        .flex_shrink(1.)
                        .min_w_0()
                        .h_full()
                        .px_2()
                        .gap_2()
                        .cursor_pointer()
                        .text_size(px(ui::LABEL))
                        .when(current, |b| b.font_weight(FontWeight::MEDIUM))
                        .child(icon.draw(17.).text_color(rgb(if current {
                            t.accent
                        } else {
                            t.muted
                        })))
                        .child(div().flex_1().truncate().child(group.name.clone()))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let searching = !s.sidebar.search.read(cx).text.trim().is_empty();
                            s.dismiss_search(w, cx);
                            if s.sidebar.toggle_folder(&toggle, searching) {
                                s.load_history(vec![toggle.clone()], cx);
                            }
                            cx.notify()
                        })),
                )
                .child(
                    t.icon_button("project-actions", self.t(Key::ProjectActions), "⋯")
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
                        Icon::Plus.draw(16.).text_color(rgb(if current {
                            t.accent
                        } else {
                            t.muted
                        })),
                    )
                    .w(px(28.))
                    .h(px(28.))
                    .on_click(cx.listener(move |s, _, _, cx| s.open(path.clone(), None, cx))),
                ),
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
            self.project_folder(i, group, cx)
        } else if let Some(item) = group.chats.get(row - start - 1) {
            self.session_row(row, item.clone(), cx)
        } else {
            self.new_project_chat(group.root.clone(), cx)
        }
    }

    fn search_results(&self, groups: &[Group], cx: &Context<Self>) -> impl IntoElement + use<> {
        let count = groups.iter().map(|group| 1 + group.result_count()).sum();
        uniform_list(
            "project-results",
            count,
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let groups = s.groups(cx);
                let mut rows = Vec::with_capacity(range.len());
                let mut start = 0;
                for (i, group) in groups.iter().enumerate() {
                    if start >= range.end {
                        break;
                    }
                    let end = start + 1 + group.result_count();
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
        let groups = self.groups(cx);
        if !groups.is_empty() && !self.sidebar.search.read(cx).text.trim().is_empty() {
            return self.search_results(groups, cx).into_any_element();
        }
        let t = self.sidebar_theme();
        let mut tree = column()
            .id("project-tree")
            .track_scroll(&self.sidebar.tree_scroll)
            .flex_1()
            .overflow_y_scroll()
            .gap(px(2.));
        if groups.is_empty() && self.sidebar.filtering {
            tree = tree.child(t.muted(self.t(Key::NoMatch)).p_2());
        }

        for (i, group) in groups.iter().enumerate() {
            let mut folder = self.project_folder(i, group, cx);
            if !group.expanded {
                tree = tree.child(folder);
                continue;
            }
            if group.chats.is_empty() {
                folder = folder.child(self.new_project_chat(group.root.clone(), cx));
            }
            let limit = self.sidebar.session_limit(&group.root);
            let mut shown = 0;
            for (j, item) in visible_sessions(&group.chats, limit, |item| {
                matches!(item.target, Target::Live(id) if self.active == Some(id))
                    || self.sidebar.status(&item.target, &self.chats).is_some()
                    || self.sidebar.unread(&item.target, &self.chats)
            }) {
                folder = folder.child(self.session_row(j, item.clone(), cx));
                shown += 1;
            }
            if shown < group.chats.len() {
                let root = group.root.clone();
                folder = folder.child(
                    t.control("more-sessions")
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
            tree = tree.child(folder.pb_2());
        }
        tree.into_any_element()
    }

    fn session_row(
        &self,
        index: usize,
        item: std::rc::Rc<Item>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.sidebar_theme();
        let selected = matches!(item.target, Target::Live(id) if self.active == Some(id) && !self.in_settings());
        let status = self.sidebar.status(&item.target, &self.chats).or_else(|| {
            self.sidebar
                .unread(&item.target, &self.chats)
                .then_some(Key::Unread)
        });
        let unread = matches!(status, Some(Key::Unread));
        let caption = status.map(|key| self.t(key).to_owned()).or_else(|| {
            item.modified
                .map(|time| self.lang.age(time.elapsed().unwrap_or_default().as_secs()))
        });
        let highlighted = self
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
            .aria_label(if unread {
                format!("{} · {}", item.title, self.t(Key::Unread)).into()
            } else {
                item.title.clone()
            })
            .tooltip(ui::hint(t, item.title.clone()))
            .aria_selected(selected || highlighted)
            .when(highlighted, |b| {
                b.border_1().border_color(rgb(t.accent)).bg(rgb(t.selected))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.show_menu(e.position, menu::Subject::Session(right.clone()));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .justify_start()
            .pl_4()
            .pr_1()
            .gap_1()
            .text_color(rgb(if selected { t.ink } else { t.muted }))
            .when(selected, |b| b.bg(rgb(t.selected)))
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
                        .bg(rgb(t.good)),
                )
            })
            .when_some(
                caption.filter(|_| !matches!(status, Some(Key::Running))),
                |b, text| {
                    b.child(
                        t.muted(text)
                            .flex_shrink_0()
                            .when(status.is_some(), |b| b.text_color(rgb(t.accent)))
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
