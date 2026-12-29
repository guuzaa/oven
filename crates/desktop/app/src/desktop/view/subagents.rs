use super::{
    Desktop, Field, Key, LocalSessionId, Panel, Session, bar, column, sidebar::SessionRow,
    tree_guide, ui,
};
use crate::ui::Scrollable;
use gpui::{
    AnyElement, Context, Div, ScrollHandle, SharedString, Window, div, prelude::*, px, relative,
    rgb,
};
use oven_app::{AgentId, Command, NodeInfo, NodeStatus};
use ui::Icon;

fn status_key(status: &NodeStatus) -> Key {
    match status {
        NodeStatus::Pending => Key::Queued,
        NodeStatus::Running { .. } => Key::Running,
        NodeStatus::Completed => Key::TodoDone,
        NodeStatus::Failed { .. } => Key::Failed,
        NodeStatus::Cancelled => Key::TodoCancelled,
    }
}

impl Desktop {
    fn open_child(&mut self, session: LocalSessionId, id: AgentId, cx: &mut Context<Self>) {
        self.activate(session, cx);
        let Some(c) = self.sessions.get_mut(&session) else {
            return;
        };
        if c.pending().is_some() || !c.frame.levels.subagents.iter().any(|n| n.id == id) {
            return;
        }
        c.switch_panel(Panel::Session);
        c.child_drafts.entry(id).or_insert_with(|| {
            let field = Field::new(Key::SubagentHint, false, cx);
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        });
        c.child = Some(id);
        c.child_scroll = ScrollHandle::new();
        c.child_scroll.scroll_to_bottom();
        self.sidebar.revision += 1;
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn child_rows<'a>(
        &'a self,
        id: LocalSessionId,
        parent: SessionRow,
        cx: &'a Context<Self>,
    ) -> impl Iterator<Item = AnyElement> + 'a {
        let session = &self.sessions[&id];
        let nodes = &session.frame.levels.subagents;
        nodes
            .iter()
            .enumerate()
            .take_while(move |_| !session.children_folded)
            .map(move |(i, node)| self.child_row(id, node, parent, i + 1 == nodes.len(), cx))
    }

    fn child_row(
        &self,
        session: LocalSessionId,
        node: &NodeInfo,
        parent: SessionRow,
        last: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.sidebar_theme();
        let id = node.id;
        let selected = self.active == Some(session)
            && self.sessions[&session].child == Some(id)
            && !self.in_settings();
        let status = self.t(status_key(&node.status));
        let title = SharedString::from(format!("{} · {}", node.name, node.label));
        let label = SharedString::from(format!("{title} · {status}"));
        let color = if matches!(node.status, NodeStatus::Failed { .. }) {
            t.bad
        } else {
            t.muted
        };
        // Align the branch with its parent's expand button, including the
        // additional indent and chat icon when the parent is a side chat.
        let left = if matches!(parent, SessionRow::Side { .. }) {
            77.
        } else {
            41.
        };
        t.control(("subagent", id.0))
            .debug_selector(move || format!("subagent-row-{}", id.0))
            .aria_label(label.clone())
            .aria_selected(selected)
            .tooltip(ui::hint(
                t,
                if matches!(node.status, NodeStatus::Completed) {
                    title.clone()
                } else {
                    label
                },
            ))
            .pl(px(left + 15.))
            .pr_2()
            .gap_1()
            .when(selected, |row| row.bg(rgb(t.selected)))
            .text_color(rgb(if selected { t.ink } else { t.muted }))
            .children(parent.trunk(t))
            .when(
                matches!(parent, SessionRow::Side { last: false, .. }),
                |row| row.child(tree_guide(t, false, false, None, "").left(px(34.))),
            )
            .child(
                tree_guide(
                    t,
                    selected,
                    last,
                    Some(relative(0.5).into()),
                    "subagent-tree-end",
                )
                .left(px(left)),
            )
            .child(Icon::Bot.draw(14.))
            .child(div().flex_1().min_w_0().truncate().child(t.marquee(title)))
            .map(|row| match node.status {
                NodeStatus::Running { .. } => row.child(self.answer_spinner()),
                NodeStatus::Completed => row,
                _ => row.child(t.muted(status).text_color(rgb(color)).flex_shrink_0()),
            })
            .on_click(cx.listener(move |s, _, _, cx| s.open_child(session, id, cx)))
            .into_any_element()
    }

    pub(super) fn child_conversation(
        &self,
        session: &Session,
        node: &NodeInfo,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let id = node.id;
        let dialog = &node.dialog;
        let active = node.status.is_active();
        let field = session.composer_field();
        let draft = field.read(cx);
        let enabled = !session.read_only() && !draft.text.trim().is_empty() && !draft.composing();
        let mut header = bar()
            .gap_2()
            .child(
                t.icon_button("child-back", self.t(Key::Back), Icon::Back.draw(17.))
                    .debug_selector(|| "child-back".into())
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(c) = s.active_session_mut() {
                            c.child = None;
                        }
                        s.sidebar.revision += 1;
                        s.refocus = true;
                        cx.notify();
                    })),
            )
            .child(Icon::Bot.draw(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("{} · {}", node.name, node.label)),
            )
            .when(!matches!(node.status, NodeStatus::Completed), |row| {
                row.child(t.muted(self.t(status_key(&node.status))))
            });
        if active && !session.read_only() {
            header = header.child(self.action(
                "child-stop",
                self.t(Key::Stop),
                false,
                cx,
                move |c, _| {
                    c.command(Command::StopSubagent { id });
                },
            ));
        }
        let mut meta = dialog.model.clone();
        if let Some(effort) = dialog.reasoning_effort {
            meta.push_str(&format!(" · {effort}"));
        }
        meta.push_str(&format!(
            " · {} {} · {} {}",
            self.t(Key::Steps),
            node.steps,
            self.t(Key::TraceTools),
            node.tool_calls
        ));
        if dialog.queued > 0 {
            meta.push_str(&format!(" · {} {}", self.t(Key::Queued), dialog.queued));
        }
        let mut messages = column()
            .id(("child-conversation", id.0))
            .debug_selector(|| "child-conversation".into())
            .flex_1()
            .min_h_0()
            .scrollable_with(&session.child_scroll)
            .gap_4()
            .py_3();
        for exchange in &dialog.exchanges {
            let question = self.t(if exchange.from_user {
                Key::SubagentUser
            } else {
                Key::MainAgent
            });
            messages = messages.child(
                column()
                    .flex_shrink_0()
                    .gap_1()
                    .child(t.muted(question))
                    .child(div().child(SharedString::from(exchange.prompt.clone()))),
            );
            let answer = match &exchange.status {
                NodeStatus::Failed { error } => div().text_color(rgb(t.bad)).child(error.clone()),
                NodeStatus::Completed => div().child(SharedString::from(exchange.answer.clone())),
                NodeStatus::Cancelled => t.muted(self.t(Key::TodoCancelled)),
                _ => div().child(self.answer_spinner()),
            };
            messages = messages.child(
                column()
                    .flex_shrink_0()
                    .gap_1()
                    .child(t.muted(node.name.clone()))
                    .child(answer),
            );
        }
        let controls = bar()
            .justify_end()
            .gap_2()
            .when(session.read_only(), |b| {
                b.child(t.muted(self.t(Key::ReadOnlySession)))
            })
            .when(active && enabled, |b| {
                b.child(self.action(
                    "child-redirect",
                    self.t(Key::SubagentRedirect),
                    false,
                    cx,
                    |c, cx| c.send_child(true, cx),
                ))
            })
            .child(
                t.button(
                    "child-send",
                    self.t(if active {
                        Key::SubagentQueue
                    } else {
                        Key::Send
                    }),
                    enabled,
                )
                .debug_selector(|| "child-send".into())
                .when_else(
                    enabled,
                    |b| self.bind_action(b, cx, |c, cx| c.send_child(false, cx)),
                    |b| b.cursor_default(),
                ),
            );
        column()
            .flex_1()
            .min_h_0()
            .px_4()
            .pb_4()
            .gap_2()
            .child(header)
            .child(t.muted(meta).truncate())
            .child(messages)
            .when_some(session.error(), |b, e| b.child(self.inline_error(e, cx)))
            .child(
                t.composer_card(draft.focus.is_focused(w))
                    .child(field.clone())
                    .child(controls),
            )
    }
}
