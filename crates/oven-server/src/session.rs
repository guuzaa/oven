//! One ordered command queue per runtime. Neither directory subscribers nor
//! disconnected clients participate in the FIFO controller order.
use oven_app::browser::{BrowserCall, BrowserHost};
use oven_app::{App, AppEventKind, AppState, CommandResult, Input, SessionEvent};
use oven_proto::{
    Code, Report,
    local::{Action, TurnEnd, Update},
    schedule::Outcome,
};
use std::{
    collections::{HashSet, VecDeque},
    sync::Arc,
    time::Duration,
};
use tokio::sync::mpsc;
use tokio::time::Instant;

type Output = mpsc::Sender<Arc<Update>>;
pub enum Request {
    Join(u64, Output),
    Scheduled(String, tokio::sync::oneshot::Sender<Outcome>),
    Call(u64, Action, bool),
    Leave(u64),
}
const GRACE: Duration = Duration::from_secs(60);
#[derive(Default)]
struct Members {
    peers: VecDeque<(u64, Output)>,
    observing: HashSet<u64>,
    deadline: Option<Instant>,
    background: bool,
}
impl Members {
    fn controller(&self) -> Option<u64> {
        self.controller_peer().map(|p| p.0)
    }
    fn controller_peer(&self) -> Option<&(u64, Output)> {
        self.peers
            .iter()
            .find(|(id, _)| !self.observing.contains(id))
    }
    fn observe(&mut self, id: u64, observing: bool) {
        if observing {
            self.observing.insert(id);
        } else if self.observing.remove(&id)
            && let Some(index) = self.peers.iter().position(|p| p.0 == id)
            && let Some(peer) = self.peers.remove(index)
        {
            // Returning to the session joins the back of the controller queue.
            self.peers.push_back(peer);
        }
    }
    fn remove(&mut self, id: u64) {
        self.observing.remove(&id);
        self.peers.retain(|p| p.0 != id);
    }
    fn close_at(&mut self, busy: bool) -> Option<Instant> {
        if !busy {
            self.background = false;
        }
        if self.background || !self.peers.is_empty() {
            self.deadline = None;
            return None;
        }
        if !busy {
            return Some(Instant::now());
        }
        Some(*self.deadline.get_or_insert_with(|| Instant::now() + GRACE))
    }
    fn broadcast(&mut self, msg: Update) {
        let msg = Arc::new(msg);
        self.peers
            .retain(|(_, out)| out.try_send(msg.clone()).is_ok());
    }
    fn state(&mut self, state: &AppState, same_history: bool) {
        let mut assigned = false;
        self.peers.retain(|(id, out)| {
            let observer = self.observing.contains(id);
            let mut next = state.clone();
            if same_history {
                next.history = Arc::from([]);
                next.turn_changes = Default::default();
            }
            next.levels.session.read_only |= assigned || observer;
            // The first successful send is the controller, including when
            // a previous controller was evicted for falling behind.
            let sent = out
                .try_send(Arc::new(Update::State {
                    state: Box::new(next),
                    same_history,
                }))
                .is_ok();
            assigned |= sent && !observer;
            sent
        });
    }
}

fn snapshot(app: &App, observer: bool) -> AppState {
    let mut state = app.state();
    state.levels.session.read_only = observer || app.is_read_only();
    state.levels.session.id = app.live_id();
    state
}
async fn execute(app: &App, action: Action) -> Result<CommandResult, Report> {
    match action {
        Action::Apply(cmd) => app
            .apply(cmd)
            .await
            .map_err(|e| oven_app::errors::report(&e, Code::RequestFailed)),
        Action::Rename { id, title } => app
            .rename_session(&id, title)
            .await
            .map(|_| CommandResult::Applied)
            .map_err(|e| oven_app::errors::report(&e, Code::RenameFailed)),
        Action::Observe(_)
        | Action::DesktopBrowser(_)
        | Action::BrowserReply(..)
        | Action::HistoryPage(_) => {
            Err(Report::new(Code::RequestFailed, "unexpected browser frame"))
        }
        Action::Detach => Ok(CommandResult::Applied),
    }
}

impl Members {
    fn join(&mut self, id: u64, out: Output, app: &App, stream: &crate::stream::Stream) {
        let Some(live) = stream.snapshot() else {
            let _ = out.try_send(Arc::new(Update::Error(
                "Live turn too large. Reopen after it finishes.".into(),
            )));
            return;
        };
        let ready = Update::Ready {
            supports_browser: true,
            live,
            state: Box::new(snapshot(app, self.controller().is_some())),
            seq: stream.seq,
            notice: app.startup_notice().map(str::to_owned),
            slash: app.slash_commands(),
        };
        if out.try_send(Arc::new(ready)).is_ok() {
            self.peers.push_back((id, out));
        }
    }

    async fn call(&mut self, id: u64, app: &App, action: Action, desktop: bool) {
        let Some(out) = self.peers.iter().find(|p| p.0 == id).map(|p| p.1.clone()) else {
            return;
        };
        let child_turn = matches!(
            action,
            Action::Apply(oven_app::Command::FollowUpSubagent { .. })
        );
        let result = if let Action::Observe(observing) = action {
            self.observe(id, observing);
            Ok(CommandResult::Applied)
        } else if self.controller() != Some(id) || app.is_read_only() {
            Err(Report::new(Code::SessionLocked, "read-only session"))
        } else {
            execute(app, action).await
        };
        if desktop
            && (matches!(
                result,
                Ok(CommandResult::Submitted(_) | CommandResult::Accepted(_))
            ) || child_turn && matches!(result, Ok(CommandResult::Applied)))
        {
            self.background = true;
        }
        if let Ok(CommandResult::Submitted(input)) = &result
            && matches!(
                input.input,
                Input::Chat(_) | Input::Images { .. } | Input::Shell(_)
            )
        {
            let echo = Arc::new(Update::Echo(input.clone()));
            self.peers
                .retain(|(peer_id, peer)| *peer_id == id || peer.try_send(echo.clone()).is_ok());
        }
        let update = match result {
            Ok(result) => Update::Reply(Ok(result)),
            Err(error) => Update::Rejected(error),
        };
        if out.try_send(Arc::new(update)).is_err() {
            self.remove(id);
        }
    }
}

pub(super) fn busy(state: &AppState) -> bool {
    !state.levels.phase.is_idle()
        || !state.queued_inputs.is_empty()
        || state
            .levels
            .subagents
            .iter()
            .any(|node| node.status.is_active())
}

#[derive(Default)]
struct Scheduled {
    done: Option<tokio::sync::oneshot::Sender<Outcome>>,
    error: Option<String>,
    outcome: Option<Outcome>,
}

impl Scheduled {
    fn finish_input(&mut self, end: Option<TurnEnd>) {
        self.outcome = Some(match end {
            Some(TurnEnd::Completed(_)) => Outcome::Completed,
            Some(TurnEnd::Cancelled(_)) => Outcome::Cancelled,
            _ => Outcome::Failed(self.error.take().unwrap_or_else(|| "Turn failed".into())),
        });
    }

    fn settled(&mut self) {
        if let Some(outcome) = self.outcome.take()
            && let Some(done) = self.done.take()
        {
            let _ = done.send(outcome);
        }
    }
}

pub async fn run(
    app: App,
    mut rx: mpsc::Receiver<Request>,
    directory: crate::Directory,
    mut browser: BrowserHost,
) {
    let mut changes = app.watch_state();
    let mut events = app.subscribe_session();
    let mut last = snapshot(&app, false);
    let mut end = None;
    let mut members = Members::default();
    let mut stream = crate::stream::Stream::default();
    let mut expires: Option<Instant> = None;
    let mut started = false;
    let mut scheduled = Scheduled::default();
    let mut desktops = std::collections::HashSet::new();
    let mut pending: Option<BrowserCall> = None;
    let mut serial = 0;
    loop {
        let previous = members.controller();
        let mut changed = false;
        // All publishers and this loop share a current-thread executor.
        // Drain published work before admitting a new reader. No await
        // separates reading the snapshot from registering its subscriber.
        tokio::select! {
            biased;
            _ = async {
                if let Some(deadline) = expires { tokio::time::sleep_until(deadline).await }
            }, if expires.is_some() => break,
            Some(item) = events.recv() => {
                match item {
                    SessionEvent::Submitted(input) => {
                        stream.remember(&AppEventKind::InputStarted(input));
                        continue;
                    }
                    SessionEvent::InputFinished if scheduled.done.is_some() && scheduled.outcome.is_none() => {
                        stream.clear();
                        scheduled.finish_input(end);
                        changed = true;
                    }
                    SessionEvent::HistoryCommitted | SessionEvent::InputFinished => {
                        stream.clear();
                        continue;
                    }
                    SessionEvent::Published(event) => {
                        if scheduled.done.is_some() && let AppEventKind::Error(report) = &event.kind {
                            scheduled.error = Some(report.to_string());
                        }
                        if let AppEventKind::Agent(a) = &event.kind
                            && a.agent_id == last.levels.agent_id
                            && let Some(result) = TurnEnd::from_event(a)
                        {
                            end = Some(result);
                        }
                        // Frontends rebuild on HistoryChanged. Publish the replacement
                        // history first, even when the watch notification is still queued.
                        if matches!(event.kind, AppEventKind::HistoryChanged { .. }) {
                            let state = snapshot(&app, false);
                            members.state(&state, false);
                            stream.clear();
                            directory.publish(&app, &state, end);
                            last = state;
                        }
                        let update = stream.push(&event.kind, changes.borrow().levels.phase.is_active());
                        members.broadcast(update);
                    }
                }
            }
            result = changes.changed() => {
                if result.is_err() { break }
                changed = true;
            }
            _ = async { if let Some(call) = &mut pending { call.reply.closed().await } }, if pending.is_some() => {
                if let Some((_, out)) = members.controller_peer() {
                    let _ = out.try_send(Arc::new(Update::CancelBrowser(serial)));
                }
                pending = None;
            }
            Some(call) = browser.calls.recv(), if pending.is_none() => {
                if *browser.controller.borrow() == Some(call.owner)
                    && let Some((_, out)) = members.controller_peer()
                    && !call.reply.is_closed() {
                    serial += 1;
                    if out.try_send(Arc::new(Update::Browser(serial, call.action.clone()))).is_ok() {
                        pending = Some(call);
                    }
                }
            }
            request = rx.recv() => match request {
                None => break,
                Some(Request::Scheduled(prompt, done)) => {
                    started = true;
                    match app.submit(Input::Chat(prompt)).await {
                        Ok(_) => {
                            scheduled.done = Some(done);
                            members.background = true;
                            changed = true;
                        }
                        Err(e) => {
                            let _ = done.send(Outcome::Failed(e.to_string()));
                            break;
                        }
                    }
                }
                Some(Request::Join(id, out)) => {
                    started = true;
                    members.join(id, out, &app, &stream);
                }
                Some(Request::Leave(id)) => members.remove(id),
                Some(Request::Call(id, Action::DesktopBrowser(enabled), _)) => {
                    if enabled && members.peers.iter().any(|(peer,_)| *peer == id) {
                        desktops.insert(id);
                    } else {
                        desktops.remove(&id);
                    }
                }
                Some(Request::Call(id, Action::BrowserReply(seq, result), _)) => {
                    if seq == serial && pending.as_ref().is_some_and(|c| c.owner == id)
                        && let Some(call) = pending.take() {
                        let _ = call.reply.send(result);
                    }
                }
                Some(Request::Call(id, action, desktop)) => members.call(id, &app, action, desktop).await,
            },
        }
        if changed || previous != members.controller() {
            let state = snapshot(&app, false);
            let same = Arc::ptr_eq(&last.history, &state.history);
            members.state(&state, same);
            directory.publish(&app, &state, end);
            last = state;
        }
        desktops.retain(|id| members.peers.iter().any(|(peer, _)| peer == id));
        let owner = members
            .controller()
            .filter(|id| desktops.contains(id) && !app.is_read_only());
        if *browser.controller.borrow() != owner {
            if let Some(call) = pending.take()
                && let Some((_, out)) = members.peers.iter().find(|(id, _)| *id == call.owner)
            {
                let _ = out.try_send(Arc::new(Update::CancelBrowser(serial)));
            }
            browser.controller.send_replace(owner);
        }
        if !started {
            continue;
        }
        // Drain the terminal event and publish the idle snapshot before
        // removing a session whose last viewer has already detached.
        let active = busy(&last) || busy(&changes.borrow());
        if !active {
            scheduled.settled();
        }
        expires = members.close_at(active || scheduled.done.is_some());
        if expires.is_some_and(|d| d <= Instant::now()) {
            break;
        }
    }
    rx.close();
    app.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn observing_preserves_subagents_without_claiming_control() {
        let mut members = Members::default();
        members.peers.push_back((1, mpsc::channel(1).0));
        members.observe(1, true);
        assert_eq!(members.controller(), None);
        assert_eq!(members.close_at(false), None);
        members.peers.push_back((2, mpsc::channel(1).0));
        assert_eq!(members.controller(), Some(2));
        members.observe(1, false);
        assert_eq!(members.controller(), Some(2));
        members.remove(2);
        assert_eq!(members.controller(), Some(1));
        members.remove(1);
        assert!(members.close_at(false).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn background_ownership_ends_with_the_work() {
        let mut members = Members {
            background: true,
            ..Default::default()
        };
        assert_eq!(members.close_at(true), None);
        tokio::time::advance(GRACE * 2).await;
        assert_eq!(members.close_at(true), None);
        assert_eq!(members.close_at(false), Some(Instant::now()));
        assert_eq!(members.close_at(true), Some(Instant::now() + GRACE));
    }

    #[tokio::test(start_paused = true)]
    async fn fifo_and_reconnect_cancel_the_previous_deadline() {
        let mut m = Members::default();
        for id in [3, 1, 2] {
            m.peers.push_back((id, mpsc::channel(1).0));
        }
        assert_eq!(m.controller(), Some(3));
        m.remove(3);
        assert_eq!(m.controller(), Some(1));
        m.remove(1);
        assert_eq!(m.controller(), Some(2));
        m.remove(2);
        let expiry = m.close_at(true).unwrap();
        tokio::time::advance(Duration::from_secs(59)).await;
        assert_eq!(m.close_at(true), Some(expiry));
        m.peers.push_back((4, mpsc::channel(1).0));
        assert_eq!(m.close_at(true), None);
        m.remove(4);
        assert_eq!(m.close_at(true), Some(Instant::now() + GRACE));
        assert_eq!(m.close_at(false), Some(Instant::now()));
    }

    #[tokio::test(start_paused = true)]
    async fn background_work_keeps_an_idle_session_alive_until_it_finishes() {
        use oven_proto::{AgentId, AppPhase, NodeInfo, NodeStatus, TurnId};
        let root = tempfile::tempdir().unwrap();
        let seed = oven_app::AppBuilder::new(root.path())
            .open_interactive()
            .await
            .unwrap();
        let mut state = seed.state();
        seed.shutdown().await;
        state.levels.phase = AppPhase::Idle;
        state.levels.session.id = Some("background".into());
        state.levels.subagents = Arc::new(vec![NodeInfo {
            dialog: Default::default(),
            id: AgentId(2),
            name: "task#2".into(),
            role: "task".into(),
            label: "work".into(),
            background: true,
            parent: state.levels.agent_id,
            status: NodeStatus::Pending,
            usage: Default::default(),
            tool_calls: 0,
            steps: 0,
            started_at: 0,
            finished_at: None,
        }]);
        let (app, mut bridge) = App::connected(root.path().to_owned(), state, None, Vec::new());
        let (tx, rx) = mpsc::channel(4);
        let directory = crate::Directory::default();
        let actor = tokio::spawn(run(
            app,
            rx,
            directory.clone(),
            oven_app::browser::channel().1,
        ));
        let (out, mut updates) = mpsc::channel(4);
        tx.send(Request::Join(1, out)).await.unwrap();
        updates.recv().await.unwrap();
        tx.send(Request::Leave(1)).await.unwrap();
        while updates.recv().await.is_some() {}
        assert!(
            matches!(directory.subscribe().0.as_ref(), Update::Directory(list) if list.iter().any(|s| s.active))
        );
        tokio::time::advance(Duration::from_secs(30)).await;
        bridge.state.send_modify(|s| {
            Arc::make_mut(&mut s.levels.subagents)[0].status =
                NodeStatus::Running { turn_id: TurnId(1) };
        });
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_secs(29)).await;
        assert!(bridge.calls.try_recv().is_err());
        bridge.state.send_modify(|s| {
            Arc::make_mut(&mut s.levels.subagents)[0].status = NodeStatus::Completed;
        });
        let (action, reply) = tokio::time::timeout(Duration::from_millis(10), bridge.calls.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(action, Action::Detach));
        reply.send(Ok(CommandResult::Applied)).unwrap();
        actor.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn expiry_wins_over_a_join_already_queued_at_the_deadline() {
        use oven_proto::{AppPhase, TurnId};
        let root = tempfile::tempdir().unwrap();
        let seed = oven_app::AppBuilder::new(root.path())
            .open_interactive()
            .await
            .unwrap();
        let mut state = seed.state();
        seed.shutdown().await;
        state.levels.phase = AppPhase::Awaiting { turn_id: TurnId(1) };
        state.levels.session.id = Some("waiting".into());
        let (app, mut bridge) = App::connected(root.path().to_owned(), state, None, Vec::new());
        let (tx, rx) = mpsc::channel(4);
        let actor = tokio::spawn(run(
            app,
            rx,
            crate::Directory::default(),
            oven_app::browser::channel().1,
        ));
        let (first, mut updates) = mpsc::channel(4);
        tx.send(Request::Join(1, first)).await.unwrap();
        updates.recv().await.unwrap();
        tx.send(Request::Leave(1)).await.unwrap();
        while updates.recv().await.is_some() {}
        tokio::time::advance(GRACE - Duration::from_secs(1)).await;
        let (second, mut resumed) = mpsc::channel(4);
        tx.send(Request::Join(2, second)).await.unwrap();
        resumed.recv().await.unwrap();
        tokio::time::advance(Duration::from_secs(2)).await;
        assert!(!actor.is_finished());
        tx.send(Request::Leave(2)).await.unwrap();
        while resumed.recv().await.is_some() {}
        tokio::time::advance(GRACE).await;
        let (late, mut replies) = mpsc::channel(4);
        let _ = tx.try_send(Request::Join(3, late));
        let (action, reply) = bridge.calls.recv().await.unwrap();
        assert!(matches!(action, Action::Detach));
        reply.send(Ok(CommandResult::Applied)).unwrap();
        actor.await.unwrap();
        assert!(replies.recv().await.is_none());
    }
}
