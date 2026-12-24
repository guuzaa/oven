//! Adapter for a frontend that receives snapshots and events over a transport.
//! The transport starts draining only after the first view subscribes.
use super::*;
use oven_errors::Report;
use oven_proto::{AppEventKind, local::Action};
use tokio::sync::{Notify, oneshot};

pub type Call = (Action, oneshot::Sender<Result<CommandResult, Report>>);

#[derive(Clone)]
pub(super) struct Remote {
    calls: mpsc::Sender<Call>,
    pub(super) subscribed: Arc<Notify>,
    pub(super) slash: Arc<Vec<(String, String)>>,
}
impl Remote {
    pub(super) fn post(&self, command: Command) {
        let (tx, _) = oneshot::channel();
        let _ = self.calls.try_send((Action::Apply(command), tx));
    }
    pub(super) async fn request(&self, action: Action) -> Result<CommandResult, AppError> {
        let (tx, rx) = oneshot::channel();
        self.calls
            .send((action, tx))
            .await
            .map_err(|_| AppError::ChannelClosed)?;
        rx.await
            .map_err(|_| AppError::ChannelClosed)?
            .map_err(AppError::Reported)
    }
}

pub struct Bridge {
    pub calls: mpsc::Receiver<Call>,
    pub subscribed: Arc<Notify>,
    pub state: watch::Sender<AppState>,
    events: Subscribers,
}

impl Bridge {
    pub fn event(&self, kind: AppEventKind) {
        self.events.forward(kind);
    }
}

impl App {
    pub fn connected(
        root: PathBuf,
        state: AppState,
        notice: Option<String>,
        slash: Vec<(String, String)>,
    ) -> (Self, Bridge) {
        let (tx, rx) = watch::channel(state);
        let (calls, requests) = mpsc::channel(8);
        let subscribed = Arc::new(Notify::new());
        let events = Subscribers::default();
        (
            Self {
                id: AppId::next(),
                driver: None,
                remote: Some(Remote {
                    calls,
                    subscribed: subscribed.clone(),
                    slash: Arc::new(slash),
                }),
                subscribers: events.clone(),
                join: Default::default(),
                root,
                state: rx,
                startup_notice: notice,
            },
            Bridge {
                calls: requests,
                subscribed,
                state: tx,
                events,
            },
        )
    }
    pub fn is_connected(&self) -> bool {
        self.remote.is_some()
    }
    /// The writer has an ID even before the first durable record.
    pub fn live_id(&self) -> Option<String> {
        self.driver
            .as_ref()
            .and_then(|driver| driver.shared.writer_id())
            .or_else(|| self.session_id())
    }
}
