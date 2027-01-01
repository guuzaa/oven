use super::*;
use indexmap::IndexMap;
use std::collections::HashMap;

use super::super::{
    sessions::{Group, Item, Target},
    sidebar::{SEARCH_SCOPES, SearchTarget},
};

#[derive(Clone, Copy)]
pub(super) enum SessionRow {
    Search,
    Tree { last: bool, sides: usize },
    Side { last: bool, last_parent: bool },
}

impl SessionRow {
    pub(super) fn trunk(self, t: Theme) -> Option<Div> {
        matches!(
            self,
            Self::Tree { last: false, .. }
                | Self::Side {
                    last_parent: false,
                    ..
                }
        )
        .then(|| tree_guide(t, false, false, None, "").left(px(16.)))
    }
}

fn status_badge(t: Theme, status: Key, label: &'static str) -> Stateful<Div> {
    let color = match status {
        Key::Waiting => t.update_dot(),
        Key::Watching => t.muted,
        Key::Failed => t.bad,
        _ => t.good,
    };
    let badge = bar()
        .id("session-status")
        .text_color(rgb(color))
        .tooltip(ui::hint(t, label));
    match status {
        Key::Watching => badge
            .child(Icon::Clock.draw(15.))
            .debug_selector(|| "status-watching".into()),
        Key::Waiting => badge
            .child(Icon::Ask.draw(16.))
            .debug_selector(|| "status-waiting".into()),
        Key::Unread => badge
            .child(Icon::Check.draw(15.))
            .debug_selector(|| "status-unread".into()),
        _ => badge
            .child(t.muted(label).text_color(rgb(color)))
            .debug_selector(|| "status-failed".into()),
    }
}

fn session_branch(t: Theme, selected: bool, last: bool, nested: bool) -> Div {
    // Align the 1px trunk with the folder icon centered at 16.5px.
    tree_guide(
        t,
        selected,
        last,
        Some(relative(0.5).into()),
        if nested {
            "side-tree-end"
        } else {
            "session-tree-end"
        },
    )
    .left(px(if nested { 41. } else { 16. }))
}

fn visible_sessions<T>(
    items: impl Iterator<Item = T> + Clone,
    limit: usize,
    active: impl Fn(&T) -> bool,
) -> impl Iterator<Item = T> {
    let mut remaining = limit.saturating_sub(items.clone().filter(&active).count());
    items.filter(move |item| {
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

    pub(super) fn sidebar_button(
        &self,
        w: &Window,
        visible: Pixels,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let open = self.sidebar.open && !self.compact_agents(w);
        let (icon, label) = if open {
            (Icon::SidebarOpen, Key::HideSidebar)
        } else {
            (Icon::Sidebar, Key::ShowSidebar)
        };
        t.panel_toggle("toggle-sidebar", self.t(label), icon, open)
            .on_click(cx.listener(|s, _, w, cx| s.toggle_sidebar(w, cx)))
            .when(!cfg!(windows), |b| {
                b.absolute()
                    .left(toggle_left(w, visible))
                    .top(px((ui::HEADER - ui::CONTROL) / 2.))
            })
            .when(cfg!(windows), |b| b.mx_1().h(px(28.)))
            .w(px(TOGGLE_WIDTH))
            .occlude()
    }

    pub(super) fn sidebar_frame(&self, w: &Window, visible: Pixels, cx: &Context<Self>) -> Div {
        let full = self.sidebar_width(w);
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
        if self.in_settings() {
            return self.settings_navigation(w, cx);
        }
        let t = self.sidebar_theme();
        let mut side = ui::sidebar(self.sidebar_width(w))
            .when(cfg!(windows), |side| side.pt_2())
            .children((!cfg!(windows)).then(|| {
                bar()
                    .h(px(ui::HEADER))
                    .on_mouse_down(MouseButton::Left, ui::drag_titlebar)
            }));
        let count: usize = self
            .sidebar
            .attention(&self.sessions, self.lang)
            .iter()
            .map(|g| g.sessions.len())
            .sum();
        let shortcuts = column()
            .flex_shrink_0()
            .child(
                t.nav("new-chat", Icon::Plus, self.t(Key::New))
                    .h(px(32.))
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(session) = s.active_session() {
                            s.open(session.root.clone(), None, cx);
                        } else {
                            s.choose(cx);
                        }
                    })),
            )
            .child(
                t.nav("schedules", Icon::Clock, self.t(Key::Schedules))
                    .debug_selector(|| "schedules-nav".into())
                    .h(px(32.))
                    .on_click(cx.listener(|s, _, _, cx| s.show_schedules(cx))),
            )
            .when(count > 0, |nav| {
                let label = self.t(Key::Attention);
                nav.child(
                    t.nav("attention", Icon::ListTodo, label)
                        .debug_selector(|| "attention-nav".into())
                        .aria_label(format!("{label} · {count}"))
                        .h(px(32.))
                        .child(
                            t.muted(count.to_string())
                                .text_color(rgb(t.ink))
                                .bg(rgb(t.selected))
                                .rounded_full()
                                .px_2()
                                .flex_shrink_0(),
                        )
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.show_search(w, cx);
                            s.set_search_scope(Key::Attention, cx);
                        })),
                )
            })
            .child(
                t.nav("skills", Icon::Skill, self.t(Key::Skills))
                    .debug_selector(|| "skills-nav".into())
                    .aria_selected(self.skills.is_some())
                    .when(self.skills.is_some(), |b| b.bg(rgb(t.selected)))
                    .h(px(32.))
                    .on_click(cx.listener(|s, _, _, cx| s.show_skills(cx))),
            );
        side = side
            .child(shortcuts.mb_2())
            .child(
                bar()
                    .pl_2()
                    .gap_1()
                    .child(
                        div()
                            .text_color(rgb(t.muted))
                            .flex_1()
                            .text_size(px(ui::LABEL))
                            .debug_selector(|| "workspaces-title".into())
                            .child(self.t(Key::Workspaces)),
                    )
                    .child(
                        t.icon_button(
                            "filter-workspaces",
                            self.t(Key::Search),
                            Icon::Search.draw(16.),
                        )
                        .debug_selector(|| "search-button".into())
                        .w(px(29.))
                        .on_click(cx.listener(|s, _, w, cx| s.show_search(w, cx))),
                    )
                    .child(
                        t.icon_button(
                            "add-workspace",
                            self.t(Key::Open),
                            Icon::FolderAdd.draw(17.),
                        )
                        .w(px(29.))
                        .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
                    ),
            )
            .child(self.workspace_tree(cx));
        side.child(self.utility_buttons(cx))
    }

    fn workspace_folder(&self, i: usize, group: &Group, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.sidebar_theme();
        let status = if group.expanded {
            None
        } else {
            self.sidebar.workspace_status(&group.root, &self.sessions)
        };
        let path = group.root.clone();
        let toggle = path.clone();
        let delete = path.clone();
        let hover = hover::HoverGroup::default();
        let toggle = HoverToggle {
            button: bar()
                .id("toggle")
                .aria_label(status.map_or_else(
                    || group.name.clone(),
                    |key| format!("{} · {}", group.name, self.t(key)).into(),
                ))
                .flex_1()
                .flex_shrink(1.)
                .min_w_0()
                .h_full()
                .px_2()
                .on_click(cx.listener(move |s, _, _, cx| {
                    if s.sidebar.toggle_folder(&toggle) {
                        s.load_history(vec![toggle.clone()], cx);
                    }
                    cx.notify()
                })),
            title: t.row_label(group.name.clone()).flex_1().into_any_element(),
            icon: ToggleIcon::Workspace(oven_host::display_path(&group.root)),
            expanded: group.expanded,
            theme: t,
        };
        let actions = bar()
            .gap_0()
            .child(
                t.icon_button("workspace-actions", self.t(Key::WorkspaceActions), "⋯")
                    .size(px(28.))
                    .text_color(rgb(t.muted))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.show_menu(w.mouse_position(), menu::Subject::Workspace(delete.clone()));
                        cx.notify();
                    })),
            )
            .child(
                t.icon_button(
                    "new-session",
                    self.t(Key::New),
                    Icon::Plus.tinted(16., t.muted),
                )
                .size(px(28.))
                .on_click(cx.listener(move |s, _, _, cx| s.open(path.clone(), None, cx))),
            );
        let row = bar()
            .id("workspace-header")
            .debug_selector(move || format!("workspace-row-{i}"))
            .gap_0()
            .h(px(32.))
            .rounded(px(ui::RADIUS))
            .hover(move |b| b.bg(rgb(t.hover).opacity(0.45)))
            .child(toggle)
            .when_some(status, |row, key| {
                let badge = bar().debug_selector(move || format!("workspace-status-{i}"));
                row.child(if key == Key::Running {
                    badge.child(self.answer_spinner())
                } else {
                    badge.child(status_badge(t, key, self.t(key)))
                })
            })
            .child(hover.controls(actions));
        column()
            .id(("workspace", i))
            .flex_shrink_0()
            .child(hover.row(row))
    }

    pub(super) fn search_overlay(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let actions = self.search_actions(cx);
        let field = self.sidebar.search.read(cx);
        let has_query = !field.text.trim().is_empty();
        let groups = self.sidebar.results(&self.sessions, self.lang, cx);
        let header = bar()
            .h(px(50.))
            .px_4()
            .gap_3()
            .border_b_1()
            .border_color(rgb(t.line))
            .child(Icon::Search.tinted(17., t.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(self.sidebar.search.clone()),
            )
            .when(!field.text.is_empty(), |b| {
                b.child(
                    self.button("search-clear", Key::ClearSearch, false)
                        .text_color(rgb(t.muted))
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.sidebar.search.update(cx, Field::clear);
                            s.sidebar.search.read(cx).focus.clone().focus(w, cx);
                        })),
                )
            })
            .child(
                self.icon_button("close-filter", Key::Dismiss, Icon::Close.draw(15.))
                    .w(px(26.))
                    .on_click(cx.listener(|s, _, w, cx| s.dismiss_search(w, cx))),
            );
        let mut body = column().flex_1().p_1().overflow_hidden();
        if !actions.is_empty() {
            body = body.child(t.muted(self.t(Key::QuickActions)).px_2().py_1());
            for (i, key) in actions.iter().copied().enumerate() {
                let (icon, action) = if key == Key::New {
                    (Icon::Plus, Shortcut::New)
                } else {
                    (Icon::FolderAdd, Shortcut::Open)
                };
                let shortcut = bindings::current(cx).primary(action);
                let selected = self.sidebar.search_target == Some(SearchTarget::Action(key));
                body = body.child(
                    t.control(("quick-action", i))
                        .px_2()
                        .aria_label(self.t(key))
                        .aria_selected(selected)
                        .border_1()
                        .border_color(transparent_black())
                        .when(selected, |b| t.focused_row(b))
                        .child(icon.draw(16.))
                        .child(div().flex_1().child(self.t(key)))
                        .when(!shortcut.is_empty(), |row| row.child(t.shortcut(shortcut)))
                        .on_click(cx.listener(move |s, _, w, cx| s.run_search_action(key, w, cx))),
                );
            }
        }
        if self.sidebar.loading_history && self.sidebar.scope != Key::QuickActions {
            body = body.child(t.empty_state(
                Icon::Clock.tinted(22., t.muted),
                self.t(Key::LoadingSession),
            ));
        } else if !groups.is_empty() {
            body = body.child(self.search_results(groups, cx));
        } else if actions.is_empty() {
            let empty = match (has_query, self.sidebar.scope) {
                (false, Key::Attention) => Key::NoAttention,
                (false, Key::MenuSession) => Key::SearchEmpty,
                _ => Key::NoMatch,
            };
            body = body.child(
                column()
                    .debug_selector(|| "search-empty".into())
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(Icon::Search.tinted(24., t.muted))
                    .child(div().font_weight(FontWeight::MEDIUM).child(self.t(empty)))
                    .when(has_query, |b| {
                        b.child(t.muted(self.t(Key::SearchNoResultsHint)))
                    }),
            );
        }
        let mut scopes = t.segmented();
        for (i, key) in SEARCH_SCOPES.into_iter().enumerate() {
            let selected = self.sidebar.scope == key;
            scopes = scopes.child(
                t.segment(("search-scope", i), self.t(key), selected)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.set_search_scope(key, cx);
                        s.sidebar.search.read(cx).focus.clone().focus(w, cx);
                        cx.notify();
                    })),
            );
        }
        ui::overlay()
            .child(
                ui::modal_backdrop()
                    .id("search-backdrop")
                    .on_click(cx.listener(|s, _, w, cx| s.dismiss_search(w, cx))),
            )
            .child(
                ui::named(t.modal_surface(), "search-dialog")
                    .size_full()
                    .max_w(px(680.))
                    .max_h(px(446.))
                    .overflow_hidden()
                    .child(header)
                    .child(body)
                    .child(
                        bar()
                            .border_t_1()
                            .border_color(rgb(t.line))
                            .p_1()
                            .pr_3()
                            .justify_between()
                            .child(scopes)
                            .child(t.muted(self.t(Key::SearchKeys)).truncate().min_w_0()),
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
    ) -> AnyElement {
        if row == start {
            let t = self.theme;
            let path = group.root.clone();
            if group.sessions.is_empty() {
                let selected =
                    self.sidebar.search_target == Some(SearchTarget::NewSession(path.clone()));
                return t
                    .control(("search-workspace", i))
                    .aria_label(format!("{} · {}", self.t(Key::New), group.name))
                    .aria_selected(selected)
                    .px_2()
                    .border_1()
                    .border_color(transparent_black())
                    .when(selected, |b| t.focused_row(b))
                    .child(Icon::Folder.draw(15.))
                    .child(t.row_label(group.name.clone()).flex_1())
                    .child(self.t(Key::New))
                    .child(Icon::Forward.tinted(14., t.muted))
                    .on_click(cx.listener(move |s, _, _, cx| s.open(path.clone(), None, cx)))
                    .into_any_element();
            }
            bar()
                .id(("search-workspace", i))
                .h(px(ui::CONTROL))
                .px_2()
                .text_size(px(ui::LABEL))
                .text_color(rgb(t.muted))
                .child(Icon::Folder.draw(15.))
                .child(t.row_label(group.name.clone()).flex_1())
                .children((self.sidebar.scope == Key::NoteAll).then(|| {
                    self.button("search-new-session", Key::New, false)
                        .on_click(cx.listener(move |s, _, _, cx| s.open(path.clone(), None, cx)))
                }))
                .into_any_element()
        } else {
            self.session_row(
                row,
                group.sessions[row - start - 1].clone(),
                SessionRow::Search,
                cx,
            )
        }
    }

    fn search_results(&self, groups: &[Group], cx: &Context<Self>) -> impl IntoElement + use<> {
        let count = groups.iter().map(Group::row_count).sum();
        uniform_list(
            "workspace-results",
            count,
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let groups = s.sidebar.results(&s.sessions, s.lang, cx);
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
        .scrollable_with(&self.sidebar.result_scroll)
        .flex_1()
        .w_full()
    }

    fn session_tree(&self, group: &Group) -> IndexMap<usize, Vec<usize>> {
        let indices: HashMap<_, _> = group
            .sessions
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                item.target
                    .saved_id(|id| self.sessions[&id].saved_id())
                    .map(|key| (key, i))
            })
            .collect();
        let mut tree_rows = IndexMap::<usize, Vec<usize>>::new();
        for (j, item) in group.sessions.iter().enumerate() {
            if let Some(parent) = self
                .sidebar
                .parent(&item.target, &self.sessions)
                .and_then(|key| indices.get(key))
            {
                tree_rows.entry(*parent).or_default().push(j);
            } else {
                tree_rows.entry(j).or_default();
            }
        }
        tree_rows
    }

    fn workspace_tree(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.sidebar_theme();
        let groups = self.groups(cx);
        let mut tree = column()
            .id("workspace-tree")
            .scrollable_with(&self.sidebar.tree_scroll)
            .flex_1()
            .gap(px(2.));

        for (i, group) in groups.iter().enumerate() {
            let mut folder = self.workspace_folder(i, group, cx);
            if !group.expanded {
                tree = tree.child(folder);
                continue;
            }
            let tree_rows = self.session_tree(group);
            let active = |index: &usize| {
                let target = &group.sessions[*index].target;
                matches!(target, Target::Live(id) if self.active == Some(*id))
                    || self
                        .sidebar
                        .session_status(target, &self.sessions)
                        .is_some()
            };
            let limit = self.sidebar.session_limit(&group.root);
            let mut rows = visible_sessions(tree_rows.iter(), limit, |(index, sides)| {
                active(index) || sides.iter().any(active)
            })
            .peekable();
            let mut shown = 0;
            while let Some((&j, children)) = rows.next() {
                shown += 1;
                let last = rows.peek().is_none();
                let item = &group.sessions[j];
                let row = SessionRow::Tree {
                    last,
                    sides: children.len(),
                };
                folder = folder.child(self.session_row(j, item.clone(), row, cx));
                if item
                    .target
                    .saved_id(|id| self.sessions[&id].saved_id())
                    .is_some_and(|key| self.sidebar.sides_folded(key))
                {
                    continue;
                }
                for (i, &child) in children.iter().enumerate() {
                    let row = SessionRow::Side {
                        last: i + 1 == children.len(),
                        last_parent: last,
                    };
                    folder = folder.child(self.session_row(
                        child,
                        group.sessions[child].clone(),
                        row,
                        cx,
                    ));
                }
            }
            if shown < tree_rows.len() {
                let root = group.root.clone();
                folder = folder.child(
                    t.control("more-sessions")
                        .justify_start()
                        .px_2()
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

    fn side_toggle(
        &self,
        index: usize,
        item: &Item,
        row: SessionRow,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let SessionRow::Tree {
            sides: count @ 1.., ..
        } = row
        else {
            return None;
        };
        let parent = item
            .target
            .saved_id(|id| self.sessions[&id].saved_id())?
            .to_owned();
        let t = self.sidebar_theme();
        let expanded = !self.sidebar.sides_folded(&parent);
        let action = self.lang.choose(expanded, Key::Collapse, Key::Expand);
        Some(
            t.icon_button(
                "toggle-side-chats",
                format!("{action} · {} ({count})", self.t(Key::SideChat)),
                branch_arrow(t.muted, 14., expanded),
            )
            .h(px(18.))
            .when(expanded, |button| button.w(px(18.)))
            .when(!expanded, |button| {
                button.gap_1().child(
                    t.muted(count.to_string())
                        .debug_selector(move || format!("side-chat-count-{index}")),
                )
            })
            .aria_expanded(expanded)
            .debug_selector(move || format!("toggle-side-chats-{index}"))
            .on_click(cx.listener(move |s, _, _, cx| {
                s.sidebar.toggle_sides(&parent);
                cx.stop_propagation();
                cx.notify();
            })),
        )
    }

    fn session_row(
        &self,
        index: usize,
        item: std::rc::Rc<Item>,
        row: SessionRow,
        cx: &Context<Self>,
    ) -> AnyElement {
        let search_result = matches!(row, SessionRow::Search);
        let nested = matches!(row, SessionRow::Side { .. });
        let t = if search_result {
            self.theme
        } else {
            self.sidebar_theme()
        };
        let selected = !search_result
            && self.showing_workspace()
            && matches!(item.target, Target::Live(id) if self.active == Some(id));
        let status = self.sidebar.session_status(&item.target, &self.sessions);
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
        let hover = hover::HoverGroup::default();
        let row = t
            .control(("session", index))
            .debug_selector(move || format!("session-row-{index}"))
            .aria_label(if let Some(key) = status {
                format!("{} · {}", item.title, self.t(key)).into()
            } else {
                item.title.clone()
            })
            .aria_selected(selected || highlighted)
            .when(search_result, |b| {
                b.border_1().border_color(transparent_black())
            })
            .when(highlighted, |b| t.focused_row(b))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.show_menu(e.position, menu::Subject::Session(right.clone()));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .justify_start()
            .relative()
            .h(px(32.))
            .pl(px(if nested { 56. } else { 32. }))
            .pr_1()
            .gap_1()
            .text_color(rgb(if selected || highlighted {
                t.ink
            } else {
                t.muted
            }))
            .when(selected, |b| b.bg(rgb(t.selected)))
            .children(match row {
                SessionRow::Tree { last, .. } | SessionRow::Side { last, .. } => Some(
                    session_branch(t, selected, last, nested)
                        .debug_selector(move || format!("session-branch-{index}")),
                ),
                SessionRow::Search => None,
            })
            .when(nested, |b| {
                b.children(
                    row.trunk(t)
                        .map(|line| line.debug_selector(move || format!("session-trunk-{index}"))),
                )
                .child(
                    Icon::Chat
                        .draw(14.)
                        .debug_selector(move || format!("side-chat-row-{index}")),
                )
            })
            .children(self.side_toggle(index, &item, row, cx))
            .child(t.row_label(item.title.clone()).flex_1())
            .children(
                item.pinned
                    .then(|| div().text_color(rgb(t.accent)).child(Icon::Pin.draw(14.))),
            )
            .children((matches!(status, Some(Key::Running))).then(|| self.answer_spinner()))
            .when_some(status.filter(|key| *key != Key::Running), |b, key| {
                let badge = status_badge(t, key, self.t(key));
                if search_result && key == Key::Waiting {
                    b.child(badge.gap_1().child(t.muted(self.t(key))))
                } else {
                    b.child(badge)
                }
            })
            .when(!remote_draft, |b| {
                let actions = t
                    .icon_button("session-actions", self.t(Key::SessionActions), "⋯")
                    .size(px(24.))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.show_menu(w.mouse_position(), menu::Subject::Session(more.clone()));
                        cx.stop_propagation();
                        cx.notify();
                    }));
                if search_result {
                    return b
                        .children(item.modified.filter(|_| status.is_none()).map(|time| {
                            t.muted(self.lang.age(time.elapsed().unwrap_or_default().as_secs()))
                                .flex_shrink_0()
                        }))
                        .child(actions);
                }
                if status.is_some() || item.pinned {
                    return b.child(hover.controls(bar().child(actions)));
                }
                let overlay = bar()
                    .absolute()
                    .right_1()
                    .h_full()
                    .gap_1()
                    .px_1()
                    .rounded(px(ui::RADIUS))
                    .bg(rgb(if selected { t.selected } else { t.hover }))
                    .children(item.modified.map(|time| {
                        t.muted(self.lang.age(time.elapsed().unwrap_or_default().as_secs()))
                    }))
                    .child(actions);
                b.child(hover.controls(overlay))
            })
            .on_click(cx.listener(move |s, _, _, cx| s.select_session(item.target.clone(), cx)));
        hover.row(row).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::visible_sessions;
    use crate::desktop::sidebar::SESSION_PAGE;

    #[test]
    fn recent_sessions_reserve_space_for_active_sessions_in_sorted_order() {
        let sessions: Vec<_> = (0..14).collect();
        let shown = |limit, from| {
            visible_sessions(sessions.iter().copied(), limit, |i| *i >= from).collect::<Vec<_>>()
        };
        assert_eq!(shown(SESSION_PAGE, 14), [0, 1, 2, 3, 4, 5]);
        assert_eq!(shown(SESSION_PAGE, 12), [0, 1, 2, 3, 12, 13]);
        assert_eq!(shown(SESSION_PAGE, 7), [7, 8, 9, 10, 11, 12, 13]);
        assert_eq!(shown(12, 12), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13]);
        assert_eq!(shown(18, 7), sessions);
    }
}
