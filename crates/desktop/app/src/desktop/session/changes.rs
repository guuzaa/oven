//! Only visible, expanded cards request a manifest. Preview chunks belong to
//! the selected workbench panel and are released when it changes scope.
use super::{Session, activity::Item};
use crate::{
    desktop::{Desktop, LocalSessionId},
    model::{FileChange, WorkspaceChanges},
};
use gpui::Context;
use oven_app::session::changes::FileInfo;
use std::{
    collections::VecDeque,
    sync::{Arc, Weak},
};

const MAX_MANIFESTS: usize = 24;
const MAX_PENDING: usize = 4;

pub(in crate::desktop) struct WorkspacePanel {
    pub turn: Arc<WorkspaceChanges>,
    pub files: Arc<Vec<FileChange>>,
    pub loading: bool,
}

#[derive(Default)]
pub(in crate::desktop) struct Manifests {
    ready: VecDeque<(Weak<WorkspaceChanges>, Vec<FileInfo>)>,
    pending: Vec<Arc<WorkspaceChanges>>,
}

impl Manifests {
    pub fn get(&self, turn: &Arc<WorkspaceChanges>) -> Option<&[FileInfo]> {
        self.ready
            .iter()
            .find(|(key, _)| key.as_ptr() == Arc::as_ptr(turn))
            .map(|(_, files)| files.as_slice())
    }

    fn needed(&self, turn: &Arc<WorkspaceChanges>) -> bool {
        self.pending.len() < MAX_PENDING
            && self.get(turn).is_none()
            && !self.pending.iter().any(|key| Arc::ptr_eq(key, turn))
    }

    fn finish(&mut self, turn: &Arc<WorkspaceChanges>, files: Vec<FileInfo>) {
        self.pending.retain(|key| !Arc::ptr_eq(key, turn));
        self.ready.retain(|(key, _)| key.strong_count() != 0);
        if self.ready.len() == MAX_MANIFESTS {
            self.ready.pop_front();
        }
        self.ready.push_back((Arc::downgrade(turn), files));
    }
}

impl Session {
    pub(in crate::desktop) fn requested_manifest(
        &self,
        position: usize,
    ) -> Option<Arc<WorkspaceChanges>> {
        let item = self.activity.item(position);
        let (Item::Block(raw) | Item::Slice(raw, _)) = item else {
            return None;
        };
        let history = &self.frame.history;
        let row = history.blocks.get(raw)?;
        let turn = row.workspace.as_ref()?;
        (turn.summary.files > 0
            && !matches!(item, Item::Slice(_, slice) if slice.end < row.body.len())
            && history.deferred_message(raw).is_none()
            && self.activity.is_final_reply(raw)
            && !self.activity.collapsed(raw)
            && self.files_expanded(raw, turn.summary.files)
            && self.manifests.needed(turn))
        .then(|| turn.clone())
    }
}

impl Desktop {
    pub(in crate::desktop) fn read_manifest(
        &mut self,
        id: LocalSessionId,
        position: usize,
        turn: Arc<WorkspaceChanges>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        if !session.manifests.needed(&turn) {
            return;
        }
        session.manifests.pending.push(turn.clone());
        let job = cx.background_executor().spawn(async move {
            let files = turn.manifest().unwrap_or_default();
            (turn, files)
        });
        Self::on_task(job, cx, move |app, (turn, files), _| {
            let Some(session) = app.sessions.get_mut(&id) else {
                return;
            };
            session.manifests.finish(&turn, files);
            session.activity.revision += 1;
            if position < session.list.item_count() {
                session.list.remeasure_items(position..position + 1);
            }
        });
    }

    pub(in crate::desktop) fn open_workspace_changes(
        &mut self,
        id: LocalSessionId,
        turn: Arc<WorkspaceChanges>,
        path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        let pending = Arc::new(Vec::new());
        session.show_files(Some(WorkspacePanel {
            turn: turn.clone(),
            files: pending.clone(),
            loading: true,
        }));
        let job = cx.background_executor().spawn(async move { turn.files() });
        Self::on_task(job, cx, move |app, files, _| {
            let Some(session) = app.sessions.get_mut(&id) else {
                return;
            };
            let Some(panel) = &mut session.workspace_changes else {
                return;
            };
            // A newer click (even on the same turn) owns its own empty list.
            if !Arc::ptr_eq(&pending, &panel.files) {
                return;
            }
            panel.loading = false;
            panel.files = files;
            session.files.refresh(&panel.files);
            if let Some(path) = path {
                session.files.reveal(&path, &panel.files);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_MANIFESTS, MAX_PENDING, Manifests};
    use crate::model::WorkspaceChanges;
    use oven_app::TurnChanges;
    use std::sync::Arc;

    #[test]
    fn manifest_cache_bounds_work_and_evicts_old_turns() {
        let mut cache = Manifests::default();
        let turns = (0..=MAX_MANIFESTS)
            .map(|i| {
                WorkspaceChanges::new(
                    &Arc::new(TurnChanges {
                        id: i.to_string(),
                        files: 1,
                        ..Default::default()
                    }),
                    None,
                )
            })
            .collect::<Vec<_>>();
        for turn in &turns[..MAX_PENDING] {
            assert!(cache.needed(turn));
            cache.pending.push(turn.clone());
            assert!(!cache.needed(turn));
        }
        assert!(!cache.needed(&turns[MAX_PENDING]));
        for turn in &turns {
            cache.finish(turn, vec![]);
        }
        assert!(cache.pending.is_empty());
        assert_eq!(cache.ready.len(), MAX_MANIFESTS);
        assert!(cache.needed(&turns[0]));
        assert!(!cache.needed(&turns[1]));
        let newest = turns.last().unwrap().clone();
        drop(turns);
        let other = WorkspaceChanges::new(&newest.summary, None);
        assert!(cache.needed(&other));
        cache.finish(&other, vec![]);
        assert_eq!(cache.ready.len(), 2);
    }
}
