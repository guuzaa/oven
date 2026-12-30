//! Live, single-shot watches. A worker owns no session handle while asleep.
//! Stopping and completing compete for the same entry, so only one can win.
mod file;
mod request;

use super::shared::Shared;
use file::FileWatch;
use oven_agent::{CancellationToken, ProjectGuard, TurnContext};
use oven_host::{as_ms, now_ms};
use oven_proto::{Principal, WatchInfo};
use request::{Request, Target};
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak},
    time::Duration,
};
use tokio::{
    sync::{Notify, oneshot},
    time::{Instant, sleep_until, timeout, timeout_at},
};

const MAX_ACTIVE: usize = 8;
const MAX_RECENT: usize = 8;
const STARTUP_LIMIT: Duration = Duration::from_secs(5);
const NOT_ACTIVE: &str = "watch: no such active watch";
const DISABLED: &str = "watch: unavailable in this session";
type Ready = oneshot::Sender<Result<String, &'static str>>;

/// Check slash syntax without touching the workspace. The owner still validates
/// arguments and access when it receives the request.
pub fn valid_watch_args(args: &str) -> bool {
    Request::slash(args).is_ok()
}

#[derive(Debug, Default)]
pub(crate) struct Watches {
    owner: OnceLock<Owner>,
    registry: Mutex<Registry>,
    pub(super) triggered: Notify,
}

#[derive(Debug)]
struct Owner {
    session: Weak<Shared>,
    root: PathBuf,
}

#[derive(Debug, Default)]
struct Registry {
    next: u64,
    last_manual: Option<u64>,
    active: BTreeMap<u64, Job>,
    recent: VecDeque<(bool, String)>,
}

#[derive(Debug)]
struct Job {
    info: WatchInfo,
    model: bool,
    cancel: CancellationToken,
}

impl Target {
    async fn wait(
        self,
        root: PathBuf,
        project: ProjectGuard,
        duration: Duration,
        deadline: Instant,
        ready: impl FnOnce(),
    ) -> Result<&'static str, &'static str> {
        let Some(path) = self.path else {
            ready();
            sleep_until(deadline).await;
            return Ok("timer elapsed");
        };
        timeout_at(deadline, async {
            let file = FileWatch::open(root, project, path.into()).await?;
            file.wait(self.event, duration, ready).await
        })
        .await
        .unwrap_or(Ok("timed out"))
    }
}

impl Registry {
    fn publish(&self, shared: &Shared) {
        let rows = self.active.values().map(|job| job.info.clone()).collect();
        shared.state.send_modify(|s| {
            s.levels.watches = Arc::new(rows);
            s.levels.last_manual_watch = self.last_manual;
        });
    }

    fn list(&self, model: bool) -> String {
        let mut rows: Vec<_> = self
            .active
            .values()
            .filter(|job| !model || job.model)
            .map(|job| {
                let info = &job.info;
                let remaining = info.deadline_ms.saturating_sub(now_ms()).div_ceil(1000);
                let target = info.path.as_deref().unwrap_or("timer");
                format!(
                    "Watch #{} · {:?} · {target} · {remaining}s left",
                    info.id, info.event
                )
            })
            .collect();
        rows.extend(
            self.recent
                .iter()
                .filter(|(agent, _)| !model || *agent)
                .map(|(_, text)| text.clone()),
        );
        if rows.is_empty() {
            "No active watches. Use /watch change <file> or /watch after 10m.".into()
        } else {
            rows.join("\n")
        }
    }
}

impl Watches {
    pub(super) fn attach(&self, shared: &Arc<Shared>, root: PathBuf) {
        self.owner
            .set(Owner {
                session: Arc::downgrade(shared),
                root,
            })
            .expect("one owner per watch registry");
    }

    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn shared(&self) -> Result<Arc<Shared>, &'static str> {
        let shared = self
            .owner
            .get()
            .and_then(|owner| owner.session.upgrade())
            .ok_or(DISABLED)?;
        if shared.shutdown.is_cancelled() || shared.disabled.iter().any(|name| name == "watch") {
            return Err(DISABLED);
        }
        Ok(shared)
    }

    pub(super) fn slash(self: &Arc<Self>, args: &str) -> Result<String, &'static str> {
        self.apply(Request::slash(args)?, None, CancellationToken::new())
    }

    pub(crate) async fn tool(
        self: &Arc<Self>,
        args: &serde_json::Value,
        cx: &TurnContext,
    ) -> Result<String, String> {
        let request = Request::model(args)?;
        let starts = matches!(request, Request::Start(..));
        if starts && !cx.has_user() {
            return Err("watch: starting a watch requires an interactive turn".into());
        }
        if cx.principal() != Principal::Agent {
            return Err(DISABLED.into());
        }
        let (tx, rx) = oneshot::channel();
        let cancel = cx.cancellation.child_token();
        let text = self.apply(request, Some(tx), cancel.clone())?;
        if starts {
            return match timeout(STARTUP_LIMIT, rx).await {
                Ok(reply) => reply.map_err(|_| NOT_ACTIVE)?.map_err(String::from),
                Err(_) => {
                    cancel.cancel();
                    Err("watch: timed out opening the file".into())
                }
            };
        }
        Ok(text)
    }

    fn apply(
        self: &Arc<Self>,
        request: Request,
        ready: Option<Ready>,
        cancel: CancellationToken,
    ) -> Result<String, &'static str> {
        let shared = self.shared()?;
        let model = ready.is_some();
        let mut registry = self.lock();
        let (target, duration) = match request {
            Request::List => return Ok(registry.list(model)),
            Request::Stop(id) => {
                if let Some(id) = id {
                    let job = registry
                        .active
                        .get(&id)
                        .filter(|job| !model || job.model)
                        .ok_or(NOT_ACTIVE)?;
                    job.cancel.cancel();
                    registry.active.remove(&id);
                    registry.publish(&shared);
                    return Ok(format!("Watch #{id} · stopped"));
                }
                let count = registry.active.len();
                registry.cancel_active(&shared);
                return Ok(format!("Stopped {count} watches"));
            }
            Request::Start(target, duration) => (target, duration),
        };
        if registry.active.len() >= MAX_ACTIVE {
            return Err("watch: at most 8 active watches per session");
        }
        if cancel.is_cancelled() || !shared.project.current() {
            return Err(DISABLED);
        }
        registry.next += 1;
        let id = registry.next;
        let info = WatchInfo {
            id,
            event: target.event,
            path: target.path.clone(),
            deadline_ms: now_ms().saturating_add(as_ms(duration)),
            ready: false,
        };
        registry.active.insert(
            id,
            Job {
                info,
                model,
                cancel: cancel.clone(),
            },
        );
        registry.publish(&shared);
        drop(registry);
        let watches = Arc::downgrade(self);
        let root = self.owner.get().ok_or(DISABLED)?.root.clone();
        let project = shared.project.clone();
        let deadline = Instant::now() + duration;
        tokio::spawn(async move {
            let mut ready = ready;
            let wait = target.wait(root, project, duration, deadline, || {
                if let Some(registry) = watches.upgrade() {
                    registry.ready(id, ready.take());
                }
            });
            let result = tokio::select! {
                biased;
                () = cancel.cancelled() => Err("stopped"),
                result = wait => result,
            };
            if let Some(reply) = ready {
                let _ = reply.send(Err(result.err().unwrap_or("watch: startup timed out")));
            }
            if let Some(registry) = watches.upgrade() {
                registry.finish(id, result);
            }
        });
        Ok(format!("Watch #{id} · starting"))
    }

    fn ready(&self, id: u64, reply: Option<Ready>) {
        let Ok(shared) = self.shared() else { return };
        let mut registry = self.lock();
        let Some(job) = registry.active.get_mut(&id) else {
            return;
        };
        job.info.ready = true;
        registry.publish(&shared);
        if let Some(reply) = reply {
            let _ = reply.send(Ok(format!(
                "Watch #{id} started. The event will be reported once. Continue without polling."
            )));
        }
    }

    fn finish(&self, id: u64, result: Result<&'static str, &'static str>) {
        let Ok(shared) = self.shared() else { return };
        let mut registry = self.lock();
        let Some(job) = registry.active.remove(&id) else {
            return;
        };
        if !shared.project.current() {
            registry.clear(&shared);
            return;
        }
        let outcome = result.unwrap_or_else(|reason| reason);
        let mut text = format!("Watch #{id} · {outcome}");
        if !job.model {
            registry.last_manual = Some(id);
        } else if job.info.ready && !job.cancel.is_cancelled() {
            // Only a generated event and numeric ID reach the model.
            shared.inbox().push_watch(text.clone());
            self.triggered.notify_one();
        }
        if let Some(path) = job.info.path {
            text.push_str(" · ");
            text.push_str(&path);
        }
        registry.recent.push_front((job.model, text.clone()));
        registry.recent.truncate(MAX_RECENT);
        registry.publish(&shared);
        shared.notify(text);
    }

    pub(super) fn clear(&self, shared: &Shared) {
        self.lock().clear(shared);
    }

    pub(super) fn cancel_active(&self, shared: &Shared) {
        self.lock().cancel_active(shared);
    }
}

impl Registry {
    fn clear(&mut self, shared: &Shared) {
        self.recent.clear();
        shared.inbox().clear_watch_notices();
        if self.last_manual.take().is_some() && self.active.is_empty() {
            self.publish(shared);
        }
        self.cancel_active(shared);
    }

    fn cancel_active(&mut self, shared: &Shared) {
        if self.active.is_empty() {
            return;
        }
        for (_, job) in std::mem::take(&mut self.active) {
            job.cancel.cancel();
        }
        self.publish(shared);
    }
}

impl Drop for Watches {
    fn drop(&mut self) {
        for job in self.lock().active.values() {
            job.cancel.cancel();
        }
    }
}
