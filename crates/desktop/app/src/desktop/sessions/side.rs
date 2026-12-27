//! A popup borrows a live session. Expanding it changes only the presentation.
use crate::desktop::{Desktop, LocalSessionId, Panel};
use gpui::{Context, Pixels, Point};

pub(in crate::desktop) struct Popup {
    pub child: LocalSessionId,
    pub at: Point<Pixels>,
}

impl Desktop {
    pub(in crate::desktop) fn side_id(&self) -> Option<LocalSessionId> {
        let id = self.navigation.popup.as_ref()?.child;
        self.sessions.contains_key(&id).then_some(id)
    }

    pub(in crate::desktop) fn reading_id(&self) -> Option<LocalSessionId> {
        self.side_id().or(self.active)
    }

    pub(in crate::desktop) fn show_side(
        &mut self,
        child: LocalSessionId,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(parent) = self.active else { return };
        let Some(session) = self.sessions.get_mut(&child) else {
            return;
        };
        session.switch_panel(Panel::Session);
        session.close_pickers();
        session.child = None;
        session.composer.expanded = false;
        session.reading.hide_popup();
        if let Some(visible) = &session.visible {
            visible.send_replace(true);
        }
        let draft = session
            .chat
            .origin
            .clone()
            .filter(|_| session.saved_id().is_none());
        if session.tx.is_closed() {
            self.reconnect_session(child, cx);
        }
        let main = self.sessions.get_mut(&parent).unwrap();
        if let Some(anchor) = draft {
            main.reading
                .keep_side_draft(child, anchor, main.composer.draft.entity_id());
        }
        main.reading.clear_selection();
        self.navigation.popup = Some(Popup { child, at });
        self.navigation.touch(child);
        self.navigation.touch(parent);
        self.trim_sessions(cx);
        self.refocus = true;
        cx.notify();
    }

    pub(in crate::desktop) fn dismiss_side(&mut self, next: Option<LocalSessionId>) {
        let Some(popup) = self.navigation.popup.take() else {
            return;
        };
        if self.navigation.pending == Some(popup.child) {
            self.navigation.cancel();
        }
        if Some(popup.child) != next
            && let Some(session) = self.sessions.get_mut(&popup.child)
        {
            session.reading.clear_selection();
            // Keep receiving the first confirmed message and its link even
            // when the popup closes immediately after submission.
            if session.idle()
                && let Some(visible) = &session.visible
            {
                visible.send_replace(false);
            }
        }
    }

    pub(in crate::desktop) fn close_side(&mut self, cx: &mut Context<Self>) {
        self.dismiss_side(None);
        self.trim_sessions(cx);
        self.refocus = true;
        cx.notify();
    }

    pub(in crate::desktop) fn submit_side(
        &mut self,
        id: LocalSessionId,
        stop: bool,
        cx: &mut Context<Self>,
    ) {
        if self.side_id() != Some(id) {
            return;
        }
        let c = &self.sessions[&id];
        if c.read_only() || c.composer_field().read(cx).composing() {
            return;
        }
        if !stop && c.pending().is_none() && c.draft_needs_setup(cx) {
            self.activate(id, cx);
            self.open_panel(Panel::Providers, cx);
            return;
        }
        self.session_action(id, cx, |s, cx| if stop { s.cancel() } else { s.send(cx) });
        cx.notify();
    }
}
