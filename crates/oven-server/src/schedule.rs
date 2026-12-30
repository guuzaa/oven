//! The scheduler serializes changes and reserves each occurrence on disk before
//! handing the prompt to a fresh, attachable session.
mod persistence;
use super::{Server, runtime::Launch, session::Request};
use anyhow::{Context, Result, ensure};
use chrono::{Local, TimeZone};
use oven_host::environment::{self, Environment};
use oven_proto::schedule::{Operation, Outcome, Response, Run, Schedule, Timing};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

pub(super) enum Message {
    Manage(Operation, oneshot::Sender<Response>),
    Opened(String, String),
    Finished(String, Outcome),
}

pub(super) struct Scheduler {
    path: PathBuf,
    tasks: Vec<Schedule>,
    error: Option<String>,
    environment: Option<Environment>,
    retry: Option<i64>,
}

fn next(timing: &Timing, now: i64) -> Result<i64> {
    match *timing {
        Timing::Once(at) => {
            ensure!(
                at > now && chrono::DateTime::from_timestamp(at, 0).is_some(),
                "Choose a future date and time"
            );
            Ok(at)
        }
        Timing::Minutes(minutes) => {
            ensure!(minutes > 0, "Interval must be at least one minute");
            Ok(now + i64::from(minutes) * 60)
        }
        Timing::Daily { hour, minute } => {
            let mut day = Local
                .timestamp_opt(now, 0)
                .single()
                .context("Invalid date")?
                .date_naive();
            // Skip a nonexistent local time. Only run once on a fall-back day.
            for _ in 0..3 {
                let local = day.and_hms_opt(hour, minute, 0).context("Use HH:MM")?;
                if let Some(at) = Local.from_local_datetime(&local).earliest()
                    && at.timestamp() > now
                {
                    return Ok(at.timestamp());
                }
                day = day.succ_opt().context("Invalid date")?;
            }
            anyhow::bail!("No matching local time")
        }
    }
}

impl Scheduler {
    pub async fn load(path: PathBuf) -> Self {
        let source = path.clone();
        let (tasks, error) = match oven_store::blocking(move || persistence::load(&source)).await {
            Ok(tasks) => (tasks, None),
            Err(e) => (
                vec![],
                Some(format!(
                    "Cannot load schedules from {}: {e}",
                    path.parent().unwrap().display()
                )),
            ),
        };
        Self {
            path,
            tasks,
            error,
            environment: None,
            retry: None,
        }
    }

    pub fn running_count(&self) -> usize {
        self.tasks.iter().filter(|task| task.running()).count()
    }

    pub fn set_environment(&mut self, environment: Environment) {
        self.environment = Some(environment);
    }

    pub fn has_work(&self) -> bool {
        self.retry.is_some() || self.tasks.iter().any(|s| s.running() || s.next.is_some())
    }

    pub fn wait(&self) -> Duration {
        let now = Local::now().timestamp();
        let due = self
            .tasks
            .iter()
            .filter(|s| !s.running())
            .filter_map(|s| s.next)
            .min();
        // Periodically recheck wall time after sleep and clock changes.
        let wake = self.retry.or(due);
        Duration::from_secs(wake.map_or(3600, |at| at.saturating_sub(now).clamp(0, 30) as u64))
    }

    async fn persist(
        &self,
        tasks: &[Schedule],
        launch: Option<&Schedule>,
        removed: Option<String>,
    ) -> Result<()> {
        let path = self.path.clone();
        let launch = launch.map(|s| s.id.clone());
        let tasks = tasks.to_vec();
        oven_store::blocking(move || {
            persistence::save(&path, &tasks, launch.as_deref(), removed.as_deref())
        })
        .await?;
        Ok(())
    }

    async fn manage(&mut self, op: Operation, server: &Arc<Server>) -> Result<()> {
        if let Some(error) = &self.error {
            anyhow::bail!("{error}");
        }
        if matches!(op, Operation::List) {
            return Ok(());
        }
        let now = Local::now().timestamp();
        let mut tasks = self.tasks.clone();
        let mut launch = None;
        let mut removed = None;
        match op {
            Operation::List => unreachable!(),
            Operation::Save { id, mut task } => {
                task.name = task.name.trim().to_owned();
                task.prompt = task.prompt.trim().to_owned();
                ensure!(
                    !task.name.is_empty() && !task.prompt.is_empty(),
                    "Name and prompt are required"
                );
                ensure!(
                    task.root.is_absolute() && task.root.is_dir(),
                    "Invalid workspace"
                );
                task.root = task.root.canonicalize()?;
                let at = next(&task.timing, now)?;
                if let Some(id) = id {
                    let item = find(&mut tasks, &id)?;
                    ensure!(!item.running(), "Task is running");
                    ensure!(task.root == item.task.root, "Workspace changed");
                    item.task = task;
                    item.next = Some(at);
                } else {
                    tasks.push(Schedule {
                        id: Uuid::new_v4().to_string(),
                        task,
                        next: Some(at),
                        last: None,
                    });
                }
            }
            Operation::Enable(id, enabled) => {
                let item = find(&mut tasks, &id)?;
                item.next = enabled.then(|| next(&item.task.timing, now)).transpose()?;
            }
            Operation::PauseWorkspace { root, enabled } => {
                // A confirmation covers only the enabled tasks that the user saw.
                let mut paused = Vec::new();
                for row in tasks.iter_mut().filter(|row| row.task.root == root) {
                    ensure!(!row.running(), "Task is running");
                    if row.next.take().is_some() {
                        paused.push(row.id.clone());
                    }
                }
                ensure!(
                    paused == enabled,
                    "Scheduled tasks changed. Review the workspace again."
                );
                if paused.is_empty() {
                    return Ok(());
                }
            }
            Operation::Delete(id) => {
                ensure!(!find(&mut tasks, &id)?.running(), "Task is running");
                tasks.retain(|s| s.id != id);
                removed = Some(id);
            }
            Operation::Run(id) => {
                let item = find(&mut tasks, &id)?;
                ensure!(!item.running(), "Task is running");
                if item.next.is_some_and(|at| at <= now) {
                    item.next = match item.task.timing {
                        Timing::Once(_) => None,
                        _ => Some(next(&item.task.timing, now)?),
                    };
                }
                item.last = Some(Run {
                    started: now,
                    session: None,
                    outcome: Outcome::Running,
                });
                launch = Some(item.clone());
            }
        }
        self.persist(&tasks, launch.as_ref(), removed).await?;
        self.tasks = tasks;
        self.retry = None;
        if let Some(item) = launch {
            let server = server.clone();
            let env = self
                .environment
                .clone()
                .unwrap_or_else(environment::capture);
            tokio::spawn(async move {
                let result = run(&server, &item, env)
                    .await
                    .unwrap_or_else(|e| Outcome::Failed(e.to_string()));
                let _ = server.schedule(Message::Finished(item.id, result)).await;
            });
        }
        Ok(())
    }

    async fn flush(&mut self) {
        self.retry = match self.persist(&self.tasks, None, None).await {
            Ok(()) => None,
            Err(error) => {
                eprintln!("Failed to persist schedule status: {error}");
                Some(Local::now().timestamp() + 30)
            }
        };
    }

    pub async fn tick(&mut self, server: &Arc<Server>) {
        let now = Local::now().timestamp();
        if let Some(item) = self
            .tasks
            .iter()
            .find(|s| !s.running() && s.next.is_some_and(|at| at <= now))
        {
            if let Err(error) = self.manage(Operation::Run(item.id.clone()), server).await {
                eprintln!("Failed to reserve scheduled run: {error}");
                self.retry = Some(now + 30);
            }
        } else if self.retry.is_some() {
            self.flush().await;
        }
    }

    pub async fn handle(&mut self, msg: Message, server: &Arc<Server>) {
        match msg {
            Message::Manage(op, reply) => {
                let result = self
                    .manage(op, server)
                    .await
                    .map(|()| self.tasks.clone())
                    .map_err(|e| e.to_string());
                let _ = reply.send(result);
            }
            Message::Opened(id, session) => {
                if let Ok(item) = find(&mut self.tasks, &id)
                    && let Some(run) = &mut item.last
                {
                    run.session = Some(session);
                    self.flush().await;
                }
            }
            Message::Finished(id, outcome) => {
                if let Ok(item) = find(&mut self.tasks, &id)
                    && let Some(run) = &mut item.last
                {
                    run.outcome = outcome;
                    self.flush().await;
                }
            }
        }
    }
}

fn find<'a>(tasks: &'a mut [Schedule], id: &str) -> Result<&'a mut Schedule> {
    tasks
        .iter_mut()
        .find(|s| s.id == id)
        .context("Unknown scheduled task")
}

async fn run(server: &Arc<Server>, item: &Schedule, env: Environment) -> Result<Outcome> {
    let root = item.task.root.clone();
    ensure!(
        root.is_dir() && root.canonicalize()? == root,
        "Workspace missing or moved"
    );
    let (tx, rx) = mpsc::channel(64);
    let app = Launch {
        root,
        id: None,
        access: Default::default(),
        env,
    }
    .start(server.clone(), rx)
    .await?;
    let (done, result) = oneshot::channel();
    let id = app.live_id().context("No session ID")?;
    server.sessions.lock().await.push(super::Session {
        app,
        tx: tx.clone(),
        access: Default::default(),
    });
    tx.send(Request::Scheduled(item.task.prompt.clone(), done))
        .await
        .map_err(|_| anyhow::anyhow!("Session closed"))?;
    server
        .schedule(Message::Opened(item.id.clone(), id))
        .await?;
    Ok(result.await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_run_is_strictly_in_the_future() {
        let now = Local
            .with_ymd_and_hms(2026, 12, 25, 8, 30, 0)
            .single()
            .unwrap()
            .timestamp();
        let daily = Timing::Daily {
            hour: 8,
            minute: 30,
        };
        assert_eq!(next(&daily, now - 1).unwrap(), now);
        assert_eq!(
            next(&daily, now).unwrap(),
            Local
                .with_ymd_and_hms(2026, 12, 26, 8, 30, 0)
                .single()
                .unwrap()
                .timestamp()
        );
        assert!(
            next(
                &Timing::Daily {
                    hour: 24,
                    minute: 0
                },
                now
            )
            .is_err()
        );
        assert_eq!(next(&Timing::Minutes(15), now).unwrap(), now + 900);
        assert!(next(&Timing::Minutes(0), now).is_err());
        assert!(next(&Timing::Once(now), now).is_err());
    }

    #[tokio::test]
    async fn interrupted_once_is_not_replayed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("schedules.json");
        let data = serde_json::json!([{
            "id":"task", "task":{"root":dir.path(),"name":"daily","prompt":"report","timing":{"Once":1}},
            "next":null,"last":{"started":1,"session":"s","outcome":"Running"}
        }]);
        tokio::fs::write(&path, data.to_string()).await.unwrap();
        let scheduler = Scheduler::load(path).await;
        assert!(!scheduler.has_work());
        assert_eq!(
            scheduler.tasks[0].last.as_ref().unwrap().outcome,
            Outcome::Interrupted
        );
    }
}
