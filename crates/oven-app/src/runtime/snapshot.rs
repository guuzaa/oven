//! A single revision covers every field changed in one published snapshot.
use oven_proto::AppState;
use tokio::sync::watch;

#[derive(Clone, Debug)]
pub(crate) struct Publisher(watch::Sender<AppState>);

impl Publisher {
    pub(super) fn new(state: AppState) -> Self {
        Self(watch::channel(state).0)
    }
    pub(crate) fn subscribe(&self) -> watch::Receiver<AppState> {
        self.0.subscribe()
    }
    pub(super) fn borrow(&self) -> watch::Ref<'_, AppState> {
        self.0.borrow()
    }
    pub(super) fn send_modify(&self, update: impl FnOnce(&mut AppState)) {
        self.send_if_modified(|s| {
            update(s);
            true
        });
    }
    pub(super) fn send_if_modified(&self, update: impl FnOnce(&mut AppState) -> bool) {
        self.0.send_if_modified(|state| {
            if !update(state) {
                return false;
            }
            state.revision += 1;
            true
        });
    }
}
