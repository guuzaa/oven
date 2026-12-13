use super::*;
pub const INK: u32 = 0x242927;
pub const MUTED: u32 = 0x707975;
pub const ACCENT: u32 = 0x196a55;
const SURFACE: u32 = 0xf3f4f2;
const BORDER: u32 = 0xe3e7e4;
const WHITE: u32 = 0xffffff;
const SELECT: u32 = 0xe1ebe5;

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .h(px(30.))
        .px_3()
        .rounded(px(9.))
        .text_size(px(13.))
        .flex_shrink_0()
        .when(primary, |b| b.bg(rgb(ACCENT)).text_color(rgb(WHITE)))
        .hover(move |b| b.bg(rgb(if primary { 0x105443 } else { 0xe7ece9 })))
        .child(label.into())
}
fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
fn bar() -> Div {
    div().flex().items_center().gap_2().flex_shrink_0()
}
fn field(input: &Entity<Field>) -> Div {
    div()
        .bg(rgb(WHITE))
        .border_1()
        .border_color(rgb(BORDER))
        .rounded_lg()
        .p_3()
        .child(input.clone())
}
fn heading(title: &str) -> Div {
    div()
        .text_size(px(23.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title.to_owned())
}
fn muted(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .child(label.into())
}

impl Desktop {
    fn pick_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        button("project", "打开项目…", self.active.is_none())
            .on_click(cx.listener(|s, _, _, cx| s.choose(cx)))
    }
    fn sidebar(&self, cx: &Context<Self>) -> Div {
        let mut side = column()
            .w(px(234.))
            .flex_shrink_0()
            .px(px(14.))
            .py_5()
            .gap_3()
            .child(
                bar()
                    .px_2()
                    .gap_2()
                    .child(
                        div()
                            .bg(rgb(ACCENT))
                            .text_color(rgb(WHITE))
                            .rounded_lg()
                            .px_2()
                            .font_weight(FontWeight::BOLD)
                            .child("O"),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(18.))
                            .child("Oven"),
                    ),
            );
        let Some(i) = self.active else {
            return side.child(div().flex_1()).child(muted(self.tools.clone()));
        };
        let active = &self.chats[i];
        let root = active.root.clone();
        let path = root.clone();
        side = side
            .child(
                div()
                    .px_2()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .truncate()
                    .child(root.to_string_lossy().into_owned()),
            )
            .child(
                button("new", "＋   新建会话", true)
                    .on_click(cx.listener(move |s, _, _, cx| s.open(path.clone(), None, cx))),
            )
            .child(muted("打开的会话").px_2().mt_2());
        let mut rows = column()
            .id("sessions")
            .overflow_y_scroll()
            .flex_1()
            .gap(px(1.));
        for (j, c) in self.chats.iter().enumerate().rev() {
            let indicator = if c.frame.pending.is_some() {
                "◆ "
            } else if c.frame.levels.phase.is_active() {
                "● "
            } else {
                ""
            };
            let prefix = if c.root != root {
                format!(
                    "{} / ",
                    c.root.file_name().unwrap_or_default().to_string_lossy()
                )
            } else {
                String::new()
            };
            rows = rows.child(
                button(
                    ("chat", j),
                    format!("{indicator}{prefix}{}", c.title()),
                    false,
                )
                .justify_start()
                .truncate()
                .when(i == j, |b| b.bg(rgb(SELECT)).text_color(rgb(ACCENT)))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.active = Some(j);
                    s.refocus = true;
                    s.error = None;
                    cx.notify()
                })),
            );
        }
        let mut first = true;
        for (j, (id, title)) in self
            .saved
            .iter()
            .filter(|(path, _)| path == &root)
            .flat_map(|(_, entries)| entries)
            .enumerate()
        {
            if self
                .chats
                .iter()
                .any(|c| c.frame.levels.session.id.as_ref() == Some(id))
            {
                continue;
            }
            if first {
                rows = rows.child(muted("项目历史").mt_4().mb_2().px_2());
                first = false;
            }
            let id = id.clone();
            let path = root.clone();
            rows = rows.child(
                button(("saved", j), title.clone(), false)
                    .justify_start()
                    .truncate()
                    .on_click(
                        cx.listener(move |s, _, _, cx| s.open(path.clone(), Some(id.clone()), cx)),
                    ),
            );
        }
        side.child(rows)
            .child(muted(self.tools.clone()).px_2())
            .child(self.pick_button(cx).justify_start())
    }

    fn action(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        primary: bool,
        cx: &Context<Self>,
        action: impl Fn(&mut Chat, &mut App) + 'static,
    ) -> Stateful<Div> {
        let i = self.active.unwrap();
        button(id, label, primary).on_click(cx.listener(move |s, _, _, cx| {
            action(&mut s.chats[i], cx);
            s.refocus = true;
            cx.notify();
        }))
    }
    fn panel_button(
        &self,
        id: &'static str,
        title: impl Into<SharedString>,
        panel: Panel,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.action(id, title, false, cx, move |c, _| c.panel = panel)
    }
    fn setup(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let mut choices = bar();
        for name in ["deepseek", "openai", "anthropic"] {
            choices = choices.child(
                self.action(name, name, false, cx, move |c, cx| {
                    c.provider.update(cx, |f, cx| f.set(name.into(), cx))
                })
                .bg(rgb(SURFACE)),
            );
        }
        column().flex_1().items_center().justify_center().child(
            column()
                .w(px(420.))
                .gap_3()
                .child(heading("连接模型服务"))
                .child(muted("保存到 Oven 用户配置，供桌面端和命令行使用。"))
                .child(choices)
                .child(field(&c.provider))
                .child(field(&c.key))
                .child(field(&c.endpoint))
                .child(
                    bar()
                        .child(self.action("save", "保存配置", true, cx, Chat::send))
                        .child(self.panel_button("back", "返回对话", Panel::Chat, cx)),
                ),
        )
    }
    fn models(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let mut rows = column().id("choices").flex_1().overflow_y_scroll();
        for (i, m) in c.frame.levels.models.iter().enumerate() {
            let model = m.id.clone();
            rows = rows.child(
                self.action(("model", i), model.clone(), false, cx, move |c, _| {
                    c.slash("model", model.clone());
                    c.panel = Panel::Chat
                })
                .justify_start()
                .when(m.id == c.frame.levels.model, |b| b.bg(rgb(SELECT))),
            );
        }
        column()
            .flex_1()
            .gap_3()
            .p_6()
            .child(heading("选择模型"))
            .child(field(&c.model))
            .child(
                bar()
                    .child(self.action("switch", "切换模型", true, cx, Chat::send))
                    .child(self.panel_button("setup", "配置服务商", Panel::Setup, cx)),
            )
            .child(rows)
    }

    fn messages(&self, c: &Chat, cx: &Context<Self>) -> AnyElement {
        let files = c.panel == Panel::Files;
        let state = if files {
            c.files.state.clone()
        } else {
            c.list.clone()
        };
        if state.item_count() == 0 {
            return column()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .child(heading(if files {
                    "暂无文件变更"
                } else {
                    "从哪里开始？"
                }))
                .child(muted(if files {
                    "成功的文件写入和编辑会按路径汇总。"
                } else {
                    "描述任务，或切换到 plan 模式先讨论方案。"
                }))
                .into_any_element();
        }
        let view = cx.weak_entity();
        let i = self.active.unwrap();
        list(state.clone(), move |index, _, cx| {
            let Some(entity) = view.upgrade() else {
                return div().into_any_element();
            };
            let c = &entity.read(cx).chats[i];
            let history = &c.frame.history;
            if files {
                return c
                    .files
                    .render(index, &history.files, &c.changes, view.clone());
            }
            let reading = &c.reading;
            if let Some(row) = history.rows.get(index) {
                return reading.row(index, row, state.clone(), view.clone());
            }
            let live = Row {
                label: "Oven".to_owned(),
                body: c.frame.live.clone(),
                failed: false,
            };
            reading.row(index, &live, state.clone(), view.clone())
        })
        .flex_1()
        .w_full()
        .into_any_element()
    }

    fn composer(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let phase = &c.frame.levels.phase;
        let pending = c.frame.pending.as_ref();
        let mut footer = column().px_5().pb_4().pt_2().gap_2().flex_shrink_0();
        if c.list.is_scrolled_to_end() == Some(false) {
            footer = footer.child(self.action(
                "latest",
                "↓  返回最新消息",
                false,
                cx,
                |c, _| c.list.set_follow_mode(FollowMode::Tail),
            ));
        }
        if phase.is_active() {
            let label = if c.frame.progress.is_empty() {
                "执行中…"
            } else {
                &c.frame.progress
            };
            footer = footer.child(
                bar()
                    .child(muted(label.to_owned()).flex_1().truncate())
                    .child(
                        self.action("cancel", "停止   Esc", false, cx, |c, _| c.cancel())
                            .text_color(rgb(0xa4402e)),
                    ),
            );
        }
        if let Some(p) = pending {
            let mut choices = column()
                .id("options")
                .track_scroll(&c.options)
                .max_h(px(100.))
                .overflow_y_scroll()
                .gap_1();
            for (j, (label, response)) in p.options.iter().enumerate() {
                let answer = response.clone();
                let id = p.id;
                choices = choices.child(
                    div()
                        .id(("option", j))
                        .cursor_pointer()
                        .p_2()
                        .rounded_md()
                        .text_size(px(13.))
                        .hover(|s| s.bg(rgb(SELECT)))
                        .when(c.selected == Some(j), |b| b.bg(rgb(SELECT)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let c = &mut s.chats[s.active.unwrap()];
                            if c.frame.pending.as_ref().is_some_and(|p| p.id == id) {
                                c.respond(answer.clone());
                                s.refocus = true;
                                cx.notify()
                            }
                        }))
                        .child(label.clone()),
                );
            }
            footer = footer.child(
                column()
                    .bg(rgb(SURFACE))
                    .rounded_lg()
                    .p_2()
                    .gap_1()
                    .child(
                        div()
                            .id("question")
                            .max_h(px(94.))
                            .overflow_y_scroll()
                            .px_2()
                            .child(p.text.clone()),
                    )
                    .child(choices),
            );
            if !p.free {
                return footer;
            }
        }
        let mode = c.frame.levels.mode;
        let mut controls = bar()
            .child(
                self.action(
                    "mode",
                    format!("{}  ↻", mode.label()),
                    false,
                    cx,
                    move |c, _| {
                        c.command(Command::SetMode {
                            mode: mode.toggle(),
                        })
                    },
                )
                .bg(rgb(SURFACE)),
            )
            .child(
                self.panel_button(
                    "model",
                    format!("{}  ⌄", c.frame.levels.model),
                    Panel::Models,
                    cx,
                )
                .max_w(px(225.))
                .truncate(),
            )
            .child(div().flex_1());
        if phase.is_idle() || pending.is_some() {
            controls = controls.child(self.action(
                "send",
                if pending.is_some() {
                    "回答  ↑"
                } else {
                    "发送  ↑"
                },
                true,
                cx,
                Chat::send,
            ));
        }
        footer
            .child(
                column()
                    .rounded(px(16.))
                    .border_1()
                    .border_color(rgb(0xd7ddd9))
                    .p_3()
                    .gap_2()
                    .child(if pending.is_some() {
                        c.answer.clone()
                    } else {
                        c.draft.clone()
                    })
                    .child(controls),
            )
            .child(muted(
                "Enter 发送    ·    Shift + Enter 换行    ·    ↑ ↓ 选择选项",
            ))
    }
}

impl Render for Desktop {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut main = column()
            .flex_1()
            .bg(rgb(WHITE))
            .rounded(px(15.))
            .border_1()
            .border_color(rgb(BORDER))
            .overflow_hidden();
        if self.loading {
            main = main.child(muted("正在打开项目…").p_3())
        }
        if let Some(error) = &self.error {
            main = main.child(
                bar()
                    .p_3()
                    .child(div().flex_1().child(error.clone()))
                    .child(button("dismiss", "关闭", false).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.error = None;
                            cx.notify()
                        },
                    ))),
            )
        }
        if let Some(i) = self.active {
            let c = &self.chats[i];
            if self.refocus {
                self.refocus = false;
                let input = match c.panel {
                    Panel::Setup => Some(&c.provider),
                    Panel::Models => Some(&c.model),
                    Panel::Files => None,
                    Panel::Chat => match &c.frame.pending {
                        Some(p) if p.free => Some(&c.answer),
                        Some(_) => None,
                        None => Some(&c.draft),
                    },
                };
                if let Some(input) = input {
                    input.read(cx).focus.clone().focus(w, cx)
                } else {
                    self.focus.focus(w, cx)
                }
            }
            let mut head = bar()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(rgb(BORDER))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(c.title()),
                );
            if c.panel == Panel::Chat {
                head = head
                    .child(self.panel_button(
                        "files",
                        format!("文件变更  {}", c.frame.history.files.len()),
                        Panel::Files,
                        cx,
                    ))
                    .child(self.panel_button("config", "模型设置", Panel::Setup, cx))
            } else {
                head = head.child(self.panel_button("close", "返回对话   Esc", Panel::Chat, cx))
            }
            main = main.child(head);
            if let Some(error) = &c.frame.error {
                let mut alert = bar()
                    .px_4()
                    .py_2()
                    .bg(rgb(0xfff3ec))
                    .text_color(rgb(0x9b4229))
                    .child(
                        div()
                            .id("issue")
                            .flex_1()
                            .overflow_y_scroll()
                            .max_h(px(68.))
                            .child(error.clone()),
                    );
                if !c.last.is_empty() && c.panel == Panel::Chat && c.draft.read(cx).text.is_empty()
                {
                    alert =
                        alert.child(self.action("retry", "恢复输入", false, cx, |c, cx| {
                            c.draft.update(cx, |f, cx| f.set(c.last.clone(), cx))
                        }));
                }
                main =
                    main.child(alert.child(
                        self.action("clear", "关闭", false, cx, |c, _| c.frame.error = None),
                    ));
            } else if let Some((text, time)) = &c.frame.notice
                && time.elapsed() < Duration::from_secs(4)
            {
                main = main.child(muted(text.clone()).truncate().px_4().py_1())
            }
            main = match c.panel {
                Panel::Setup => main.child(self.setup(c, cx)),
                Panel::Models => main.child(self.models(c, cx)),
                Panel::Files => main.child(self.messages(c, cx)),
                Panel::Chat => main.child(self.messages(c, cx)).child(self.composer(c, cx)),
            };
        } else {
            main = main.child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .child(heading("选择一个项目"))
                    .child(muted("Oven 将在所选目录中读取文件、执行命令和保存变更。"))
                    .child(self.pick_button(cx)),
            );
        }
        div()
            .size_full()
            .flex()
            .bg(rgb(SURFACE))
            .text_color(rgb(INK))
            .text_size(px(14.))
            .py_2()
            .pr_2()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(self.sidebar(cx))
            .child(main)
    }
}
