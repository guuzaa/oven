use super::*;

use super::super::sessions::{Item, SessionMenu, Target};

const SESSION_PAGE: usize = 6;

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
                        .bg(rgb(t.selected))
                        .text_color(rgb(t.accent))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::FolderOpen.draw(34.).text_color(rgb(t.accent))),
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
    pub(super) fn sidebar(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut side = column()
            .w((w.viewport_size().width * 0.24).clamp(px(224.), px(288.)))
            .border_r_1()
            .border_color(rgb(t.line))
            .flex_shrink_0()
            .px_3()
            .pb_3()
            .gap_2()
            .child(
                bar()
                    .h(px(60.))
                    .px_2()
                    .text_color(rgb(t.ink))
                    .child(Icon::Oven.draw(28.).text_color(rgb(t.accent)))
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
                                .aria_label(self.t(Key::HideSidebar))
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
            .when(!self.filtering, |side| {
                side.child(
                    t.nav("filter-projects", Icon::Search, self.t(Key::Search))
                        .bg(rgb(t.page))
                        .border_1()
                        .border_color(rgb(t.line))
                        .text_color(rgb(t.muted))
                        .child(t.shortcut(if cfg!(target_os = "macos") {
                            "⌘ F"
                        } else {
                            "Ctrl F"
                        }))
                        .on_click(cx.listener(|s, _, w, cx| s.show_search(w, cx))),
                )
            })
            .when(self.filtering, |b| {
                b.child(
                    bar()
                        .h(px(34.))
                        .px_2()
                        .rounded_lg()
                        .bg(rgb(t.page))
                        .border_1()
                        .border_color(rgb(if self.search.read(cx).focus.is_focused(w) {
                            t.accent
                        } else {
                            t.line
                        }))
                        .child(Icon::Search.draw(15.))
                        .child(div().flex_1().min_w_0().child(self.search.clone()))
                        .child(
                            t.control("close-filter")
                                .aria_label(self.t(Key::Dismiss))
                                .w(px(24.))
                                .h(px(28.))
                                .child(Icon::Close.draw(14.))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.clear_search(cx);
                                    s.refocus = true;
                                    cx.notify()
                                })),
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
                            .text_size(px(13.))
                            .child(self.t(Key::Projects)),
                    )
                    .child(
                        t.control("add-project")
                            .aria_label(self.t(Key::Open))
                            .w(px(29.))
                            .child(Icon::FolderAdd.draw(17.))
                            .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
                    ),
            )
            .child(self.project_tree(cx));
        side.child(
            column()
                .pt_2()
                .border_t_1()
                .border_color(rgb(t.line))
                .when_some(self.active, |footer, id| {
                    let selected = !self.preferences.open && self.chats[&id].panel == Panel::Memory;
                    footer.child(
                        t.nav("project-memory", Icon::Book, self.t(Key::Memory))
                            .when(selected, |b| {
                                b.bg(rgb(t.selected)).text_color(rgb(t.accent))
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if s.active == Some(id) {
                                    s.open_notes(cx);
                                }
                            })),
                    )
                })
                .child(
                    t.nav("preferences", Icon::Settings, self.t(Key::Preferences))
                        .when(self.in_settings(), |b| {
                            b.bg(rgb(t.selected)).text_color(rgb(t.accent))
                        })
                        .child(t.shortcut(if cfg!(target_os = "macos") {
                            "⌘ ,"
                        } else {
                            "Ctrl ,"
                        }))
                        .on_click(cx.listener(|s, _, _, cx| s.show_settings(cx))),
                ),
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
            let delete = path.clone();
            let icon = if group.expanded {
                Icon::FolderOpen
            } else {
                Icon::Folder
            };
            let current = self.active.is_some_and(|j| self.chats[&j].root == path);
            let mut folder = column().id(("project", i)).flex_shrink_0().child(
                bar()
                    .gap_0()
                    .h(px(34.))
                    .rounded(px(8.))
                    .hover(move |b| b.bg(rgb(t.hover)))
                    .child(
                        bar()
                            .id("toggle")
                            .role(Role::Button)
                            .aria_label(group.name.clone())
                            .aria_expanded(group.expanded)
                            .flex_1()
                            .flex_shrink(1.)
                            .min_w_0()
                            .h_full()
                            .px_2()
                            .gap_2()
                            .cursor_pointer()
                            .text_size(px(14.))
                            .when(current, |b| b.font_weight(FontWeight::SEMIBOLD))
                            .child(icon.draw(17.).text_color(rgb(if current {
                                t.accent
                            } else {
                                t.muted
                            })))
                            .child(div().flex_1().truncate().child(group.name.clone()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                let searching = !s.search.read(cx).text.trim().is_empty();
                                s.groups.take();
                                s.clear_search(cx);
                                if searching || !s.expanded.remove(&toggle) {
                                    s.expanded.insert(toggle.clone());
                                    s.load_history(vec![toggle.clone()], cx);
                                } else {
                                    s.session_limits.remove(&toggle);
                                }
                                s.refocus = true;
                                cx.notify()
                            })),
                    )
                    .child(
                        t.control("delete-project")
                            .aria_label(self.t(Key::DeleteProject))
                            .w(px(26.))
                            .h(px(28.))
                            .text_color(rgb(t.muted))
                            .child(Icon::Trash.draw(15.))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.confirm_project(delete.clone(), w, cx)
                            })),
                    )
                    .child(
                        t.control("new-chat")
                            .aria_label(self.t(Key::New))
                            .w(px(28.))
                            .h(px(28.))
                            .child(Icon::New.draw(16.).text_color(rgb(if current {
                                t.accent
                            } else {
                                t.muted
                            })))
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
                let limit = if self.search.read(cx).text.trim().is_empty() {
                    self.session_limits
                        .get(&group.root)
                        .copied()
                        .unwrap_or(SESSION_PAGE)
                } else {
                    group.chats.len()
                };
                let mut shown = 0;
                for (j, item) in visible_sessions(&group.chats, limit, |item| {
                    matches!(item.target, Target::Live(id) if self.active == Some(id)
                        || self.chats[&id].frame.levels.phase.is_active()
                        || self.chats[&id].pending().is_some())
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
                                s.session_limits.insert(root.clone(), shown + SESSION_PAGE);
                                cx.notify();
                            })),
                    );
                }
                folder = folder.pb_2()
            }
            tree = tree.child(folder);
        }
        tree
    }

    pub(super) fn session_popup(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let menu = self.session_menu.as_ref()?;
        let t = self.theme;
        let pin = menu.item.clone();
        let delete = menu.item.clone();
        let label = if pin.pinned {
            Key::UnpinChat
        } else {
            Key::PinChat
        };
        let handoff = match menu.item.target {
            Target::Live(id)
                if self
                    .chats
                    .get(&id)
                    .is_some_and(|c| c.idle() && c.frame.levels.session.id.is_some()) =>
            {
                Some(id)
            }
            _ => None,
        };
        let content = column()
            .w(px(210.))
            .p_1()
            .rounded_lg()
            .bg(rgb(t.page))
            .border_1()
            .border_color(rgb(t.line))
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.session_menu = None;
                cx.notify();
            }))
            .child(
                t.nav("pin-session", Icon::Pin, self.t(label))
                    .on_click(cx.listener(move |s, _, _, cx| s.toggle_pin(&pin, cx))),
            )
            .when_some(handoff, |b, id| {
                b.child(
                    t.nav("handoff", Icon::Forward, self.t(Key::Handoff))
                        .on_click(cx.listener(move |s, _, _, cx| s.handoff(id, cx))),
                )
            })
            .child(
                t.nav("delete-session", Icon::Trash, self.t(Key::DeleteChat))
                    .text_color(rgb(t.bad))
                    .on_click(
                        cx.listener(move |s, _, w, cx| s.confirm_delete(delete.clone(), w, cx)),
                    ),
            );
        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(menu.position)
                    .snap_to_window_with_margin(px(8.))
                    .child(content),
            )
            .with_priority(2)
            .into_any_element(),
        )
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
                    self.active == Some(*i) && !self.in_settings(),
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
        let right = item.clone();
        let more = item.clone();
        t.control(("session", index))
            .group("session-row")
            .aria_label(item.title.clone())
            .aria_selected(selected)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.session_menu = Some(SessionMenu {
                        item: right.clone(),
                        position: e.position,
                    });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .justify_start()
            .px_2()
            .gap_2()
            .when(selected, |b| {
                b.bg(rgb(t.selected))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(t.accent))
            })
            .child(
                div()
                    .w(px(17.))
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .size(px(6.))
                            .when(selected, |d| d.w(px(3.)).h(px(16.)))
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
            .when(item.pinned, |row| {
                row.child(div().text_color(rgb(t.accent)).child(Icon::Pin.draw(14.)))
            })
            .when(matches!(status, Some(Key::Running)), |b| {
                b.child(answer_dots(t, self.lang))
            })
            .when_some(
                caption.filter(|_| !matches!(status, Some(Key::Running))),
                |b, text| {
                    b.child(
                        t.muted(text)
                            .flex_shrink_0()
                            .when(status.is_some(), |b| b.text_color(rgb(t.accent))),
                    )
                },
            )
            .child(
                t.control("session-actions")
                    .aria_label(self.t(Key::ChatActions))
                    .w(px(24.))
                    .h(px(24.))
                    .when(!selected, |b| {
                        b.invisible().group_hover("session-row", |b| b.visible())
                    })
                    .child("⋯")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.session_menu = Some(SessionMenu {
                            item: more.clone(),
                            position: w.mouse_position(),
                        });
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .on_click(cx.listener(move |s, _, _, cx| s.select_session(item.target.clone(), cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::{SESSION_PAGE, visible_sessions};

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
