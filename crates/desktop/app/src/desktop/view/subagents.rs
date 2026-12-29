use super::{
    Desktop, Icon, Key, LocalSessionId, Panel, Session, Tool, bar, branch_arrow, column,
    transcript::{BUBBLE_WIDTH, read_only},
    ui,
};
use crate::desktop::session::agents::finished;
use crate::ui::Scrollable;
use gpui::{App, Context, Div, SharedString, Stateful, Window, div, prelude::*, px, relative, rgb};
use oven_app::{AgentId, Command, NodeInfo, NodeStatus};

const LIST_FRACTION: f32 = 0.32;

fn status_key(status: &NodeStatus) -> Key {
    match status {
        NodeStatus::Pending => Key::Queued,
        NodeStatus::Running { .. } => Key::TodoActive,
        NodeStatus::Completed => Key::TodoDone,
        NodeStatus::Failed { .. } => Key::Failed,
        NodeStatus::Cancelled => Key::TodoCancelled,
    }
}

#[derive(Default, PartialEq)]
pub(super) struct Counts {
    total: usize,
    active: usize,
    failed: usize,
}

impl Counts {
    pub(super) fn new(c: &Session) -> Self {
        let mut counts = Self::default();
        for node in c.frame.levels.subagents.iter() {
            counts.total += 1;
            counts.active += usize::from(node.status.is_active());
            counts.failed += usize::from(matches!(node.status, NodeStatus::Failed { .. }));
        }
        counts
    }
}

impl Desktop {
    pub(in crate::desktop) fn open_child(
        &mut self,
        session: LocalSessionId,
        id: AgentId,
        cx: &mut Context<Self>,
    ) {
        if self.reading_id() != Some(session)
            || !self
                .sessions
                .get_mut(&session)
                .is_some_and(|c| c.select_child(Some(id), cx))
        {
            return;
        }
        if self.active != Some(session) {
            self.activate(session, cx);
        }
        let c = self.sessions.get_mut(&session).unwrap();
        c.switch_panel(Panel::Session);
        let opening = !c.dock.open;
        c.dock.select(Some(Tool::Subagents));
        self.workbench_return = Some(c.dock.target(cx).downgrade());
        self.refocus = true;
        if opening {
            self.remember_layout(cx, |layout| layout.workbench_open = true);
        }
        cx.notify();
    }

    pub(super) fn agent_button(&self, c: &Session, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let Counts {
            total,
            active,
            failed,
        } = Counts::new(c);
        let label = format!(
            "{} {total} · {} {active} · {} {failed}",
            self.t(Key::Subagents),
            self.t(Key::TodoActive),
            self.t(Key::Failed)
        );
        t.control("open-subagents")
            .debug_selector(|| "open-subagents".into())
            .aria_label(label.clone())
            .tooltip(ui::hint(t, label))
            .px_2()
            .gap_1()
            .flex_shrink_0()
            .child(Icon::Bot.draw(15.).text_color(rgb(t.muted)))
            .child(t.muted(total.to_string()))
            .when(active > 0, |b| {
                b.child(
                    self.answer_spinner()
                        .debug_selector(|| "subagents-active".into()),
                )
                .child(t.muted(active.to_string()))
            })
            .when(failed > 0, |b| {
                b.child(
                    t.muted(format!("{} {failed}", self.t(Key::Failed)))
                        .debug_selector(|| "subagents-failed".into())
                        .text_color(rgb(t.bad)),
                )
            })
            .on_click(cx.listener(|s, _, w, cx| s.select_tool(Some(Tool::Subagents), w, cx)))
    }

    fn child_row(
        &self,
        session: LocalSessionId,
        node: &NodeInfo,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let id = node.id;
        let selected = self.sessions[&session].dock.agents.selected == Some(id);
        let status = self.t(status_key(&node.status));
        let title = format!("{} · {}", node.name, node.label);
        let label = format!("{title} · {status}");
        let color = if matches!(node.status, NodeStatus::Failed { .. }) {
            t.bad
        } else {
            t.muted
        };
        t.control(("subagent", id.0))
            .debug_selector(move || format!("subagent-row-{}", id.0))
            .aria_label(label.clone())
            .aria_selected(selected)
            .tooltip(ui::hint(t, label))
            .flex_shrink_0()
            .px_2()
            .gap_2()
            .when(selected, |row| row.bg(rgb(t.selected)))
            .text_color(rgb(if selected { t.ink } else { t.muted }))
            .child(Icon::Bot.draw(14.))
            .child(div().flex_1().min_w_0().truncate().child(t.marquee(title)))
            .when_else(
                matches!(node.status, NodeStatus::Running { .. }),
                |row| row.child(self.answer_spinner()),
                |row| row.child(t.muted(status).text_color(rgb(color)).flex_shrink_0()),
            )
            .on_click(cx.listener(move |s, _, _, cx| s.open_child(session, id, cx)))
    }

    fn agent_list(&self, c: &Session, cx: &Context<Self>) -> impl IntoElement + use<> {
        let session = self.active.unwrap();
        let t = self.theme;
        let agents = &c.dock.agents;
        let rows = c.child_rows_by_status();
        let (priority, done) = rows.split_at(rows.partition_point(|n| !finished(n)));
        let render = |node: &&NodeInfo| self.child_row(session, node, cx);
        let mut list = column()
            .id("subagent-list")
            .debug_selector(|| "subagent-list".into())
            .max_h(relative(LIST_FRACTION))
            .flex_shrink_0()
            .scrollable_with(&agents.list)
            .gap_1()
            .children(priority.iter().map(render));
        if !done.is_empty() {
            let expanded = !agents.folded;
            let label = format!("{} · {}", self.t(Key::FinishedSubagents), done.len());
            list = list.child(
                t.control("toggle-completed-subagents")
                    .debug_selector(|| "toggle-completed-subagents".into())
                    .aria_expanded(expanded)
                    .aria_label(label.clone())
                    .flex_shrink_0()
                    .justify_start()
                    .px_2()
                    .gap_2()
                    .child(branch_arrow(t.muted, 14., expanded))
                    .child(t.muted(label))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(c) = s.sessions.get_mut(&session) {
                            c.dock.agents.folded = expanded;
                            cx.notify();
                        }
                    })),
            );
            if expanded {
                list = list.children(done.iter().map(render));
            }
        }
        list
    }

    pub(super) fn subagent_panel(&self, c: &Session, w: &Window, cx: &Context<Self>) -> Div {
        let Some(node) = c.selected_child() else {
            return self
                .empty_panel(Icon::Bot, Key::NoSubagents, Key::NoSubagentsHint)
                .px_3();
        };
        let t = self.theme;
        let id = node.id;
        let dialog = &node.dialog;
        let active = node.status.is_active();
        let draft = &c.dock.agents.views[&id].draft;
        let title = format!("{} · {}", node.name, node.label);
        let mut header = bar()
            .gap_2()
            .child(div().flex_1().min_w_0().truncate().child(t.marquee(title)))
            .child(t.muted(self.t(status_key(&node.status))).flex_shrink_0());
        if active && !c.read_only() {
            header = header.child(self.child_button(
                node,
                "child-stop",
                Key::Stop,
                false,
                cx,
                move |s, _| {
                    s.command(Command::StopSubagent { id });
                },
            ));
        }
        let mut meta = dialog.model.clone();
        if let Some(effort) = dialog.reasoning_effort {
            meta.push_str(&format!(" · {effort}"));
        }
        if !meta.is_empty() {
            meta.push_str(" · ");
        }
        meta.push_str(&format!(
            "{} {} · {} {}",
            self.t(Key::Steps),
            node.steps,
            self.t(Key::TraceTools),
            node.tool_calls
        ));
        if dialog.queued > 0 {
            meta.push_str(&format!(" · {} {}", self.t(Key::Queued), dialog.queued));
        }
        column()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .px_3()
            .pb_3()
            .gap_2()
            .child(self.agent_list(c, cx))
            .child(div().h(px(1.)).bg(rgb(t.line)))
            .child(
                column()
                    .flex_shrink_0()
                    .child(header)
                    .child(t.muted_marquee(meta).truncate()),
            )
            .child(
                div().flex_1().min_h_0().overflow_hidden().child(
                    self.regions
                        .agent_messages
                        .element(self, w, cx, div().size_full()),
                ),
            )
            .child(
                t.composer_card(draft.read(cx).focus.is_focused(w))
                    .id(("agent-composer", draft.entity_id()))
                    .flex_shrink_0()
                    .child(
                        div()
                            .debug_selector(|| "child-draft".into())
                            .child(draft.clone()),
                    )
                    .child(self.child_controls(c, node, cx)),
            )
    }

    pub(super) fn child_messages(&self, c: &Session) -> impl IntoElement + use<> {
        let t = self.theme;
        let node = c.selected_child().unwrap();
        let view = &c.dock.agents.views[&node.id];
        let mut messages = column()
            .id(("child-conversation", view.draft.entity_id()))
            .debug_selector(|| "child-conversation".into())
            .size_full()
            .scrollable_with(&view.scroll)
            .gap_4()
            .py_2();
        for exchange in &node.dialog.exchanges {
            let question = self.t(if exchange.from_user {
                Key::SubagentUser
            } else {
                Key::MainAgent
            });
            messages = messages.child(
                column()
                    .flex_shrink_0()
                    .gap_1()
                    .items_end()
                    .child(t.muted(question))
                    .child(
                        t.user_bubble()
                            .max_w(relative(BUBBLE_WIDTH))
                            .child(SharedString::from(exchange.prompt.clone())),
                    ),
            );
            let answer = match &exchange.status {
                NodeStatus::Failed { error } => div().text_color(rgb(t.bad)).child(error.clone()),
                NodeStatus::Completed => read_only::agent_answer(&exchange.answer, t)
                    .text_size(px(t.session_size))
                    .line_height(px(t.session_size + 10.)),
                NodeStatus::Running { .. } => div().child(self.answer_spinner()),
                other => t.muted(self.t(status_key(other))),
            };
            messages = messages.child(
                column()
                    .flex_shrink_0()
                    .gap_1()
                    .child(t.muted(node.name.clone()))
                    .child(answer),
            );
        }
        messages
    }

    fn child_button(
        &self,
        node: &NodeInfo,
        selector: &'static str,
        label: Key,
        primary: bool,
        cx: &Context<Self>,
        action: impl Fn(&mut Session, &mut App) + 'static,
    ) -> Stateful<Div> {
        let session = self.active.unwrap();
        let id = node.id;
        let active = node.status.is_active();
        self.theme
            .button((selector, id.0), self.t(label), primary)
            .debug_selector(move || selector.into())
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.active == Some(session)
                    && s.side_id().is_none()
                    && let Some(c) = s.active_session_mut()
                    && c.panel() == Panel::Session
                    && c.dock.open
                    && c.dock.active == Some(Tool::Subagents)
                    && c.selected_child()
                        .is_some_and(|n| n.id == id && n.status.is_active() == active)
                {
                    action(c, cx);
                    cx.notify();
                }
            }))
    }

    fn child_controls(&self, c: &Session, node: &NodeInfo, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let active = node.status.is_active();
        let enabled = c.can_send_child(cx);
        let mut controls = bar().justify_end().gap_2();
        if c.read_only() || c.frame.levels.ask_restricted {
            controls = controls.child(t.muted(self.t(Key::ReadOnlySession)));
        } else if c.frame.pending.is_some() {
            controls = controls.child(
                t.muted_marquee(self.t(Key::SubagentBlocked))
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            );
        } else if active && enabled {
            controls = controls.child(self.child_button(
                node,
                "child-redirect",
                Key::SubagentRedirect,
                false,
                cx,
                |s, cx| s.send_child(true, cx),
            ));
        }
        let label = if active {
            Key::SubagentQueue
        } else {
            Key::Send
        };
        controls.child(if enabled {
            self.child_button(node, "child-send", label, true, cx, |s, cx| {
                s.send_child(false, cx)
            })
        } else {
            t.button("child-send", self.t(label), false)
                .debug_selector(|| "child-send".into())
                .opacity(0.5)
                .cursor_default()
        })
    }
}
