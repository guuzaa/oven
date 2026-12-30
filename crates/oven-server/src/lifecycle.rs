//! One owner serializes client admission, background registration and exit.
//! A session or a scheduled run can outlive the connection that started it.
use super::{
    Server,
    schedule::{self, Scheduler},
    transport::{Listener, publish},
    wire,
};
use anyhow::Result;
use oven_host::environment::Environment;
use oven_proto::local::management::ServerActivity;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
    time::sleep,
};

pub(super) enum Control {
    Desktop(Environment, oneshot::Sender<()>),
    Status(oneshot::Sender<ServerActivity>),
    Stop(oneshot::Sender<Result<(), String>>),
    Schedule(schedule::Message),
    SessionClosed,
}

#[derive(PartialEq)]
enum Mode {
    OnDemand,
    Background,
}

pub async fn serve() -> Result<()> {
    let _guard = wire::lock("server.lock")?;
    let schedules = wire::schedule_home()?.join("schedules.json");
    let pid = wire::checked_entry("pid")?;
    let listener = Listener::bind("sessions")?;
    let sessions = wire::PublishedEntry::capture("sessions")?;
    publish(&pid, &std::process::id().to_string())?;
    let pid = wire::PublishedEntry::capture("pid")?;
    let _ = std::io::Write::write_all(&mut std::io::stdout(), b"1\n");
    let (loaded, catalog_ready) = watch::channel(false);
    tokio::task::spawn_blocking(move || {
        if let Some(path) = oven_app::dirs::model_cache_path() {
            oven_models::load_cache(&path);
        }
        loaded.send_replace(true);
    });
    let scheduler = Scheduler::load(schedules).await;
    let (control, messages) = tokio::sync::mpsc::channel(64);
    let server = Arc::new(Server {
        control,
        catalog_ready,
        opening: Default::default(),
        sessions: Default::default(),
        directory: Default::default(),
    });
    let result = run(listener, server, messages, scheduler).await;
    sessions.remove_if_unchanged();
    pid.remove_if_unchanged();
    result
}

async fn activity(
    server: &Server,
    scheduler: &Scheduler,
    clients: &mut JoinSet<Result<()>>,
) -> ServerActivity {
    // Completed connections can still be waiting in the join set. The
    // requesting task is waiting on its reply and cannot have finished.
    while clients.try_join_next().is_some() {}
    ServerActivity {
        clients: clients.len() - 1,
        sessions: server.sessions.lock().await.len(),
        running_schedules: scheduler.running_count(),
    }
}

async fn run(
    mut listener: Listener,
    server: Arc<Server>,
    mut messages: mpsc::Receiver<Control>,
    mut scheduler: Scheduler,
) -> Result<()> {
    let mut mode = Mode::OnDemand;
    let mut clients = JoinSet::new();
    let mut next = 0;
    loop {
        let idle = mode == Mode::OnDemand
            && clients.is_empty()
            && !scheduler.has_work()
            && server.sessions.lock().await.is_empty();
        let grace = if next == 0 {
            Duration::from_secs(5)
        } else {
            Duration::from_millis(30)
        };
        let wait = scheduler.wait();
        if wait.is_zero() {
            scheduler.tick(&server).await;
            continue;
        }
        tokio::select! {
            Some(message) = messages.recv() => match message {
                Control::Desktop(env, ready) => {
                    scheduler.set_environment(env);
                    mode = Mode::Background;
                    let _ = ready.send(());
                }
                Control::Status(reply) => {
                    let _ = reply.send(activity(&server, &scheduler, &mut clients).await);
                }
                Control::Stop(reply) => {
                    if activity(&server, &scheduler, &mut clients).await.idle() {
                        let _ = reply.send(Ok(()));
                        // Only the stop request remains. Flush its acknowledgement before exit.
                        let _ = clients.join_next().await;
                        return Ok(());
                    }
                    let _ = reply.send(Err("Quit Desktop and all TUI clients and finish active tasks first".into()));
                }
                Control::Schedule(msg) => scheduler.handle(msg, &server).await,
                Control::SessionClosed => {}
            },
            result = listener.accept() => {
                let socket = result?;
                next += 1;
                clients.spawn(server.clone().connection(socket, next));
            }
            _ = clients.join_next(), if !clients.is_empty() => {}
            _ = sleep(wait) => {}
            _ = sleep(grace), if idle => return Ok(()),
        }
    }
}
