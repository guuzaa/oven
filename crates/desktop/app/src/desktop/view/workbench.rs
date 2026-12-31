mod browser;
mod patch;
mod progress;
mod trace;

use super::*;
use crate::desktop::workbench::{Entry, Report, is_report};
use crate::launch::minimum_size;

use oven_host::display_path;
use ui::workbench::geometry;
const MIN_TAB_WIDTH: f32 = 80.;
// Three action buttons, four gaps, drag handle, right inset and divider.
const TAB_HEADER_ACTIONS: f32 = 3. * 32. + 4. * 4. + 4. + sidebar::INSET + 1.;

fn tool_geometry(
    dock: &Dock,
    available: Pixels,
    preferred: Pixels,
    maximized: bool,
) -> (Pixels, bool) {
    let (width, overlay) = geometry(available, preferred, maximized);
    // At minimum width a compact composer and the smallest subagent panel
    // fit side by side once the workspace sidebar is out of the way.
    if overlay
        && !maximized
        && dock.active == Some(Tool::Subagents)
        && available >= minimum_size().width
    {
        (px(ui::workbench::MIN_DOCK), false)
    } else {
        (width, overlay)
    }
}

fn tab_icon(t: Theme, i: usize, icon: Icon, dirty: bool, path: Option<&str>) -> impl IntoElement {
    div()
        .id("tab-icon")
        .flex_shrink_0()
        .when_some(path, |b, path| b.tooltip(ui::hint(t, path.to_owned())))
        .when_else(
            dirty,
            |b| {
                b.debug_selector(move || format!("workbench-dirty-{i}"))
                    .w(px(14.))
                    .text_center()
                    .child("●")
            },
            |b| b.child(icon.draw(14.).text_color(rgb(t.muted))),
        )
}

fn tab_title(t: Theme, i: usize, title: String) -> Div {
    div()
        .debug_selector(move || format!("workbench-title-{i}"))
        .min_w_0()
        .max_w(px(98.))
        .truncate()
        .child(t.marquee(title))
}

impl Desktop {
    fn visible_dock(&self) -> Option<&Session> {
        self.active_session()
            .filter(|c| c.dock.open && c.background_panel() == Panel::Session)
    }

    pub(in crate::desktop) fn compact_agents(&self, w: &Window) -> bool {
        self.showing_workspace()
            && self.visible_dock().is_some_and(|c| {
                c.dock.active == Some(Tool::Subagents)
                    && geometry(
                        w.viewport_size().width - self.sidebar_width(w),
                        c.dock.width,
                        false,
                    )
                    .1
            })
    }

    pub(in crate::desktop) fn dock_overlay(&self, w: &Window) -> bool {
        self.visible_dock().is_some_and(|c| {
            tool_geometry(
                &c.dock,
                w.viewport_size().width - self.visible_sidebar(w),
                c.dock.width,
                c.dock.maximized,
            )
            .1
        })
    }

    fn dock_geometry(&self, w: &Window, c: &Session) -> (Pixels, Pixels, bool) {
        let available = w.viewport_size().width - self.visible_sidebar(w);
        let (normal, narrow) = tool_geometry(&c.dock, available, c.dock.width, false);
        let zoom = self.session_layout.maximize.fraction();
        let width = normal + (available - normal) * zoom;
        (
            width,
            width * self.session_layout.dock.fraction(),
            narrow || zoom > 0.,
        )
    }

    pub(super) fn dock_reserved(&self, w: &Window) -> Pixels {
        let Some(c) = self.active_session() else {
            return px(0.);
        };
        let (_, visible, overlay) = self.dock_geometry(w, c);
        if overlay { px(0.) } else { visible }
    }

    pub(super) fn sync_workbench_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.active_session_mut()
            && c.panel() == Panel::Session
            && c.dock.open
            && c.dock.active == Some(Tool::Subagents)
            && c.dock.agents.selected.is_none()
        {
            if c.dock.focus.contains_focused(w, cx) || w.focused(cx).is_none() {
                c.dock.focus.focus(w, cx);
            }
            c.select_child(None, cx);
        }
        let Some(c) = self.visible_dock() else { return };
        if self.in_settings()
            || self.sidebar.filtering
            || self.navigation.popup.is_some()
            || self.preview.is_some()
            || self.text_preview.is_some()
            || self.schedules.is_some()
            || self.usage.is_some()
            || self.editor.is_some()
            || !self.dock_overlay(w)
        {
            return;
        }
        if c.picker_open() {
            self.active_session_mut().unwrap().dock.set_open(false);
            self.refocus = true;
        } else if !self.refocus
            && (c.composer.input().read(cx).focus.is_focused(w)
                || c.prompt.answer.read(cx).focus.is_focused(w)
                || self.focus.is_focused(w))
        {
            // Resizing can cover the session. Don't redirect typing into a file or shell.
            c.dock.focus.focus(w, cx);
        }
    }

    pub(super) fn dock_toggle(&self, selector: &'static str, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let open = self.active_session().unwrap().dock.open;
        let (icon, label) = if open {
            (Icon::RightPanelOpen, Key::HideWorkbench)
        } else {
            (Icon::RightPanel, Key::ShowWorkbench)
        };
        let shortcut = bindings::current(cx).primary(Shortcut::Workbench);
        t.panel_toggle(
            selector,
            if shortcut.is_empty() {
                self.t(label).to_string()
            } else {
                format!("{} · {shortcut}", self.t(label))
            },
            icon,
            open,
        )
        .w(px(32.))
        .h(px(30.))
        .on_click(cx.listener(|s, _, w, cx| s.toggle_dock(w, cx)))
    }

    pub(super) fn dock_drag_layer(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let id = self.active?;
        let dock = &self.visible_dock()?.dock;
        if dock.maximized
            || self.session_layout.sidebar_drag_offset.is_some()
            || self.session_layout.maximize.fraction() > 0.
            || self.session_layout.dock.fraction() < 1.
        {
            return None;
        }
        let sidebar = self.visible_sidebar(w);
        let (width, _) = tool_geometry(dock, w.viewport_size().width - sidebar, dock.width, false);
        let overlay = dock.drag_offset.map(|offset| {
            layout::resize_overlay(
                cx,
                move |s, x, w, cx| {
                    let available = w.viewport_size().width - s.visible_sidebar(w);
                    if let Some(session) = s.sessions.get_mut(&id) {
                        let width = w.viewport_size().width - x + offset;
                        session.dock.width =
                            tool_geometry(&session.dock, available, width, false).0;
                        cx.notify()
                    }
                },
                move |s, cx| {
                    if let Some(c) = s.sessions.get_mut(&id) {
                        c.dock.drag_offset = None;
                        let width = c.dock.width.into();
                        s.remember_layout(cx, |layout| layout.workbench_width = width);
                        cx.notify()
                    }
                },
            )
        });
        // When the two edges meet, keep the sidebar half available for its own drag.
        Some(self.panel_divider(
            layout::Divider::Workbench(id),
            w.viewport_size().width - width,
            sidebar,
            overlay,
            cx,
        ))
    }

    pub(in crate::desktop) fn can_show_browser(&self) -> bool {
        self.showing_workspace()
            && !self.sidebar.filtering
            && self.menus_available()
            && self.navigation.popup.is_none()
            && self.menu.is_none()
            && self.app_menu.is_none()
            && self.deleting.is_none()
    }

    pub(in crate::desktop) fn browser_unobscured(&self) -> bool {
        self.can_show_browser()
            && self
                .visible_dock()
                .is_some_and(|c| c.dock.active == Some(Tool::Browser))
    }

    pub(super) fn dock_view(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let preview = self.browser_unobscured();
        for (id, c) in &self.sessions {
            if !preview || self.active != Some(*id) {
                c.dock.browser.hide();
            }
        }
        let c = self.active_session()?;
        let dock = &c.dock;
        let t = self.theme;
        let (width, visible, overlay) = self.dock_geometry(w, c);
        if (!dock.open && visible == px(0.)) || c.background_panel() != Panel::Session {
            return None;
        }
        let entries = c.tools(self.lang);
        // Only the checklist scrolls directly below the tab strip. Other tools
        // need the full area below it for their toolbars or native views.
        let mut header_glass = None;
        let body = match &dock.active {
            None => self.launcher(c, &entries, cx).into_any_element(),
            Some(Tool::Tasks) if c.frame.levels.todos.items.is_empty() => self
                .empty_panel(Icon::Plan, Key::NoTasks, Key::NoTasksHint)
                .px_3()
                .into_any_element(),
            Some(Tool::Tasks) => {
                let glass = std::rc::Rc::new(glass::Glass::default());
                let list = self.checklist(c, &glass);
                header_glass = Some(glass);
                list.flex_1().into_any_element()
            }
            Some(Tool::Changes) => column()
                .flex_1()
                .child(
                    bar()
                        .px_2()
                        .gap_1()
                        .py_1()
                        .child(t.muted(format!(
                                "{} · {}",
                                self.t(if c.workspace_changes.is_some() {
                                    Key::TurnWorkspace
                                } else {
                                    Key::ToolEdits
                                }),
                                c.workspace_changes.as_ref().map_or_else(
                                    || c.shown_files().len(),
                                    |w| w.turn.summary.files
                                )
                            )))
                        .child(div().flex_1())
                        .child(self.diff_layout(c, cx))
                        .child(self.patch_button(self.t(Key::GitDiff), cx).px_2()),
                )
                .child(self.transcript_view(c, true, cx))
                .into_any_element(),
            Some(Tool::Trace) => self.trace_panel(c, width, w, cx).into_any_element(),
            Some(Tool::Subagents) => self.subagent_panel(c, w, cx).into_any_element(),
            Some(Tool::Patch) => self.patch_panel(c, cx).into_any_element(),
            Some(Tool::Terminal) => dock.terminal.as_ref().unwrap().clone().into_any_element(),
            Some(Tool::Files) => self.explorer(c, cx).into_any_element(),
            Some(Tool::Document(path)) => self.document(c, path, cx).into_any_element(),
            Some(Tool::Browser) => self.browser(c, preview, cx).into_any_element(),
            Some(Tool::Plugin { id, command }) => {
                self.plugin_tool(c, id, command, cx).into_any_element()
            }
            Some(Tool::Output) => {
                let (label, body) = dock.output.as_ref().unwrap();
                let text = body.clone();
                column()
                    .flex_1()
                    .px_3()
                    .child(
                        bar()
                            .py_2()
                            .child(t.muted_marquee(label.clone()).flex_1().min_w_0().truncate())
                            .child(t.button("copy-output", self.t(Key::Copy), false).on_click(
                                cx.listener(move |s, _, _, cx| s.copy_text(text.to_string(), cx)),
                            )),
                    )
                    .child(
                        div()
                            .id("tool-output")
                            .flex_1()
                            .scrollable()
                            .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
                            .text_size(px(13.))
                            .child(body.clone()),
                    )
                    .into_any_element()
            }
        };
        let floating = header_glass.is_some();
        let header = self.header_layer(self.dock_header(w, c, width, &entries, cx), header_glass);
        let panel = t.workbench_panel(width).track_focus(&dock.focus);
        let panel = if floating {
            panel.child(body).child(header)
        } else {
            panel.child(header).child(body)
        };
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .w(visible)
                .h_full()
                .overflow_hidden()
                .when(overlay, |b| b.absolute().top_0().right_0().occlude())
                .child(panel)
                .when(!dock.open, |b| {
                    b.child(div().absolute().inset_0().occlude())
                })
                .into_any_element(),
        )
    }

    fn workbench_tabs(
        &self,
        c: &Session,
        inset: Pixels,
        available: Pixels,
        tabs: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Div {
        let header = self
            .theme
            .panel_header(inset)
            .debug_selector(|| "workbench-header".into());
        let dock = &c.dock;
        #[cfg(any(target_os = "macos", windows))]
        let header = if self.browser_unobscured() && dock.browser.controlling() {
            header
                .when(available > px(300.), |h| h.child(tabs))
                .child(self.browser_capsule(c, cx))
        } else {
            header.when(!dock.tabs.is_empty(), |h| h.child(tabs))
        };
        #[cfg(not(any(target_os = "macos", windows)))]
        let header = header.when(!dock.tabs.is_empty(), |h| h.child(tabs));
        header
    }
    fn dock_header(
        &self,
        w: &Window,
        c: &Session,
        width: Pixels,
        entries: &[Entry],
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let dock = &c.dock;
        let id = self.active.unwrap();
        let max = dock.maximized;
        let inset = if max {
            sidebar::header_padding(w, self.visible_sidebar(w))
        } else {
            px(sidebar::INSET)
        };
        let available = width - inset - px(TAB_HEADER_ACTIONS);
        let compact = available < px((MIN_TAB_WIDTH + 4.) * dock.tabs.len() as f32);
        let mut tabs = bar()
            .id("workbench-tabs")
            .debug_selector(|| "workbench-tabs".into())
            .min_w_0()
            .flex_1()
            .flex_shrink(1.)
            .gap_1()
            .overflow_x_scroll()
            .track_scroll(&dock.scroll);
        for (i, tool) in dock.tabs.iter().enumerate() {
            let (icon, title) = match tool {
                Tool::Document(path) => (
                    Icon::Files,
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                ),
                Tool::Patch => (Icon::Fork, self.t(Key::GitDiff).into()),
                Tool::Output => (Icon::Terminal, self.t(Key::ToolOutput).into()),
                _ => {
                    let Some(entry) = entries.iter().find(|e| &e.tool == tool) else {
                        continue;
                    };
                    (entry.icon, entry.title.clone())
                }
            };
            let dirty = matches!(tool, Tool::Document(path) if dock.docs[path].dirty(cx));
            let label = match tool {
                Tool::Document(path) if dirty => {
                    format!("{} · {}", display_path(path), self.t(Key::UnsavedEdits))
                }
                Tool::Document(path) => display_path(path),
                _ => title.clone(),
            };
            let active = dock.active.as_ref() == Some(tool);
            let icon_only =
                compact && !active && !matches!(tool, Tool::Document(_) | Tool::Plugin { .. });
            let select = tool.clone();
            let close = tool.clone();
            tabs =
                tabs.child(
                    bar()
                        .when(!icon_only, |b| b.flex_shrink(1.).min_w(px(MIN_TAB_WIDTH)))
                        .rounded_full()
                        .gap_0()
                        .when(active, |b| {
                            b.bg(rgb(t.faint)).font_weight(FontWeight::SEMIBOLD)
                        })
                        .child(
                            t.control(("workbench-tab", i))
                                .flex_shrink(1.)
                                .min_w_0()
                                .aria_selected(active)
                                .aria_label(label.clone())
                                .debug_selector(move || format!("workbench-tab-{i}"))
                                .when(icon_only, |b| b.tooltip(ui::hint(t, label.clone())))
                                .h(px(30.))
                                .rounded_full()
                                .pl_1()
                                .when(icon_only, |b| b.w(px(24.)))
                                .gap_1()
                                .child(tab_icon(
                                    t,
                                    i,
                                    icon,
                                    dirty,
                                    (label != title).then_some(&label),
                                ))
                                .when(!icon_only, |b| {
                                    b.pr(px(4.)).overflow_hidden().child(tab_title(t, i, title))
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.select_tool(Some(select.clone()), w, cx)
                                })),
                        )
                        .child(
                            t.icon_button(
                                ("workbench-close", i),
                                format!("{} · {label}", self.t(Key::CloseTab)),
                                Icon::Close.draw(12.).text_color(rgb(t.muted)),
                            )
                            .debug_selector(move || format!("workbench-close-{i}"))
                            .size(px(22.))
                            .mr_1()
                            .on_click(cx.listener(
                                move |s, _, w, cx| s.close_tool(close.clone(), false, w, cx),
                            )),
                        ),
                );
        }
        self.workbench_tabs(c, inset, available, tabs, cx)
            .child(
                t.icon_button(
                    "workbench-add",
                    self.t(Key::OpenTool),
                    Icon::Plus.draw(18.).text_color(rgb(t.muted)),
                )
                .debug_selector(|| "workbench-add".into())
                .w(px(32.))
                .h(px(30.))
                .on_click(cx.listener(|s, _, w, cx| s.select_tool(None, w, cx))),
            )
            .child(
                div()
                    .h_full()
                    .min_w(px(4.))
                    .when(dock.tabs.is_empty(), |b| b.flex_1())
                    .on_mouse_down(MouseButton::Left, ui::drag_titlebar),
            )
            .child(
                t.icon_button(
                    "workbench-max",
                    self.t(if max {
                        Key::RestoreTool
                    } else {
                        Key::MaximizeTool
                    }),
                    (if max { Icon::Restore } else { Icon::Maximize })
                        .draw(18.)
                        .text_color(rgb(t.muted)),
                )
                .debug_selector(|| "workbench-max".into())
                .w(px(32.))
                .h(px(30.))
                .on_click(cx.listener(move |s, _, w, cx| {
                    let dock = &mut s.sessions.get_mut(&id).unwrap().dock;
                    dock.maximized = !dock.maximized;
                    dock.target(cx).focus(w, cx);
                    cx.notify()
                })),
            )
            .child(self.dock_toggle("hide-workbench", cx))
    }

    fn launcher(&self, c: &Session, entries: &[Entry], cx: &Context<Self>) -> Div {
        ui::workbench::launcher(
            self.lang,
            &c.dock.choices,
            entries.iter().enumerate().map(|(i, entry)| {
                let tool = entry.tool.clone();
                self.theme
                    .tool_row(i, entry, c.dock.cursor == Some(i))
                    .on_click(
                        cx.listener(move |s, _, w, cx| s.select_tool(Some(tool.clone()), w, cx)),
                    )
            }),
        )
    }

    fn dock_empty(&self, key: Key) -> Div {
        column()
            .flex_1()
            .justify_center()
            .items_center()
            .child(self.theme.muted(self.t(key)))
    }

    fn explorer(&self, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let e = &c.dock.explorer;
        let dir = e.dir.clone();
        let location = display_path(if dir.as_os_str().is_empty() {
            &c.root
        } else {
            &dir
        });
        let mut b = column().flex_1().px_3().py_2().gap_1().child(
            bar()
                .when_some(e.dir.parent().map(PathBuf::from), |b, parent| {
                    b.child(
                        t.icon_button("parent-dir", self.t(Key::GoBack), Icon::Back.draw(15.))
                            .w(px(28.))
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.browse_dir(parent.clone(), w, cx)),
                            ),
                    )
                })
                .child(
                    div()
                        .id("workbench-directory")
                        .text_size(px(12.))
                        .text_color(rgb(t.muted))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(t.marquee(location)),
                )
                .child(
                    t.icon_button("refresh-dir", self.t(Key::Reload), Icon::Refresh.draw(15.))
                        .w(px(28.))
                        .on_click(cx.listener(move |s, _, w, cx| s.browse_dir(dir.clone(), w, cx))),
                ),
        );
        if let Some(error) = &e.error {
            return b.child(self.inline_error(error, cx));
        }
        if e.entries.is_empty() {
            return b.child(self.dock_empty(if e.loading {
                Key::FolderLoading
            } else {
                Key::EmptyFolder
            }));
        }
        let view = cx.weak_entity();
        let id = self.active.unwrap();
        b = b.child(
            uniform_list("workbench-tree", e.entries.len(), move |range, _, cx| {
                let Some(owner) = view.upgrade() else {
                    return vec![];
                };
                let s = owner.read(cx);
                let Some(c) = s.sessions.get(&id) else {
                    return vec![];
                };
                range
                    .filter_map(|index| s.directory_entry(c, index, id, t, view.clone()))
                    .collect::<Vec<_>>()
            })
            .scrollable_with(&e.scroll)
            .flex_1()
            .w_full(),
        );
        b
    }

    fn directory_entry(
        &self,
        c: &Session,
        index: usize,
        id: LocalSessionId,
        t: Theme,
        weak: WeakEntity<Self>,
    ) -> Option<Stateful<Div>> {
        let (path, folder) = c.dock.explorer.entries.get(index)?;
        let selected = c.dock.explorer.cursor == Some(index);
        let name = path.file_name()?.to_string_lossy().to_string();

        let row = t
            .control(("entry", index))
            .aria_label(name.clone())
            .justify_start()
            .px_2()
            .gap_3()
            .child(
                if *folder { Icon::Folder } else { Icon::Files }
                    .draw(16.)
                    .text_color(rgb(t.ink)),
            )
            .child(div().flex_1().min_w_0().truncate().child(t.marquee(name)));
        #[cfg(any(windows, target_os = "macos"))]
        let row = if *folder {
            row
        } else {
            let target = weak.clone();
            let path = path.clone();
            row.child(
                t.icon_button(
                    ("open-with-entry", index),
                    self.t(Key::OpenWith),
                    Icon::External.draw(14.),
                )
                .debug_selector(move || format!("open-with-entry-{index}"))
                .occlude()
                .size(px(24.))
                .flex_shrink_0()
                .on_click(move |_, w, cx| {
                    cx.stop_propagation();
                    let _ = target.update(cx, |s, cx| s.open_with(id, path.clone(), w, cx));
                }),
            )
        };
        Some(
            row.debug_selector(move || format!("workbench-entry-{index}"))
                .aria_selected(selected)
                .when(selected, |b| b.bg(rgb(t.selected)))
                .h(px(30.))
                .on_click(move |_, w, cx| {
                    let _ = weak.update(cx, |s, cx| {
                        if s.active == Some(id) {
                            s.open_entry(index, w, cx);
                        }
                    });
                }),
        )
    }
    fn report_switch(
        &self,
        path: &std::path::Path,
        source: bool,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        is_report(path).then(|| {
            let path = path.to_path_buf();
            let key = if source {
                Key::ReportSource
            } else {
                Key::ReportPreview
            };
            self.theme
                .button("switch-report", self.t(key), false)
                .debug_selector(move || {
                    if source {
                        "report-source".into()
                    } else {
                        "report-preview".into()
                    }
                })
                .on_click(cx.listener(move |s, _, w, cx| {
                    if source {
                        s.select_tool(Some(Tool::Document(path.clone())), w, cx);
                    } else {
                        s.preview_report(path.clone(), w, cx);
                    }
                }))
        })
    }

    fn document(&self, c: &Session, path: &PathBuf, cx: &Context<Self>) -> Div {
        let doc = &c.dock.docs[path];
        let t = self.theme;
        let report = c.dock.report.as_ref();
        let save = path.clone();
        let close = Tool::Document(path.clone());
        let location = display_path(path);
        #[cfg(any(windows, target_os = "macos"))]
        let open_with = self.active.map(|id| {
            let path = path.clone();
            let blocked = doc.saving || doc.dirty(cx) || doc.field.read(cx).composing();
            let button = t
                .icon_button(
                    "open-with-document",
                    self.t(if blocked {
                        Key::SaveBeforeOpen
                    } else {
                        Key::OpenWith
                    }),
                    Icon::External.draw(16.),
                )
                .debug_selector(|| "open-with-document".into())
                .size(px(28.));
            if blocked {
                button.opacity(0.5).cursor_default()
            } else {
                button
                    .on_click(cx.listener(move |s, _, w, cx| s.open_with(id, path.clone(), w, cx)))
            }
        });
        #[cfg(not(any(windows, target_os = "macos")))]
        let open_with: Option<Stateful<Div>> = None;
        let panel = column().flex_1().p_3().gap_2().child(
            bar()
                .h(px(ui::CONTROL))
                .child(
                    div()
                        .id("document-path")
                        .text_size(px(12.))
                        .text_color(rgb(t.muted))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(t.marquee(location)),
                )
                .when(doc.saving, |b| b.child(t.muted(self.t(Key::SavingFile))))
                .children(self.report_switch(path, report.is_some(), cx))
                .when(report.is_none(), |b| b.children(open_with))
                .when(report.is_none() && doc.can_reload(cx), |b| {
                    let reload = path.clone();
                    b.child(
                        t.icon_button(
                            "reload-document",
                            self.t(Key::Reload),
                            Icon::Refresh.draw(15.),
                        )
                        .debug_selector(|| "reload-document".into())
                        .size(px(28.))
                        .on_click(
                            cx.listener(move |s, _, w, cx| s.read_document(reload.clone(), w, cx)),
                        ),
                    )
                })
                .when(doc.dirty(cx) && !doc.saving, |b| {
                    b.child(
                        t.button("save-document", self.t(Key::NoteSave), false)
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.save_document(save.clone(), cx)),
                            ),
                    )
                }),
        );
        if let Some(report) = report {
            let panel = panel.debug_selector(|| "report-panel".into());
            if let Report::Failed(key) = report {
                return panel.child(
                    t.muted(self.t(*key))
                        .debug_selector(|| "report-error".into()),
                );
            }
            if matches!(report, Report::Pending) {
                return panel.child(self.dock_empty(Key::FileLoading));
            }
            return panel.when(
                self.can_show_browser() && c.panel() == Panel::Session,
                |b| b.children(report.surface()),
            );
        }
        panel
            .when(doc.confirm, |b| {
                b.child(t.muted(self.t(Key::UnsavedEdits))).child(
                    bar()
                        .child(
                            t.button("discard-edits", self.t(Key::DiscardEdits), false)
                                .text_color(rgb(t.bad))
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.close_tool(close.clone(), true, w, cx)
                                })),
                        )
                        .child(
                            t.button("keep-editing", self.t(Key::CancelDelete), false)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.active_session_mut().unwrap().dock.cancel_discard();
                                    cx.notify()
                                })),
                        ),
                )
            })
            .when_some(doc.error.as_ref(), |b, msg| {
                let b = b.child(self.inline_error(msg, cx));
                if doc.original.is_some() {
                    let field = doc.field.clone();
                    b.child(
                        t.button("copy-edits", self.t(Key::CopyEdits), false)
                            .debug_selector(|| "copy-edits".into())
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.copy_text(field.read(cx).text.clone(), cx)
                            })),
                    )
                } else {
                    let retry = path.clone();
                    b.child(
                        t.button("retry-file", self.t(Key::Retry), false)
                            .debug_selector(|| "retry-file".into())
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.read_document(retry.clone(), w, cx)
                            })),
                    )
                }
            })
            .when(doc.original.is_some(), |b| b.child(doc.field.clone()))
            .when(doc.original.is_none() && doc.error.is_none(), |b| {
                b.child(self.dock_empty(Key::FileLoading))
            })
    }

    fn plugin_tool(&self, c: &Session, id: &str, command: &str, cx: &Context<Self>) -> Div {
        let Some(plugin) = c
            .frame
            .plugins
            .iter()
            .find(|p| p.id == id && p.generation.is_some())
        else {
            return self.dock_empty(Key::NoPlugins);
        };
        let t = self.theme;
        let mut rows = column().id("panel-commands").scrollable().gap_2();
        for (name, description) in plugin
            .commands
            .iter()
            .chain(&plugin.subcommands)
            .filter(|(name, _)| name.split_whitespace().next() == Some(command))
        {
            let input = format!("/{name} ");
            let value = input.clone();
            let plugin_id = id.to_owned();
            let generation = plugin.generation;
            rows = rows.child(
                bar()
                    .child(
                        column()
                            .flex_1()
                            .child(input)
                            .child(t.muted(description.clone())),
                    )
                    .child(
                        t.icon_button(
                            SharedString::from(format!("insert-{name}")),
                            self.t(Key::InsertCommand),
                            Icon::Plus.draw(16.),
                        )
                        .w(px(30.))
                        .debug_selector(|| "insert-workbench-command".into())
                        .when(!c.composer.draft.read(cx).text.is_empty(), |b| {
                            b.opacity(0.4)
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let c = &s.sessions[&s.active.unwrap()];
                            if !c
                                .frame
                                .plugins
                                .iter()
                                .any(|p| p.id == plugin_id && p.generation == generation)
                                || !c.composer.draft.read(cx).text.is_empty()
                                || c.pending().is_some()
                            {
                                return;
                            }
                            c.composer
                                .draft
                                .update(cx, |f, cx| f.set(value.clone(), cx));
                            if s.dock_overlay(w) {
                                s.sessions
                                    .get_mut(&s.active.unwrap())
                                    .unwrap()
                                    .dock
                                    .set_open(false);
                            }
                            s.refocus = true;
                            cx.notify();
                        })),
                    ),
            );
        }
        column()
            .flex_1()
            .p_4()
            .gap_3()
            .child(t.muted(id.to_owned()))
            .when_some(c.frame.plugin_status.get(id), |b, status| {
                b.child(div().text_color(rgb(t.accent)).child(status.clone()))
            })
            .child(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::{geometry, px};
    #[test]
    fn keeps_session_readable_and_clamps_resize() {
        assert_eq!(geometry(px(1050.), px(700.), false), (px(546.), false));
        assert_eq!(geometry(px(850.), px(250.), false), (px(300.), false));
        assert_eq!(geometry(px(700.), px(400.), false), (px(400.), true));
        assert_eq!(geometry(px(1050.), px(400.), true), (px(1050.), true));
    }
}
