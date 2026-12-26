//! The parent owns the dock. A side chat keeps its own connection, list and draft.
use super::Target;
use crate::desktop::{Desktop, LocalSessionId, Panel, Tool};
use gpui::{App, Context, FocusHandle};

impl Desktop {
    pub(in crate::desktop) fn side_id(&self) -> Option<LocalSessionId> {
        let parent = self.active_session()?;
        if !parent.dock.open || parent.background_panel() != Panel::Session {
            return None;
        }
        let Tool::SideChat(raw) = parent.dock.active.as_ref()? else {
            return None;
        };
        let id = LocalSessionId(*raw);
        self.sessions.contains_key(&id).then_some(id)
    }

    pub(in crate::desktop) fn reading_id(&self) -> Option<LocalSessionId> {
        if self.active_session()?.dock.side_selection
            && let Some(side) = self.side_id()
        {
            return Some(side);
        }
        self.active
    }

    pub(in crate::desktop) fn dock_target(&self, cx: &App) -> FocusHandle {
        let dock = &self.active_session().unwrap().dock;
        if let Some(id) = self.side_id() {
            let c = &self.sessions[&id];
            if c.pending().is_some_and(|p| !p.free) {
                return dock.focus.clone();
            }
            return c.composer_field().read(cx).focus.clone();
        }
        dock.target(cx)
    }

    pub(in crate::desktop) fn reveal_side(&mut self, id: LocalSessionId) {
        if let Some(anchor) = self.sessions[&id].chat.origin.clone() {
            self.reveal_anchor(&anchor);
        }
    }

    pub(in crate::desktop) fn route_side(
        &mut self,
        child: LocalSessionId,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(key) = self.sidebar.parent(&Target::Live(child), &self.sessions) else {
            return false;
        };
        let session = &self.sessions[&child];
        if self.sidebar.removed(key) || session.saved_id() == Some(key) {
            return false;
        }
        let Some(parent) = self.live_session_id(key) else {
            // Keep a readable fallback if the parent is unavailable.
            let key = key.to_owned();
            let root = session.root.clone();
            self.show_main(child, cx);
            self.load_side_parent(root, key, child, cx);
            return true;
        };
        if self.sessions[&parent].root != session.root
            || self
                .sidebar
                .parent(&Target::Live(parent), &self.sessions)
                .is_some()
        {
            return false;
        }
        let saved = session.saved_id().map(str::to_owned);
        let c = self.sessions.get_mut(&child).unwrap();
        c.child = None;
        c.switch_panel(Panel::Session);
        self.navigation.touch(child);
        let main = self.sessions.get_mut(&parent).unwrap();
        main.child = None;
        main.switch_panel(Panel::Session);
        main.close_pickers();
        let tool = Tool::SideChat(child.0);
        if let Some(key) = &saved
            && let Some(tab) = main
                .dock
                .tabs
                .iter_mut()
                .find(|t| matches!(t, Tool::SavedChat(k) if k == key))
        {
            *tab = tool.clone();
        }
        main.dock.select(Some(tool));
        self.show_main(parent, cx);
        if saved.is_some() {
            self.reveal_side(child);
        }
        self.workbench_return = Some(self.dock_target(cx).downgrade());
        true
    }

    // Leave a lightweight, reopenable tab when an inactive connection is evicted.
    pub(super) fn detach_side(&mut self, id: LocalSessionId, saved: Option<&str>) {
        let tool = Tool::SideChat(id.0);
        for session in self.sessions.values_mut() {
            let dock = &mut session.dock;
            if let Some(index) = dock.tabs.iter().position(|t| t == &tool) {
                if let Some(key) = saved {
                    dock.tabs[index] = Tool::SavedChat(key.to_owned());
                } else {
                    dock.tabs.remove(index);
                }
                if dock.active.as_ref() == Some(&tool) {
                    dock.active = None;
                    dock.side_selection = false;
                    self.refocus = true;
                }
            }
        }
    }

    pub(in crate::desktop) fn sync_visible_chats(&mut self, cx: &mut Context<Self>) {
        let side = self.side_id();
        let previous = std::mem::replace(&mut self.navigation.visible_side, side);
        if previous != side {
            for id in previous.into_iter().chain(side) {
                if let Some(sender) = self.sessions.get(&id).and_then(|c| c.visible.as_ref()) {
                    let visible = self.active == Some(id) || side == Some(id);
                    sender.send_if_modified(|v| std::mem::replace(v, visible) != visible);
                }
            }
            if let Some(id) = side
                && self.sessions[&id].tx.is_closed()
            {
                self.reconnect_session(id, cx);
            }
        }
        for id in self.active.into_iter().chain(side) {
            self.refresh_marks(id, cx);
            self.sessions.get_mut(&id).unwrap().sync_quotes(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Tool;
    use crate::desktop::gpui_tests::fixture::{Ui, add_session};
    use gpui::TestAppContext;
    use std::sync::Arc;

    #[gpui::test]
    fn only_hidden_saved_side_chats_can_be_evicted(cx: &mut TestAppContext) {
        Ui::new(cx).step(|d, _, cx| {
            let parent = d.active.unwrap();
            let child = add_session(d, cx);
            let c = d.sessions.get_mut(&child).unwrap();
            c.frame.levels.session.id = Some("saved-child".into());
            c.frame.levels.session.persisted = true;
            Arc::make_mut(&mut c.frame.history).cache_bytes =
                super::super::INACTIVE_HISTORY_BYTES + 1;
            d.active = Some(parent);
            d.navigation.touch(parent);
            d.sessions
                .get_mut(&parent)
                .unwrap()
                .dock
                .select(Some(Tool::SideChat(child.0)));
            d.trim_sessions(cx);
            assert_eq!(d.side_id(), Some(child));

            d.sessions
                .get_mut(&parent)
                .unwrap()
                .dock
                .select(Some(Tool::Tasks));
            d.trim_sessions(cx);
            assert!(!d.sessions.contains_key(&child));
            assert_eq!(
                d.sessions[&parent].dock.tabs,
                [Tool::SavedChat("saved-child".into()), Tool::Tasks]
            );
            d.forget_links("saved-child");
            assert_eq!(d.sessions[&parent].dock.tabs, [Tool::Tasks]);
        });
    }
}
