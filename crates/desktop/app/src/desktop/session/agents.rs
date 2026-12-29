use super::{Desktop, Field, Frame, Key, Panel, Session, Tool};
use gpui::{App, Context, Entity, ScrollHandle, px};
use oven_app::{AgentId, Command, NodeInfo, NodeStatus};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Default)]
pub(in crate::desktop) struct Agents {
    pub selected: Option<AgentId>,
    pub views: BTreeMap<AgentId, ChildView>,
    pub folded: bool,
    pub list: ScrollHandle,
}

pub(in crate::desktop) struct ChildView {
    pub draft: Entity<Field>,
    pub scroll: ScrollHandle,
    pub revision: u64,
    submission: Option<(u64, String)>,
}

impl ChildView {
    fn new(cx: &mut Context<Desktop>) -> Self {
        let draft = Field::new(Key::SubagentHint, false, cx);
        cx.observe(&draft, |_, _, cx| cx.notify()).detach();
        Self {
            draft,
            scroll: ScrollHandle::new(),
            revision: 0,
            submission: None,
        }
    }

    fn follow_if_at_bottom(&self) {
        if self.scroll.max_offset().y + self.scroll.offset().y <= px(1.) {
            self.scroll.scroll_to_bottom();
        }
    }
}

impl Agents {
    pub fn current(&self) -> Option<&ChildView> {
        self.views.get(&self.selected?)
    }

    pub fn unsaved(&self, cx: &App) -> bool {
        self.views.values().any(|view| {
            let draft = view.draft.read(cx);
            view.submission.is_some() || draft.composing() || !draft.text.is_empty()
        })
    }

    pub fn update(&mut self, before: &Frame, frame: &Frame, cx: &mut App) {
        if before.levels.agent_id != frame.levels.agent_id
            || before.levels.session.id.is_some()
                && before.levels.session.id != frame.levels.session.id
        {
            *self = Self::default();
            return;
        }
        if before.commands_processed != frame.commands_processed {
            for view in self.views.values_mut() {
                if let Some((n, text)) = view
                    .submission
                    .take_if(|(n, _)| frame.commands_processed >= *n)
                    && frame.commands_processed == n
                    && frame.error.is_some()
                    && view.draft.read(cx).text.is_empty()
                {
                    view.draft.update(cx, |field, cx| field.set(text, cx));
                }
            }
        }
        let next = &frame.levels.subagents;
        if Arc::ptr_eq(&before.levels.subagents, next) {
            return;
        }
        self.views.retain(|id, view| {
            let Some(node) = next.iter().find(|n| n.id == *id) else {
                return false;
            };
            if before
                .levels
                .subagents
                .iter()
                .find(|n| n.id == *id)
                .is_none_or(|old| {
                    old.name != node.name || old.dialog.exchanges != node.dialog.exchanges
                })
            {
                view.revision += 1;
                view.follow_if_at_bottom();
            }
            true
        });
        if self.current().is_none() {
            self.selected = None;
        }
    }
}

pub(in crate::desktop) fn finished(node: &NodeInfo) -> bool {
    matches!(node.status, NodeStatus::Completed | NodeStatus::Cancelled)
}

impl Session {
    pub(in crate::desktop) fn child_rows_by_status(&self) -> Vec<&NodeInfo> {
        let mut rows: Vec<_> = self.frame.levels.subagents.iter().collect();
        rows.sort_by_key(|node| (finished(node), !node.status.is_active()));
        rows
    }

    pub(in crate::desktop) fn selected_child(&self) -> Option<&NodeInfo> {
        let id = self.dock.agents.selected?;
        self.frame
            .levels
            .subagents
            .iter()
            .find(|node| node.id == id)
    }

    pub(in crate::desktop) fn select_child(
        &mut self,
        target: Option<AgentId>,
        cx: &mut Context<Desktop>,
    ) -> bool {
        let rows = self.child_rows_by_status();
        let Some((index, node)) = rows
            .iter()
            .enumerate()
            .find(|(_, n)| target.is_none_or(|id| n.id == id))
        else {
            return false;
        };
        let id = node.id;
        let done = finished(node);
        let agents = &mut self.dock.agents;
        let view = agents.views.entry(id).or_insert_with(|| ChildView::new(cx));
        view.follow_if_at_bottom();
        agents.selected = Some(id);
        if done {
            agents.folded = false;
        }
        agents.list.scroll_to_item(index + usize::from(done));
        true
    }

    pub(in crate::desktop) fn can_send_child(&self, cx: &App) -> bool {
        self.panel() == Panel::Session
            && self.dock.open
            && self.dock.active == Some(Tool::Subagents)
            && !self.read_only()
            && !self.detached()
            && self.frame.pending.is_none()
            && !self.frame.levels.ask_restricted
            && self.dock.agents.current().is_some_and(|view| {
                let draft = view.draft.read(cx);
                !draft.composing() && !draft.text.trim().is_empty()
            })
    }

    pub(in crate::desktop) fn send_child(&mut self, interrupt: bool, cx: &mut App) {
        let Some(node) = self.selected_child() else {
            return;
        };
        if !self.can_send_child(cx) || interrupt && !node.status.is_active() {
            return;
        }
        let id = node.id;
        let view = &self.dock.agents.views[&id];
        let draft = view.draft.read(cx);
        let prompt = draft.text.trim().to_owned();
        if self.command(Command::FollowUpSubagent {
            id,
            prompt,
            interrupt,
        }) {
            let view = self.dock.agents.views.get_mut(&id).unwrap();
            view.submission = Some((self.commands_sent, draft.text.clone()));
            view.draft
                .update(cx, |field, cx| field.set(String::new(), cx));
        }
    }
}
