use crate::session;
use oven_app::{App, AppState};
use oven_proto::local::{Summary, TurnEnd, Update};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast;

// A detached session can disappear immediately after its final snapshot.
// Queue these infrequent transitions in order, independently of token streams.
const DIRECTORY_CAPACITY: usize = 32;

#[derive(Clone)]
pub(super) struct Directory {
    entries: Arc<Mutex<BTreeMap<u64, Summary>>>,
    pub(super) changes: broadcast::Sender<Arc<Update>>,
}

impl Default for Directory {
    fn default() -> Self {
        Self {
            entries: Default::default(),
            changes: broadcast::channel(DIRECTORY_CAPACITY).0,
        }
    }
}

fn snapshot(entries: &BTreeMap<u64, Summary>) -> Arc<Update> {
    Arc::new(Update::Directory(entries.values().cloned().collect()))
}

impl Directory {
    pub(super) fn subscribe(&self) -> (Arc<Update>, broadcast::Receiver<Arc<Update>>) {
        let entries = self.entries.lock().unwrap();
        (snapshot(&entries), self.changes.subscribe())
    }

    pub(super) fn publish(&self, app: &App, state: &AppState, end: Option<TurnEnd>) {
        let Some(id) = app.live_id() else { return };
        let summary = Summary {
            root: app.root().to_owned(),
            id,
            title: state.levels.session.title.clone(),
            persisted: state.levels.session.persisted,
            active: session::busy(state),
            waiting: state.pending_request.is_some(),
            message_count: state.history.len(),
            end,
        };
        let mut entries = self.entries.lock().unwrap();
        if entries.get(&app.id().0) != Some(&summary) {
            entries.insert(app.id().0, summary);
            let _ = self.changes.send(snapshot(&entries));
        }
    }

    pub(super) fn remove(&self, key: u64) {
        let mut entries = self.entries.lock().unwrap();
        if entries.remove(&key).is_some() {
            let _ = self.changes.send(snapshot(&entries));
        }
    }
}
