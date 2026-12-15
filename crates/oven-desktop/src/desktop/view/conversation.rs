use super::*;

fn mode_info(mode: AgentMode) -> (String, Icon, Key) {
    match mode {
        AgentMode::Agent => ("Agent".into(), Icon::Agent, Key::AgentHelp),
        AgentMode::Plan => ("Plan".into(), Icon::Plan, Key::PlanHelp),
        AgentMode::Custom(_) => (mode.label().to_owned(), Icon::Agent, Key::AgentHelp),
        AgentMode::Ask => ("Ask".into(), Icon::Ask, Key::AskHelp),
    }
}

impl Desktop {
    fn modes(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let session = self.active;
        let mut rows = column()
            .gap_1()
            .p_2()
            .bg(rgb(t.page))
            .rounded(px(14.))
            .border_1()
            .border_color(rgb(t.line));
        for (i, mode) in c.frame.modes.iter().copied().enumerate() {
            let (name, icon, help) = mode_info(mode);
            let current = c.frame.levels.mode == mode;
            let selected = c.mode_cursor == Some(i);
            rows = rows.child(
                bar()
                    .id(("mode", i))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .aria_description(self.t(help))
                    .aria_selected(current)
                    .rounded(px(9.))
                    .px_3()
                    .py_2()
                    .gap_3()
                    .cursor_pointer()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .when(current, |b| b.bg(rgb(t.selected)))
                    .when(selected, |b| b.border_color(rgb(t.accent)))
                    .when(!current, |b| b.hover(move |b| b.bg(rgb(t.hover))))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(34.))
                            .rounded_lg()
                            .bg(rgb(if current { t.primary } else { t.surface }))
                            .child(icon.draw(19.).text_color(rgb(if current {
                                t.page
                            } else {
                                t.muted
                            }))),
                    )
                    .child(
                        column()
                            .flex_1()
                            .child(div().font_weight(FontWeight::MEDIUM).child(name))
                            .child(
                                t.muted(self.t(help))
                                    .text_size(px(13.))
                                    .line_height(px(18.)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(16.))
                            .text_color(rgb(t.accent))
                            .when(current, |b| {
                                b.child(Icon::Check.draw(16.).text_color(rgb(t.accent)))
                            }),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.active != session {
                            return;
                        }
                        let Some(i) = session else { return };
                        s.chats.get_mut(&i).unwrap().select_mode(mode);
                        s.refocus = true;
                        cx.notify();
                    })),
            );
        }
        rows
    }

    pub(super) fn messages(&self, c: &Chat, cx: &Context<Self>) -> AnyElement {
        let t = self.theme;
        let files = c.background_panel() == Panel::Files;
        let state = if files {
            c.files.state.clone()
        } else {
            c.list.clone()
        };
        if state.item_count() == 0 {
            let viewport = div()
                .id("empty-panel")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll();
            let mut empty = column()
                .min_h_full()
                .py_3()
                .items_center()
                .justify_center()
                .gap_3()
                .px_5();
            if files {
                empty = empty
                    .child(Icon::Files.draw(28.))
                    .child(heading(self.t(Key::NoChanges)))
                    .child(t.muted(self.t(Key::ChangesHint)));
            } else if c.mode_cursor.is_none() {
                empty = empty.child(
                    column()
                        .w_full()
                        .max_w(px(536.))
                        .gap_4()
                        .child(
                            column()
                                .gap_1()
                                .child(heading(self.t(Key::Start)))
                                .child(t.muted(self.t(Key::StartHint)).text_size(px(14.))),
                        )
                        .child(self.modes(c, cx)),
                );
            }
            return viewport.child(empty).into_any_element();
        }
        let view = cx.weak_entity();
        let i = self.active.unwrap();
        let style = TranscriptContext {
            chat: i,
            panel: c.panel,
            theme: t,
            lang: self.lang,
        };
        list(state.clone(), move |index, _, cx| {
            let Some(entity) = view.upgrade() else {
                return div().into_any_element();
            };
            let Some(c) = entity.read(cx).chats.get(&i) else {
                return div().into_any_element();
            };
            let history = &c.frame.history;
            if files {
                return c
                    .files
                    .render(index, &history.files, &c.changes, view.clone(), style);
            }
            match c.activity.item(&c.frame, index) {
                Item::Row(raw) => {
                    let Some(row) = Activity::row(&c.frame, raw) else {
                        return div().into_any_element();
                    };
                    if row.running && matches!(row.kind, RowKind::Thinking(_)) {
                        return transcript::thinking_preview(&row.body, style);
                    }
                    let target = view.clone();
                    div()
                        .w_full()
                        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                            let _ = target.update(cx, |s, cx| {
                                if let Some(chat) = style.current(s) {
                                    chat.reading.clear_selection();
                                    s.show_menu(ev.position, menu::Subject::Message(raw));
                                    cx.notify();
                                }
                            });
                        })
                        .child(c.reading.row(
                            raw,
                            row,
                            index,
                            view.clone(),
                            style,
                            c.idle() && !entity.read(cx).branching,
                        ))
                        .into_any_element()
                }
                Item::Summary {
                    first,
                    duration_ms,
                    thoughts,
                    messages,
                    tools,
                    failed,
                    open,
                } => {
                    let label =
                        Caption::Process(thoughts, tools, messages, failed).render(style.lang);
                    let toggle = view.clone();
                    div()
                        .px_6()
                        .py_1()
                        .child(
                            t.control(("process", first))
                                .justify_start()
                                .w_full()
                                .gap_1()
                                .text_size(px(14.))
                                .text_color(rgb(t.muted))
                                .aria_label(label)
                                .aria_expanded(open)
                                .child(Activity::title(duration_ms, style.lang))
                                .child(if open { Icon::Down } else { Icon::Forward }.draw(16.))
                                .on_click(move |_, _, cx| {
                                    let _ = toggle.update(cx, |app, cx| {
                                        if let Some(chat) = style.current(app) {
                                            chat.activity.toggle(
                                                first,
                                                &chat.frame.history.rows,
                                                &chat.list,
                                            );
                                            cx.notify();
                                        }
                                    });
                                }),
                        )
                        .child(div().w_full().h(px(1.)).bg(rgb(t.line)))
                        .into_any_element()
                }
            }
        })
        .flex_1()
        .w_full()
        .into_any_element()
    }

    fn request(&self, c: &Chat, p: &crate::model::Prompt, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        // Reserve room for multiline answers and diagnostics at minimum height.
        let limit = (w.viewport_size().height * 0.5 - px(238.)).clamp(px(52.), px(112.));
        let mut choices = column()
            .flex_shrink_0()
            .id("options")
            .track_scroll(&c.prompt.options)
            .max_h(limit)
            .overflow_y_scroll()
            .gap_1();
        for (j, (label, response)) in p.options.iter().enumerate() {
            let answer = response.clone();
            let id = p.id;
            let session = self.active;
            choices = choices.child(
                bar()
                    .id(("option", j))
                    .role(Role::Button)
                    .aria_selected(c.prompt.selected == Some(j))
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .text_size(px(13.))
                    .hover(move |s| s.bg(rgb(t.hover)))
                    .when(c.prompt.selected == Some(j), |b| {
                        b.bg(rgb(t.bubble)).text_color(rgb(t.accent))
                    })
                    .child(div().w(px(16.)).when(c.prompt.selected == Some(j), |d| {
                        d.child(Icon::Check.draw(15.).text_color(rgb(t.ink)))
                    }))
                    .child(div().flex_1().child(label.render(self.lang)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.active != session {
                            return;
                        }
                        let c = s.chats.get_mut(&session.unwrap()).unwrap();
                        if c.pending().is_some_and(|p| p.id == id) {
                            c.respond(answer.clone());
                            s.refocus = true;
                            cx.notify()
                        }
                    })),
            );
        }
        column()
            .rounded(px(13.))
            .border_1()
            .border_color(rgb(t.line))
            .p_2()
            .gap_1()
            .child(
                bar()
                    .px_2()
                    .child(
                        div()
                            .text_color(rgb(t.accent))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.t(if p.free {
                                Key::AskQuestion
                            } else {
                                Key::Review
                            })),
                    )
                    .child(div().flex_1())
                    .child(t.muted(self.t(Key::Options))),
            )
            .when(p.free, |card| {
                // Keep the question visible even while reading earlier messages.
                let row = Row::new(RowKind::Question(vec![]), p.text.render(self.lang));
                let style = TranscriptContext {
                    chat: self.active.unwrap(),
                    panel: Panel::Chat,
                    lang: self.lang,
                    theme: t,
                };
                card.child(
                    div()
                        .id("question")
                        .track_scroll(&c.prompt.question)
                        .max_h(limit)
                        .overflow_y_scroll()
                        .child(c.reading.row(
                            c.frame.history.rows.len() + c.frame.live.len(),
                            &row,
                            c.list.item_count(),
                            cx.weak_entity(),
                            style,
                            false,
                        )),
                )
            })
            .when(!p.free, |card| {
                card.child(
                    div()
                        .id("question")
                        .track_scroll(&c.prompt.question)
                        .max_h(limit.min(px(86.)))
                        .overflow_y_scroll()
                        .px_2()
                        .child(p.text.render(self.lang)),
                )
            })
            .child(div().h(px(1.)).mx_2().my_1().bg(rgb(t.line)))
            .child(choices)
            .when(p.free, |b| b.child(t.muted(self.t(Key::FreeAnswer)).px_2()))
    }

    fn mention_list(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let id = self.active.unwrap();
        let m = &c.composer.mentions;
        let mut menu = column()
            .p_1()
            .bg(rgb(t.page))
            .border_1()
            .border_color(rgb(t.line))
            .rounded_lg()
            .shadow_sm();
        if m.matches.is_empty() {
            return menu.child(
                t.muted(self.t(if m.loading {
                    Key::FindingFiles
                } else {
                    Key::NoFiles
                }))
                .px_2()
                .py_1(),
            );
        }
        for (i, path) in m.matches.iter().enumerate() {
            let chosen = path.clone();
            let icon = if path.ends_with('/') {
                Icon::Folder
            } else {
                Icon::Files
            };
            menu = menu.child(
                t.nav(("mention", i), icon, path.clone())
                    .when(m.selected == i, |row| {
                        row.bg(rgb(t.bubble)).text_color(rgb(t.accent))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.fill_mention(id, &chosen, w, cx))),
            );
        }
        menu.child(t.muted(self.t(Key::MentionKeys)).px_2().py_1())
    }

    fn image_strip(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let id = self.active.unwrap();
        bar().gap_2().children(
            c.composer
                .images
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, image)| {
                    let preview = image.clone();
                    let tile = div()
                        .id(("preview", i))
                        .role(Role::Button)
                        .aria_label(self.t(Key::Image))
                        .cursor_pointer()
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if s.active == Some(id) {
                                s.preview = Some(preview.clone());
                                cx.notify();
                            }
                        }))
                        .child(images::picture(image, false, self.lang).size(px(64.)));
                    let remove = self
                        .theme
                        .control(("remove-image", i))
                        .aria_label(self.t(Key::RemoveImage))
                        .px_2()
                        .child(Icon::Close.draw(15.))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(chat) = s.chats.get_mut(&id)
                                && i < chat.composer.images.len()
                            {
                                chat.composer.images.remove(i);
                                cx.notify();
                            }
                        }));
                    column().items_center().child(tile).child(remove)
                }),
        )
    }

    pub(super) fn composer(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let session = self.active;
        let levels = &c.frame.levels;
        let phase = &levels.phase;
        let pending = c.pending();
        let mut footer = column().px_6().pb_3().pt_2().gap_2().flex_shrink_0();
        if !c.frame.plugin_status.is_empty() {
            footer = footer.child(
                div()
                    .text_sm()
                    .truncate()
                    .child(oven_app::workflow_label(&c.frame.plugin_status)),
            );
        }
        if pending.is_none() && c.composer.images.is_empty() {
            if let Some(review) = &c.frame.plugin_review {
                let mut buttons = bar().gap_2().child(self.action(
                    "plugins-close",
                    "Close",
                    false,
                    cx,
                    |chat, _| {
                        chat.command(oven_app::Command::Submit {
                            input: oven_app::Input::Slash {
                                name: "plugins".into(),
                                args: "close".into(),
                            },
                        });
                    },
                ));
                if let Some(action) = review.action.clone() {
                    let label = if action.starts_with("enable ") {
                        "Approve and enable"
                    } else {
                        "Disable"
                    };
                    buttons = buttons.child(self.action(
                        "plugins-confirm",
                        label,
                        true,
                        cx,
                        move |chat, _| {
                            chat.command(oven_app::Command::Submit {
                                input: oven_app::Input::Slash {
                                    name: "plugins".into(),
                                    args: action.clone(),
                                },
                            });
                        },
                    ));
                }
                let mut panel = column()
                    .id("plugin-inspector")
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .gap_1()
                    .p_2()
                    .bg(rgb(t.page));
                if review.action.is_none() {
                    for (i, plugin) in c.frame.plugins.iter().enumerate() {
                        let id = plugin.id.clone();
                        panel = panel.child(self.action(
                            ("plugin-inspect", i),
                            format!("Inspect {id}"),
                            false,
                            cx,
                            move |chat, _| {
                                chat.command(oven_app::Command::Submit {
                                    input: oven_app::Input::Slash {
                                        name: "plugins".into(),
                                        args: format!("inspect {id}"),
                                    },
                                });
                            },
                        ));
                    }
                }
                footer = footer
                    .child(panel.child(div().text_sm().child(review.text.clone())))
                    .child(buttons);
            } else if let Some(prefix) = c.composer.draft.read(cx).text.strip_prefix('/')
                && !prefix.contains(char::is_whitespace)
            {
                let entries = std::iter::once("plugins")
                    .chain(
                        c.frame
                            .bundled_commands
                            .iter()
                            .map(|(name, _)| name.as_str()),
                    )
                    .chain(
                        c.frame
                            .plugins
                            .iter()
                            .flat_map(|p| p.commands.iter().map(|(name, _)| name.as_str())),
                    );
                for (i, name) in entries
                    .filter(|n| n.starts_with(prefix))
                    .take(5)
                    .enumerate()
                {
                    let command = format!("/{name}");
                    footer = footer.child(self.action(
                        ("plugin-command", i),
                        command.clone(),
                        false,
                        cx,
                        move |chat, cx| {
                            chat.composer
                                .draft
                                .update(cx, |field, cx| field.set(format!("{command} "), cx));
                        },
                    ));
                }
            }
        }
        if !c.list.is_following_tail()
            && c.list.item_count() > 0
            && !pending.is_some_and(|p| p.free)
        {
            footer = footer.child(
                bar().justify_center().child(
                    self.action("latest", self.t(Key::Latest), false, cx, |c, _| {
                        c.list.set_follow_mode(FollowMode::Tail)
                    })
                    .bg(rgb(t.faint))
                    .child(Icon::Down.draw(14.)),
                ),
            );
        }
        if pending.is_none() && c.mode_cursor.is_none() && c.composer.mentions.open() {
            footer = footer.child(self.mention_list(c, cx));
        }
        if c.mode_cursor.is_some() {
            footer = footer.child(self.modes(c, cx).shadow_sm());
        }
        if pending.is_none() && c.mode_cursor.is_none() && !c.composer.mentions.open() {
            footer = footer.children(self.progress(c, cx));
        }
        let (mode, icon, _) = mode_info(c.frame.levels.mode);
        let mut controls = bar().gap_1();
        if pending.is_none() {
            controls = controls.child(
                t.control("add-image")
                    .px_2()
                    .aria_label(self.t(Key::Image))
                    .child(Icon::Image.draw(17.).text_color(rgb(t.muted)))
                    .child(self.t(Key::Image))
                    .on_click(cx.listener(|s, _, _, cx| s.choose_images(cx))),
            );
        }
        if phase.is_idle() {
            controls = controls
                .child(
                    t.control("mode")
                        .aria_label(mode.clone())
                        .aria_expanded(c.mode_cursor.is_some())
                        .px_2()
                        .gap_1()
                        .bg(rgb(t.selected))
                        .text_color(rgb(t.accent))
                        .child(icon.draw(16.).text_color(rgb(t.accent)))
                        .child(mode)
                        .child(
                            if c.mode_cursor.is_some() {
                                Icon::Up
                            } else {
                                Icon::Down
                            }
                            .draw(13.),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if s.active != session {
                                return;
                            }
                            let Some(i) = session else { return };
                            let c = s.chats.get_mut(&i).unwrap();
                            c.mode_cursor = if c.mode_cursor.is_some() {
                                None
                            } else {
                                c.frame.modes.iter().position(|m| m == &c.frame.levels.mode)
                            };
                            s.refocus = true;
                            cx.notify()
                        })),
                )
                .child(
                    self.panel_button(
                        "model",
                        if c.frame.levels.model.is_empty() {
                            self.t(Key::Models).to_owned()
                        } else {
                            c.frame.levels.model.clone()
                        },
                        Panel::Models,
                        cx,
                    )
                    .flex_shrink(1.)
                    .min_w_0()
                    .max_w(px(260.))
                    .px_2()
                    .text_color(rgb(t.muted))
                    .child(Icon::Down.draw(13.)),
                );
        }
        controls = controls.child(div().flex_1());
        if let Some(request) = pending.filter(|p| p.free).map(|p| p.id) {
            controls = controls.child(
                self.action("answer", self.t(Key::Answer), true, cx, move |c, cx| {
                    if c.panel == Panel::Chat && c.pending().is_some_and(|p| p.id == request) {
                        c.send(cx)
                    }
                })
                .child(Icon::Send.draw(16.).text_color(rgb(t.page))),
            );
        }
        // Keep one fixed slot at the trailing edge, including while a request is pending.
        if phase.is_idle() {
            let setup = levels.provider.needs_setup();
            let label = self.t(if setup { Key::Providers } else { Key::Send });
            let send = if c.can_submit_message(cx) {
                self.action("send", label, true, cx, Chat::send)
                    .when(!setup, |b| {
                        b.w(px(88.))
                            .child(Icon::Send.draw(16.).text_color(rgb(t.page)))
                    })
            } else {
                bar()
                    .id("send")
                    .h(px(34.))
                    .when(!setup, |b| b.w(px(88.)))
                    .when(setup, |b| b.px_3())
                    .justify_center()
                    .rounded(px(8.))
                    .bg(rgb(t.selected))
                    .text_color(rgb(t.muted))
                    .text_size(px(13.))
                    .child(label)
                    .when(!setup, |b| {
                        b.child(Icon::Send.draw(16.).text_color(rgb(t.muted)))
                    })
            };
            controls = controls.child(send);
        } else if phase.is_active() {
            controls = controls.child(
                self.action("cancel", self.t(Key::Stop), false, cx, |c, _| c.cancel())
                    .w(px(88.))
                    .bg(rgb(t.removed))
                    .text_color(rgb(t.bad))
                    .child(Icon::Stop.draw(16.).text_color(rgb(t.bad))),
            );
        }
        let input = if pending.is_some() {
            &c.prompt.answer
        } else {
            &c.composer.draft
        };
        let focused = pending.is_none_or(|p| p.free) && input.read(cx).focus.is_focused(w);
        footer
            .child(
                column()
                    .rounded(px(16.))
                    .bg(rgb(t.page))
                    .border_1()
                    .border_color(rgb(if focused { t.accent } else { t.line }))
                    .shadow_sm()
                    .p_3()
                    .pb_2()
                    .gap_2()
                    .when_some(pending, |card, p| card.child(self.request(c, p, w, cx)))
                    .id("image-drop")
                    .when(pending.is_none(), |card| {
                        card.on_drop(cx.listener(|s, paths: &ExternalPaths, _, cx| {
                            s.attach_paths(paths.paths().to_vec(), cx)
                        }))
                        .when(c.composer.importing, |card| {
                            card.child(self.t(Key::Importing))
                        })
                        .when(!c.composer.images.is_empty(), |card| {
                            card.child(self.image_strip(c, cx))
                        })
                    })
                    .when(pending.is_none_or(|p| p.free), |card| {
                        card.child(
                            div()
                                .px_1()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|s, _, _, cx| {
                                        if let Some(i) = s.active
                                            && s.chats
                                                .get_mut(&i)
                                                .unwrap()
                                                .mode_cursor
                                                .take()
                                                .is_some()
                                        {
                                            cx.notify()
                                        }
                                    }),
                                )
                                .child(input.clone()),
                        )
                    })
                    .child(controls.border_t_1().border_color(rgb(t.line)).pt_2()),
            )
            .child(
                bar()
                    .px_1()
                    .flex_wrap()
                    .justify_between()
                    .child(t.muted(self.lang.token_usage(
                        c.frame.response.map_or(levels.last_turn_usage, |r| r.usage),
                        levels.context_window,
                        c.frame.response.map_or(0, |r| r.provider_ms),
                    )))
                    .child(
                        t.muted(self.t(Key::Keys))
                            .when(!phase.is_idle() || levels.provider.needs_setup(), |b| {
                                b.invisible()
                            }),
                    ),
            )
    }
}
