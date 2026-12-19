use super::*;
use crate::desktop::workspace::Entry;

const MIN_DOCK: f32 = 300.;
const MIN_CHAT: f32 = 504.;
const RESIZE_INSET: f32 = 5.;

fn geometry(available: Pixels, preferred: Pixels, maximized: bool) -> (Pixels, bool) {
    if maximized {
        return (available, true);
    }
    let overlay = available < px(MIN_CHAT + MIN_DOCK);
    let limit = if overlay {
        available
    } else {
        available - px(MIN_CHAT)
    };
    (preferred.max(px(MIN_DOCK)).min(limit), overlay)
}

impl Desktop {
    fn visible_dock(&self) -> Option<&Chat> {
        self.active
            .map(|id| &self.chats[&id])
            .filter(|c| c.dock.open && c.background_panel() == Panel::Chat)
    }

    pub(super) fn dock_reserved(&self, w: &Window) -> Pixels {
        let Some(c) = self.visible_dock() else {
            return px(0.);
        };
        let (width, overlay) = geometry(
            w.viewport_size().width - self.visible_sidebar(w),
            c.dock.width,
            c.dock.maximized,
        );
        if overlay { px(0.) } else { width }
    }

    pub(super) fn dock_toggle(&self, selector: &'static str, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let open = self.chats[&self.active.unwrap()].dock.open;
        let shortcut = if cfg!(target_os = "macos") {
            "⌘ ⇧ B"
        } else {
            "Ctrl Shift B"
        };
        t.icon_button(
            selector,
            format!("{} · {shortcut}", self.t(Key::Workspace)),
            Icon::RightPanel.draw(17.).text_color(rgb(t.ink)),
        )
        .debug_selector(move || selector.into())
        .w(px(32.))
        .h(px(30.))
        .aria_expanded(open)
        .when(open, |b| b.bg(rgb(t.faint)))
        .on_click(cx.listener(|s, _, w, cx| s.toggle_dock(w, cx)))
    }

    pub(super) fn dock_drag_layer(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let id = self.active?;
        let dock = &self.visible_dock()?.dock;
        if dock.maximized {
            return None;
        }
        let Some(offset) = dock.drag_offset else {
            let (width, _) = geometry(
                w.viewport_size().width - self.visible_sidebar(w),
                dock.width,
                false,
            );
            let t = self.theme;
            // Straddle the divider so both the chat and browser sides can start a drag.
            return Some(
                div()
                    .id("resize-workspace")
                    .debug_selector(|| "resize-workspace".into())
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(width - px(RESIZE_INSET))
                    .w(px(2. * RESIZE_INSET))
                    .occlude()
                    .aria_label(self.t(Key::ResizeTool))
                    .cursor_col_resize()
                    .hover(move |b| b.bg(rgb(t.focus).opacity(0.16)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                            if let Some(chat) = s.chats.get_mut(&id) {
                                chat.dock.drag_offset =
                                    Some(e.position.x - (w.viewport_size().width - width));
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }),
                    )
                    .into_any_element(),
            );
        };
        let end_drag =
            move |s: &mut Desktop, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Desktop>| {
                if let Some(c) = s.chats.get_mut(&id) {
                    c.dock.drag_offset = None;
                    cx.notify()
                }
            };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .cursor_col_resize()
                .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, w, cx| {
                    let available = w.viewport_size().width - s.visible_sidebar(w);
                    if let Some(chat) = s.chats.get_mut(&id) {
                        if e.dragging() {
                            let width = w.viewport_size().width - e.position.x + offset;
                            chat.dock.width = geometry(available, width, false).0;
                        } else {
                            chat.dock.drag_offset = None;
                        }
                        cx.notify()
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(end_drag))
                .on_mouse_up_out(MouseButton::Left, cx.listener(end_drag))
                .into_any_element(),
        )
    }

    fn browser_unobscured(&self) -> bool {
        !self.in_settings()
            && self.preview.is_none()
            && self.usage.is_none()
            && self.menu.is_none()
            && self.editor.is_none()
            && self.app_menu.is_none()
            && self.deleting.is_none()
            && self
                .visible_dock()
                .is_some_and(|c| c.dock.active == Some(Tool::Browser))
    }

    pub(super) fn dock_view(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let preview = self.browser_unobscured();
        for (id, c) in &self.chats {
            if !preview || self.active != Some(*id) {
                c.dock.browser.hide();
            }
        }
        let c = self.visible_dock()?;
        let dock = &c.dock;
        let t = self.theme;
        let (width, overlay) = geometry(
            w.viewport_size().width - self.visible_sidebar(w),
            dock.width,
            dock.maximized,
        );
        let entries = c.tools(self.lang);
        let body = match &dock.active {
            None => self.launcher(c, &entries, cx).into_any_element(),
            Some(Tool::Tasks) if c.frame.levels.todos.items.is_empty() => {
                self.dock_empty(Key::NoTasks).into_any_element()
            }
            Some(Tool::Tasks) => column()
                .flex_1()
                .py_3()
                .child(self.checklist(c).flex_1())
                .into_any_element(),
            Some(Tool::Changes) => column()
                .flex_1()
                .child(
                    bar()
                        .px_3()
                        .py_2()
                        .child(t.muted(format!(
                            "{} · {}",
                            self.t(Key::Changes),
                            c.frame.history.files.len()
                        )))
                        .child(div().flex_1())
                        .child(self.patch_button(self.t(Key::GitDiff), cx)),
                )
                .child(self.transcript_view(c, true, cx))
                .into_any_element(),
            Some(Tool::Trace) => self.trace_panel(c, cx).into_any_element(),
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
                            .child(t.muted(label.clone()).flex_1().truncate())
                            .child(t.button("copy-output", self.t(Key::Copy), false).on_click(
                                move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        text.to_string(),
                                    ))
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("tool-output")
                            .flex_1()
                            .overflow_y_scroll()
                            .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
                            .text_size(px(13.))
                            .child(body.clone()),
                    )
                    .into_any_element()
            }
        };
        Some(
            column()
                .id("workspace")
                .debug_selector(|| "workspace".into())
                .w(width)
                .h_full()
                .flex_shrink_0()
                .relative()
                .overflow_hidden()
                .bg(rgb(t.page))
                .border_l_1()
                .border_color(rgb(t.line))
                .track_focus(&dock.focus)
                .when(overlay, |b| b.absolute().top_0().right_0().occlude())
                .child(self.dock_header(w, c, &entries, cx))
                .child(body)
                .into_any_element(),
        )
    }

    fn dock_header(&self, w: &Window, c: &Chat, entries: &[Entry], cx: &Context<Self>) -> Div {
        let t = self.theme;
        let dock = &c.dock;
        let id = self.active.unwrap();
        let max = dock.maximized;
        let mut tabs = bar()
            .id("workspace-tabs")
            .debug_selector(|| "workspace-tabs".into())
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
                    format!(
                        "{}{}",
                        path.file_name().unwrap_or_default().to_string_lossy(),
                        if dock.docs[path].dirty(cx) {
                            " •"
                        } else {
                            ""
                        }
                    ),
                ),
                Tool::Patch => (Icon::Diff, self.t(Key::GitDiff).into()),
                Tool::Output => (Icon::Terminal, self.t(Key::ToolOutput).into()),
                _ => {
                    let Some(entry) = entries.iter().find(|e| &e.tool == tool) else {
                        continue;
                    };
                    (entry.icon, entry.title.clone())
                }
            };
            let active = dock.active.as_ref() == Some(tool);
            let select = tool.clone();
            let close = tool.clone();
            tabs =
                tabs.child(
                    bar()
                        .rounded(px(7.))
                        .gap_0()
                        .when(active, |b| b.bg(rgb(t.faint)))
                        .child(
                            t.control(("workspace-tab", i))
                                .aria_selected(active)
                                .aria_label(title.clone())
                                .debug_selector(move || format!("workspace-tab-{i}"))
                                .tooltip(ui::hint(t, title.clone()))
                                .h(px(30.))
                                .pl_2()
                                .pr_1()
                                .gap_1()
                                .child(icon.draw(14.).text_color(rgb(t.muted)))
                                .child(div().max_w(px(98.)).truncate().child(title))
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.select_tool(Some(select.clone()), w, cx)
                                })),
                        )
                        .child(
                            t.icon_button(
                                ("workspace-close", i),
                                self.t(Key::CloseTab),
                                Icon::Close.draw(12.).text_color(rgb(t.muted)),
                            )
                            .debug_selector(move || format!("workspace-close-{i}"))
                            .size(px(22.))
                            .mr_1()
                            .on_click(cx.listener(
                                move |s, _, w, cx| s.close_tool(close.clone(), false, w, cx),
                            )),
                        ),
                );
        }
        let inset = if max {
            sidebar::header_padding(w, self.visible_sidebar(w))
        } else {
            px(9.)
        };
        bar()
            .h(px(ui::HEADER))
            .pl(inset)
            .pr_3()
            .gap_1()
            .border_b_1()
            .border_color(rgb(t.line))
            .when(!dock.tabs.is_empty(), |b| b.child(tabs))
            .child(
                t.icon_button(
                    "workspace-add",
                    self.t(Key::OpenTool),
                    Icon::Plus.draw(15.).text_color(rgb(t.muted)),
                )
                .debug_selector(|| "workspace-add".into())
                .size(px(28.))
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
                    "workspace-max",
                    self.t(if max {
                        Key::RestoreTool
                    } else {
                        Key::MaximizeTool
                    }),
                    (if max { Icon::Restore } else { Icon::Maximize })
                        .draw(16.)
                        .text_color(rgb(t.ink)),
                )
                .debug_selector(|| "workspace-max".into())
                .size(px(30.))
                .on_click(cx.listener(move |s, _, w, cx| {
                    let dock = &mut s.chats.get_mut(&id).unwrap().dock;
                    dock.maximized = !dock.maximized;
                    dock.target(cx).focus(w, cx);
                    cx.notify()
                })),
            )
            .child(self.dock_toggle("hide-workspace", cx))
    }

    fn launcher(&self, c: &Chat, entries: &[Entry], cx: &Context<Self>) -> Div {
        let t = self.theme;
        column()
            .flex_1()
            .justify_center()
            .items_center()
            .px_4()
            .pb(px(ui::HEADER))
            .child(
                column()
                    .w_full()
                    .max_w(px(316.))
                    .max_h_full()
                    .gap_3()
                    .child(
                        div()
                            .text_center()
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.t(Key::OpenTool)),
                    )
                    .child(
                        column()
                            .id("workspace-tools")
                            .overflow_y_scroll()
                            .track_scroll(&c.dock.choices)
                            .children(entries.iter().enumerate().map(|(i, entry)| {
                                let tool = entry.tool.clone();
                                t.nav(("tool", i), entry.icon, entry.title.clone())
                                    .debug_selector(move || format!("workspace-tool-{i}"))
                                    .h(px(36.))
                                    .text_size(px(14.))
                                    .when(c.dock.cursor == Some(i), |b| b.bg(rgb(t.faint)))
                                    .when(!entry.key.is_empty(), |b| {
                                        b.child(
                                            t.muted(entry.key)
                                                .rounded(px(4.))
                                                .bg(rgb(t.faint))
                                                .size(px(20.))
                                                .text_center(),
                                        )
                                    })
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.select_tool(Some(tool.clone()), w, cx)
                                    }))
                            })),
                    ),
            )
    }

    fn dock_empty(&self, key: Key) -> Div {
        column()
            .flex_1()
            .justify_center()
            .items_center()
            .child(self.theme.muted(self.t(key)))
    }

    fn explorer(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let e = &c.dock.explorer;
        let dir = e.dir.clone();
        let mut b = column().flex_1().px_3().py_2().gap_1().child(
            bar()
                .when_some(e.dir.parent().map(PathBuf::from), |b, parent| {
                    b.child(
                        t.icon_button("parent-dir", self.t(Key::GoBack), Icon::Back.draw(15.))
                            .w(px(28.))
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.browse_dir(parent.clone(), cx)),
                            ),
                    )
                })
                .child(
                    t.muted(if e.dir.as_os_str().is_empty() {
                        c.root.display().to_string()
                    } else {
                        e.dir.display().to_string()
                    })
                    .flex_1()
                    .truncate(),
                )
                .child(
                    t.icon_button("refresh-dir", self.t(Key::Reload), Icon::Refresh.draw(15.))
                        .w(px(28.))
                        .on_click(cx.listener(move |s, _, _, cx| s.browse_dir(dir.clone(), cx))),
                ),
        );
        if let Some(error) = &e.error {
            return b.child(t.muted(error.clone()).text_color(rgb(t.bad)));
        }
        if e.entries.is_empty() {
            return b.child(self.dock_empty(if e.loading {
                Key::FindingFiles
            } else {
                Key::NoFiles
            }));
        }
        let view = cx.weak_entity();
        let id = self.active.unwrap();
        b = b.child(
            uniform_list("workspace-tree", e.entries.len(), move |range, _, cx| {
                let Some(owner) = view.upgrade() else {
                    return vec![];
                };
                let s = owner.read(cx);
                let Some(c) = s.chats.get(&id) else {
                    return vec![];
                };
                range
                    .filter_map(|index| Self::directory_entry(c, index, id, t, view.clone()))
                    .collect::<Vec<_>>()
            })
            .flex_1()
            .w_full(),
        );
        b
    }

    fn directory_entry(
        c: &Chat,
        index: usize,
        id: ChatId,
        t: Theme,
        weak: WeakEntity<Self>,
    ) -> Option<Stateful<Div>> {
        let (path, folder) = c.dock.explorer.entries.get(index)?.clone();
        let name = path.file_name()?.to_string_lossy().to_string();

        Some(
            t.nav(
                ("entry", index),
                if folder { Icon::Folder } else { Icon::Files },
                name,
            )
            .h(px(30.))
            .on_click(move |_, w, cx| {
                let _ = weak.update(cx, |s, cx| {
                    if s.active != Some(id) {
                        return;
                    }
                    if folder {
                        s.browse_dir(path.clone(), cx)
                    } else {
                        s.select_tool(Some(Tool::Document(path.clone())), w, cx)
                    }
                });
            }),
        )
    }
    fn document(&self, c: &Chat, path: &PathBuf, cx: &Context<Self>) -> Div {
        let doc = &c.dock.docs[path];
        let t = self.theme;
        let save = path.clone();
        let close = Tool::Document(path.clone());
        let cancel = path.clone();
        column()
            .flex_1()
            .p_3()
            .gap_2()
            .child(
                bar()
                    .child(t.muted(path.display().to_string()).flex_1().truncate())
                    .when(doc.dirty(cx) && !doc.saving, |b| {
                        b.child(
                            t.button("save-document", self.t(Key::NoteSave), false)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.save_document(save.clone(), cx)
                                })),
                        )
                    }),
            )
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
                                    s.chats
                                        .get_mut(&s.active.unwrap())
                                        .unwrap()
                                        .dock
                                        .docs
                                        .get_mut(&cancel)
                                        .unwrap()
                                        .confirm = false;
                                    cx.notify()
                                })),
                        ),
                )
            })
            .when_some(doc.error.clone(), |b, msg| {
                b.child(t.muted(msg).text_color(rgb(t.bad)))
            })
            .when(doc.original.is_some(), |b| b.child(doc.field.clone()))
            .when(doc.original.is_none() && doc.error.is_none(), |b| {
                b.child(self.dock_empty(Key::Opening))
            })
    }

    fn browser(&self, c: &Chat, preview: bool, cx: &Context<Self>) -> Div {
        let browser = &c.dock.browser;
        let t = self.theme;
        column()
            .flex_1()
            .child(
                bar()
                    .p_2()
                    .child(
                        column()
                            .flex_1()
                            .px_2()
                            .rounded_md()
                            .bg(rgb(t.faint))
                            .child(browser.address.clone()),
                    )
                    .child(
                        t.button(
                            "browser-go",
                            self.t(if cfg!(target_os = "linux") {
                                Key::ExternalBrowser
                            } else {
                                Key::WebGo
                            }),
                            false,
                        )
                        .on_click(cx.listener(|s, _, w, cx| s.navigate_browser(w, cx))),
                    )
                    .when(!cfg!(target_os = "linux"), |b| {
                        b.child(
                            t.icon_button(
                                "open-external",
                                self.t(Key::ExternalBrowser),
                                Icon::Forward.draw(16.),
                            )
                            .w(px(28.))
                            .on_click(cx.listener(|s, _, _, cx| s.external_browser(cx))),
                        )
                    }),
            )
            .when_some(browser.error.clone(), |b, msg| {
                b.child(t.muted(msg).px_3().text_color(rgb(t.bad)))
            })
            .when(preview, |b| {
                // Native child views receive mouse events ahead of GPUI. Keep the
                // WebView itself clear of the hit area, including during a drag.
                b.child(
                    column()
                        .debug_selector(|| "browser-viewport".into())
                        .flex_1()
                        .when(!c.dock.maximized, |b| b.ml(px(RESIZE_INSET)))
                        .children(browser.preview()),
                )
            })
    }

    fn plugin_tool(&self, c: &Chat, id: &str, command: &str, cx: &Context<Self>) -> Div {
        let Some(plugin) = c
            .frame
            .plugins
            .iter()
            .find(|p| p.id == id && p.generation.is_some())
        else {
            return self.dock_empty(Key::NoPlugins);
        };
        let t = self.theme;
        let mut rows = column().id("panel-commands").overflow_y_scroll().gap_2();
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
                        .debug_selector(|| "insert-workspace-command".into())
                        .when(!c.composer.draft.read(cx).text.is_empty(), |b| {
                            b.opacity(0.4)
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let c = &s.chats[&s.active.unwrap()];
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
                            if s.dock_reserved(w) == px(0.) {
                                s.toggle_dock(w, cx);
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
    fn keeps_chat_readable_and_clamps_resize() {
        assert_eq!(geometry(px(1050.), px(700.), false), (px(546.), false));
        assert_eq!(geometry(px(850.), px(250.), false), (px(300.), false));
        assert_eq!(geometry(px(700.), px(400.), false), (px(400.), true));
        assert_eq!(geometry(px(1050.), px(400.), true), (px(1050.), true));
    }
}
