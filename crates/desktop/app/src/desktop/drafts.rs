use super::{
    Desktop, Key, LocalSessionId, Session,
    runtime::{
        Preference,
        drafts::{Job, Recovery},
    },
};
use crate::ui::{
    Theme,
    input::inline::{Fragment, Item},
};
use gpui::{App, Context, Task};
use oven_store::drafts::Key as DraftKey;
use std::{sync::Arc, time::Duration};
use tokio::sync::oneshot;

#[derive(PartialEq)]
enum Status {
    Unread,
    Clean,
    Dirty,
}

pub(super) struct Backup {
    key: DraftKey,
    data: Arc<Fragment>,
    status: Status,
    task: Option<Task<()>>,
}

impl Session {
    pub(super) fn orphaned_side_draft(&self) -> bool {
        self.saved_id().is_none()
            && self.chat.origin.is_none()
            && self.backup.as_ref().is_some_and(|b| b.key.origin.is_some())
    }

    pub(super) fn draft_unsaved(&self, cx: &App) -> bool {
        let field = self.composer.draft.read(cx);
        match &self.backup {
            None => !field.text.is_empty() || !field.items.is_empty(),
            Some(b) => {
                b.status == Status::Dirty
                    || field.text != b.data.text
                    || field.items != b.data.items
            }
        }
    }

    pub(super) fn can_retry_draft(&self, cx: &App) -> bool {
        self.backup.as_ref().is_some_and(|b| {
            b.status == Status::Unread
                && b.task.is_none()
                && b.key.root == self.root
                && b.key.session.as_deref() == self.saved_id()
                && (b.key.session.is_some() || b.key.origin == self.chat.origin)
        }) && self.idle()
            && !self.unsaved_input(cx)
    }

    pub(super) fn restore_draft(
        &mut self,
        key: DraftKey,
        recovery: Option<Recovery>,
        theme: Theme,
        cx: &mut App,
    ) {
        let Some(Recovery { mut data, sides }) = recovery else {
            self.backup = Some(Backup {
                key,
                data: Arc::default(),
                status: Status::Unread,
                task: None,
            });
            self.local_error(Key::DraftLoadFailed);
            return;
        };
        self.clear_draft_error();
        self.reading.recovered_sides = sides
            .iter()
            .filter_map(|a| self.resolve_anchor(a, theme))
            .collect();
        if !data.text.is_empty() {
            for entry in &mut data.items {
                if let Item::Quote(q) = &mut entry.item
                    && let Some(anchor) = &q.anchor
                    && self.saved_id() == Some(&anchor.session)
                    && let Some(quote) = self.resolve_anchor(anchor, theme)
                {
                    *q = quote;
                }
            }
            self.composer.draft.update(cx, |f, cx| {
                f.set(data.text.clone(), cx);
                f.items = data.items.clone();
            });
        }
        self.backup = Some(Backup {
            key,
            data: Arc::new(data),
            status: Status::Clean,
            task: None,
        });
    }

    pub(super) fn discard_draft(&mut self, workers: &super::Workers) {
        if let Some(backup) = &mut self.backup {
            backup.task = None;
            if backup.status == Status::Unread {
                return;
            }
            backup.status = Status::Clean;
            backup.data = Default::default();
            drop(workers.save(Preference::Draft(Job::Save(
                backup.key.clone(),
                Default::default(),
            ))));
        }
    }
}

impl Desktop {
    pub(super) fn retry_draft(&mut self, id: LocalSessionId, cx: &mut Context<Self>) {
        if self.reading_id() != Some(id) {
            return;
        }
        let Some(backup) = self
            .sessions
            .get_mut(&id)
            .filter(|session| session.can_retry_draft(cx))
            .and_then(|session| session.backup.as_mut())
        else {
            return;
        };
        let key = backup.key.clone();
        let (send, load) = oneshot::channel();
        drop(
            self.workers
                .save(Preference::Draft(Job::Load(key.clone(), send))),
        );
        backup.task = Some(cx.spawn(async move |view, cx| {
            let recovery = load.await.ok().and_then(Result::ok);
            let _ = view.update(cx, |d, cx| {
                let visible = d.reading_id() == Some(id);
                let Some(session) = d.sessions.get_mut(&id) else {
                    return;
                };
                let Some(backup) = session
                    .backup
                    .as_mut()
                    .filter(|b| b.key == key && b.status == Status::Unread)
                else {
                    return;
                };
                backup.task = None;
                if visible && session.can_retry_draft(cx) {
                    session.restore_draft(key, recovery, d.theme, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn backup_draft(&mut self, id: LocalSessionId, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        if let Some(backup) = &mut session.backup
            && backup.status == Status::Unread
        {
            // Even an edit followed by clearing the field invalidates an outstanding retry.
            backup.task = None;
            if backup.key.session.is_some() || session.saved_id().is_none() {
                if session.error().is_none() {
                    session.local_error(Key::DraftLoadFailed);
                }
                return;
            }
            session.clear_draft_error();
        }
        // An open side question can outlive its parent. Keep the input local
        // until it has its own ID, without taking over the workspace draft.
        let field = session.composer.draft.read(cx);
        if session.orphaned_side_draft() || field.composing() {
            return;
        }
        let saved = session.saved_id();
        let Some(backup) = session.backup.as_ref() else {
            return;
        };
        let moved = saved != backup.key.session.as_deref();
        if !moved && field.text == backup.data.text && field.items == backup.data.items {
            return;
        }
        let key = DraftKey {
            root: session.root.clone(),
            session: saved.map(str::to_owned),
            origin: session.chat.origin.clone().filter(|_| saved.is_none()),
        };
        let backup = session.backup.as_mut().unwrap();
        if moved
            && backup.status != Status::Unread
            && (!backup.data.text.is_empty() || backup.status == Status::Dirty)
        {
            drop(self.workers.save(Preference::Draft(Job::Save(
                backup.key.clone(),
                Default::default(),
            ))));
        }
        backup.key = key.clone();
        backup.task = None;
        backup.data = Arc::new(field.fragment(0..field.text.len()));
        if moved && field.text.is_empty() {
            backup.status = Status::Clean;
            return;
        }
        backup.status = Status::Dirty;
        let data = backup.data.clone();
        let workers = self.workers.clone();
        // Enqueue clears immediately. Text edits coalesce until typing pauses.
        let clear = data
            .text
            .is_empty()
            .then(|| workers.save(Preference::Draft(Job::Save(key.clone(), data.clone()))));
        backup.task = Some(cx.spawn(async move |view, cx| {
            let rx = match clear {
                Some(rx) => rx,
                None => {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    workers.save(Preference::Draft(Job::Save(key, data.clone())))
                }
            };
            let saved = matches!(rx.await, Ok(Ok(())));
            let _ = view.update(cx, |s, cx| {
                let Some(session) = s.sessions.get_mut(&id) else {
                    return;
                };
                let Some(b) = session
                    .backup
                    .as_mut()
                    .filter(|b| Arc::ptr_eq(&b.data, &data))
                else {
                    return;
                };
                b.status = if saved { Status::Clean } else { Status::Dirty };
                if !saved {
                    session.local_error(Key::DraftSaveFailed);
                }
                cx.notify();
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::{DraftKey, Recovery};
    use crate::desktop::gpui_tests::fixture::Ui;
    use gpui::TestAppContext;
    use oven_store::chat::{Anchor, MessageKey};
    use std::sync::Arc;
    use tokio::sync::watch;

    #[cfg(debug_assertions)]
    #[gpui::test]
    fn only_an_explicit_retry_on_an_unchanged_empty_composer_restores_an_unread_draft(
        cx: &mut TestAppContext,
    ) {
        use crate::{
            desktop::Workers,
            i18n::{Caption, Key},
            runtime::{Preference, tests::in_test_home},
        };
        if !in_test_home(
            "desktop::drafts::tests::only_an_explicit_retry_on_an_unchanged_empty_composer_restores_an_unread_draft",
        ) {
            return;
        }
        // Job::Load returns the snapshot from a Tokio blocking thread.
        cx.dispatcher.allow_parking();
        let mut ui = Ui::new(cx);
        let workers = Arc::new(Workers::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        ));
        let home = oven_app::dirs::config_home().unwrap();
        let key = DraftKey {
            root: home.join("fixture"),
            session: None,
            origin: None,
        };
        let original = br#"[{"Text":"original"}]"#;
        key.save(&home, Some(original)).unwrap();
        let id = ui.step(|d, _, cx| {
            d.workers = workers.clone();
            let id = d.active.unwrap();
            d.observe_composer(id, cx);
            let c = d.sessions.get_mut(&id).unwrap();
            c.root = key.root.clone();
            c.restore_draft(key.clone(), None, d.theme, cx);
            assert_eq!(c.error(), Some(&Caption::Local(Key::DraftLoadFailed)));
            assert!(c.can_retry_draft(cx));
            c.discard_draft(&workers);
            id
        });
        let retry = |ui: &mut Ui| {
            let center = ui.cx.debug_bounds("retry-draft").unwrap().center();
            ui.cx.simulate_click(center, Default::default());
            ui.session(|c, _, cx| {
                assert!(c.backup.as_ref().unwrap().task.is_some());
                assert!(!c.can_retry_draft(cx));
            });
        };
        let flush = |ui: &mut Ui| {
            workers
                .rt
                .block_on(workers.save(Preference::Flush))
                .unwrap()
                .unwrap();
            ui.cx.run_until_parked();
            assert_eq!(
                key.load(&home).unwrap().payload.as_deref(),
                Some(original.as_slice())
            );
        };
        retry(&mut ui);
        ui.cx.simulate_input("new");
        ui.step(|d, _, cx| {
            d.retry_draft(id, cx);
            let c = &d.sessions[&id];
            assert!(c.unsaved_input(cx));
            assert!(!c.can_drop_local_state(cx));
            assert!(c.backup.as_ref().unwrap().task.is_none());
        });
        ui.cx.simulate_keystrokes("secondary-a backspace");
        flush(&mut ui);
        ui.session(|c, _, cx| {
            assert!(c.composer.draft.read(cx).text.is_empty());
            assert!(c.can_retry_draft(cx));
        });
        retry(&mut ui);
        flush(&mut ui);
        ui.session(|c, _, cx| {
            assert!(c.error().is_none());
            assert!(!c.draft_unsaved(cx));
            assert_eq!(c.composer.draft.read(cx).text, "original");
        });
    }

    #[cfg(debug_assertions)]
    #[gpui::test]
    fn restored_draft_uses_the_same_space_as_typed_text(cx: &mut TestAppContext) {
        let mut ui = Ui::new(cx);
        ui.cx.simulate_input("follow up");
        let typed = ui.cx.debug_bounds("composer").unwrap();
        ui.step(|d, _, cx| {
            let c = d.sessions.get_mut(&d.active.unwrap()).unwrap();
            let key = DraftKey {
                root: c.root.clone(),
                session: None,
                origin: None,
            };
            let mut recovery = Recovery::default();
            recovery.data.text = "follow up".into();
            c.composer
                .draft
                .update(cx, |f, cx| f.set(String::new(), cx));
            c.restore_draft(key, Some(recovery), d.theme, cx);
            assert_eq!(c.composer.draft.read(cx).text, "follow up");
            assert!(!c.draft_unsaved(cx));
        });
        assert_eq!(ui.cx.debug_bounds("composer"), Some(typed));
    }

    #[gpui::test]
    fn detached_first_save_moves_follow_up_out_of_the_workspace_slot(cx: &mut TestAppContext) {
        Ui::new(cx).step(|d, _, cx| {
            let id = d.active.unwrap();
            let c = d.sessions.get_mut(&id).unwrap();
            let root = c.root.clone();
            let key = DraftKey {
                root: root.clone(),
                session: None,
                origin: None,
            };
            let mut recovery = Recovery::default();
            recovery.data.text = "follow up".into();
            c.restore_draft(key, Some(recovery), d.theme, cx);
            c.frame.levels.session.id = Some("saved".into());
            c.visible = Some(watch::channel(false).0);
            d.apply_directory(
                vec![oven_client::Summary {
                    root,
                    id: "saved".into(),
                    title: None,
                    active: false,
                    waiting: false,
                    persisted: true,
                    end: None,
                    message_count: 1,
                }],
                cx,
            );
            d.sync_saved_sessions(cx);
            let c = &d.sessions[&id];
            assert_eq!(c.saved_id(), Some("saved"));
            assert_eq!(
                c.backup.as_ref().unwrap().key.session.as_deref(),
                Some("saved")
            );
            assert_eq!(c.composer.draft.read(cx).text, "follow up");
        });
    }

    #[gpui::test]
    fn deleting_parent_keeps_open_side_input_out_of_workspace_draft(cx: &mut TestAppContext) {
        Ui::new(cx).step(|d, _, cx| {
            let id = d.active.unwrap();
            let c = d.sessions.get_mut(&id).unwrap();
            c.chat.origin = Some(Arc::new(Anchor {
                session: "parent".into(),
                message: MessageKey {
                    index: 0,
                    timestamp: 1,
                    block: 0,
                    digest: [0; 32],
                },
                start: 0,
                text: "excerpt".into(),
            }));
            let key = DraftKey {
                root: c.root.clone(),
                session: None,
                origin: c.chat.origin.clone(),
            };
            let mut recovery = Recovery::default();
            recovery.data.text = "side".into();
            c.restore_draft(key, Some(recovery), d.theme, cx);
            d.forget_links("parent");
            let c = &d.sessions[&id];
            assert_eq!(c.composer.draft.read(cx).text, "side");
            assert!(c.draft_unsaved(cx));
            d.sidebar.activate(&c.root);
            assert_eq!(
                d.sidebar.groups(&d.sessions, d.lang, cx)[0].sessions.len(),
                1
            );
            c.composer
                .draft
                .update(cx, |f, cx| f.set("edited".into(), cx));
            d.backup_draft(id, cx);
            let c = &d.sessions[&id];
            assert!(c.backup.as_ref().unwrap().task.is_none());
        });
    }
}
