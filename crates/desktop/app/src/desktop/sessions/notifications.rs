use crate::desktop::{Desktop, Key, Panel, sidebar};
use gpui::{App, Context, SystemNotification};
use oven_client::{Summary, TurnEnd};
use std::path::{Path, PathBuf};

impl Desktop {
    pub(in crate::desktop) fn listen_notifications(&self, cx: &Context<Self>) {
        let view = cx.weak_entity();
        let window = self.window;
        cx.on_system_notification_response(move |response, cx| {
            let _ = view.update(cx, |s, cx| {
                let Some(root) = s.sidebar.unread_root(&response.tag) else {
                    return;
                };
                if let Some(i) = s.live_session_id(&response.tag) {
                    s.sessions.get_mut(&i).unwrap().switch_panel(Panel::Session);
                }
                s.open(root, Some(response.tag.to_string()), cx);
                cx.activate(true);
                let _ = window.update(cx, |_, w, _| w.activate_window());
            });
        });
    }

    pub(in crate::desktop) fn apply_directory(
        &mut self,
        list: Vec<Summary>,
        cx: &mut Context<Self>,
    ) -> Vec<PathBuf> {
        let waiting: Vec<_> = list
            .iter()
            .filter(|s| {
                s.active
                    && s.waiting
                    && !self.sidebar.removed(&s.id)
                    && self.sidebar.remote_status(&s.root, &s.id) != Some(Key::Waiting)
                    && !self.viewing_session(&s.id, cx)
            })
            .map(|s| (s.root.clone(), s.id.clone()))
            .collect();
        let (roots, finished) = self.sidebar.directory(list, cx);
        for (root, id) in waiting {
            self.sidebar.mark_waiting(&id, &root);
            self.show_session_notification(&root, &id, Key::Waiting, cx);
        }
        for (summary, failed) in finished {
            if let Some(i) = self.live_session_id(&summary.id) {
                let session = self.sessions.get_mut(&i).unwrap();
                if session.detached() {
                    session.settle_submission(failed, summary.message_count, &[], cx);
                }
            }
            self.notify_finished(&summary.root, &summary.id, failed, summary.end, cx);
        }
        roots
    }

    fn viewing_session(&self, id: &str, cx: &App) -> bool {
        cx.active_window() == Some(self.window)
            && !self.in_settings()
            && self.active_session().is_some_and(|session| {
                session.frame.levels.session.id.as_deref() == Some(id)
                    && session.panel() == Panel::Session
            })
    }

    pub(super) fn notify_finished(
        &mut self,
        root: &Path,
        id: &str,
        failed: bool,
        end: Option<TurnEnd>,
        cx: &App,
    ) {
        if self.sidebar.removed(id)
            || end.is_some_and(|end| !self.sidebar.first_outcome(id, end))
            || self.viewing_session(id, cx)
            || !self.sidebar.mark_finished(root, id, failed, end)
        {
            return;
        }
        // A legacy directory can report busy → idle for non-session commands.
        if end.is_none() && !failed {
            return;
        }
        let title = if failed {
            Key::ReplyInterrupted
        } else {
            Key::ReplyFinished
        };
        self.show_session_notification(root, id, title, cx);
    }

    fn show_session_notification(&self, root: &Path, id: &str, title: Key, cx: &App) {
        cx.show_system_notification(SystemNotification {
            tag: id.to_owned().into(),
            title: self.lang.get(title).into(),
            body: sidebar::name(root).into(),
            actions: Vec::new(),
        });
    }
}
