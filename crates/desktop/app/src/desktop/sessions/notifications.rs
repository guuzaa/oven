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
                // Dismiss read-only overlays, but keep unfinished edits.
                s.usage = None;
                s.preview = None;
                s.text_preview = None;
                s.app_menu = None;
                if s.schedules
                    .as_ref()
                    .is_some_and(|panel| panel.form.is_none())
                {
                    s.schedules = None;
                }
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

    pub(super) fn visible_session_ids(&self) -> [Option<super::LocalSessionId>; 2] {
        if !self.showing_workspace() || self.sidebar.filtering || !self.menus_available() {
            return [None; 2];
        }
        [self.active, self.side_id()]
            .map(|id| id.filter(|i| self.sessions[i].panel() == Panel::Session))
    }

    fn viewing_session(&self, id: &str, cx: &App) -> bool {
        cx.active_window() == Some(self.window)
            && self
                .visible_session_ids()
                .into_iter()
                .flatten()
                .any(|i| self.sessions[&i].frame.levels.session.id.as_deref() == Some(id))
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

    pub(super) fn notify_watch(&mut self, i: super::LocalSessionId, cx: &App) {
        let session = &self.sessions[&i];
        let Some(id) = session.frame.levels.session.id.as_deref() else {
            return;
        };
        if session.read_only()
            || session.access_changed
            || session.pending().is_some()
            || self.sidebar.removed(id)
            || self.viewing_session(id, cx)
            || self.sidebar.unread_root(id).is_some()
        {
            return;
        }
        if self.sidebar.mark_finished(&session.root, id, false, None) {
            self.show_session_notification(&session.root, id, Key::WatchFinished, cx);
        }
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

#[cfg(all(test, windows))]
#[gpui::test]
fn windows_quit_dismisses_outstanding_toasts_without_reading_sessions(
    cx: &mut gpui::TestAppContext,
) {
    use crate::desktop::gpui_tests::fixture::Ui;
    use oven_app::TurnId;
    let mut ui = Ui::new(cx);
    cx.update(|cx| {
        cx.global_mut::<crate::runtime::preferences::General>()
            .windows_quit_confirmed = true;
    });
    ui.cx.deactivate_window();
    ui.step(|d, _, cx| {
        let root = std::path::Path::new("background");
        d.notify_finished(root, "failed", true, None, cx);
        d.notify_finished(
            root,
            "done",
            false,
            Some(oven_client::TurnEnd::Completed(TurnId::next())),
            cx,
        );
    });
    assert_eq!(cx.delivered_system_notifications().len(), 2);
    ui.cx.dispatch_action(crate::desktop::commands::Quit);
    assert!(cx.delivered_system_notifications().is_empty());
    ui.step(|d, _, _| assert!(d.sidebar.unread_root("done").is_some()));
}
