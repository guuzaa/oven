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

pub(super) struct Backup {
    key: DraftKey,
    data: Arc<Fragment>,
    dirty: bool,
    write: Option<Task<()>>,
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
            Some(b) => b.dirty || field.text != b.data.text || field.items != b.data.items,
        }
    }

    pub(super) fn restore_draft(
        &mut self,
        key: DraftKey,
        recovery: Option<Recovery>,
        theme: Theme,
        cx: &mut App,
    ) {
        if recovery.is_none() {
            self.local_error(Key::DraftLoadFailed);
        }
        let Recovery { mut data, sides } = recovery.unwrap_or_default();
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
            dirty: false,
            write: None,
        });
    }

    pub(super) fn discard_draft(&mut self, workers: &super::Workers) {
        if let Some(backup) = &mut self.backup {
            backup.write = None;
            backup.dirty = false;
            backup.data = Default::default();
            drop(workers.save(Preference::Draft(Job::Save(
                backup.key.clone(),
                Default::default(),
            ))));
        }
    }
}

impl Desktop {
    pub(super) fn backup_draft(&mut self, id: LocalSessionId, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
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
        if moved && (!backup.data.text.is_empty() || backup.dirty) {
            drop(self.workers.save(Preference::Draft(Job::Save(
                backup.key.clone(),
                Default::default(),
            ))));
        }
        backup.key = key.clone();
        backup.write = None;
        backup.data = Arc::new(field.fragment(0..field.text.len()));
        if moved && field.text.is_empty() {
            backup.dirty = false;
            return;
        }
        backup.dirty = true;
        let data = backup.data.clone();
        let workers = self.workers.clone();
        // Enqueue clears immediately. Text edits coalesce until typing pauses.
        let clear = data
            .text
            .is_empty()
            .then(|| workers.save(Preference::Draft(Job::Save(key.clone(), data.clone()))));
        backup.write = Some(cx.spawn(async move |view, cx| {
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
                b.dirty = !saved;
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
            assert!(c.backup.as_ref().unwrap().write.is_none());
        });
    }
}
