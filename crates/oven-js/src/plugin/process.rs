//! One child per approved snapshot. The parent owns permissions, cancellation
//! and deadlines. Only the child loads the external source into QuickJS.
use super::{Bridge, Call, JsRuntime};
use crate::{TIMEOUT, err};
use oven_plugin::{Host, Registration, Request, Result, Runtime};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    io::{BufRead, Read, Write},
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{ChildStdin, ChildStdout, Command},
    sync::{mpsc, oneshot},
};
use tokio_util::sync::CancellationToken;

const WORKER: &str = "--oven-js-worker";
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Call before parsing arguments or starting the UI in executables that
/// support re-launching themselves as an isolated plugin worker.
pub fn init_plugin_processes() {
    crate::ptc::init();
    if std::env::args_os().nth(1).is_some_and(|a| a == WORKER) {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(err)
            .and_then(|rt| rt.block_on(child()));
        std::process::exit(i32::from(result.is_err()));
    }
    ENABLED.store(true, Ordering::Relaxed);
}

pub(super) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

#[derive(Serialize, Deserialize)]
enum Event {
    Ready(Result<Vec<Registration>>),
    Notify(String),
    Request(Request),
    Done(Result<Value>),
    Stopped(String),
}

// Bound both ends before allocating a frame, including on corrupt output.
const MAX_FRAME: usize = 16 * 1024 * 1024;
fn size(len: usize) -> Result<usize> {
    if len > MAX_FRAME {
        return Err("plugin message too large".into());
    }
    Ok(len)
}

fn send(event: Event) -> Result<()> {
    let bytes = serde_json::to_vec(&event).map_err(err)?;
    let len = size(bytes.len())? as u32;
    let mut out = std::io::stdout().lock();
    out.write_all(&len.to_be_bytes()).map_err(err)?;
    out.write_all(&bytes).map_err(err)?;
    out.flush().map_err(err)
}

fn receive<T: DeserializeOwned>() -> Result<T> {
    let mut input = std::io::stdin().lock();
    let mut len = [0; 4];
    input.read_exact(&mut len).map_err(err)?;
    let mut bytes = vec![0; size(u32::from_be_bytes(len) as usize)?];
    input.read_exact(&mut bytes).map_err(err)?;
    serde_json::from_slice(&bytes).map_err(err)
}

struct RemoteHost;
#[async_trait::async_trait]
impl Host for RemoteHost {
    async fn request(&self, req: Request) -> Result<Value> {
        send(Event::Request(req))?;
        receive()?
    }
}

// This process serves only one VM. Its synchronous pipe reads cannot block
// the application, which can terminate it even inside native code.
async fn child() -> Result<()> {
    let plugin = match JsRuntime
        .load(
            receive()?,
            Box::new(|text| {
                let _ = send(Event::Notify(text));
            }),
        )
        .await
    {
        Ok(plugin) => plugin,
        Err(e) => return send(Event::Ready(Err(e))),
    };
    send(Event::Ready(Ok(plugin.registrations().to_vec())))?;
    loop {
        // EOF between calls is a normal shutdown. EOF inside a frame is an error.
        if std::io::stdin().lock().fill_buf().map_err(err)?.is_empty() {
            return Ok(());
        }
        let (key, input): (String, String) = receive()?;
        if key.is_empty() {
            plugin.release_turn();
            send(Event::Done(Ok(Value::Null)))?;
            continue;
        }
        let [ctx, args] = serde_json::from_str(&input).map_err(err)?;
        let result = plugin.invoke(&key, ctx, args, &RemoteHost).await;
        if !plugin.active() {
            return send(Event::Stopped(
                result.err().unwrap_or_else(|| "plugin stopped".into()),
            ));
        }
        send(Event::Done(result))?;
    }
}

struct Pipe {
    input: ChildStdin,
    output: ChildStdout,
    notify: Box<dyn Fn(String) + Send>,
}

impl Pipe {
    async fn write(&mut self, value: impl Serialize) -> Result<()> {
        let bytes = serde_json::to_vec(&value).map_err(err)?;
        self.input
            .write_u32(size(bytes.len())? as u32)
            .await
            .map_err(err)?;
        self.input.write_all(&bytes).await.map_err(err)
    }

    async fn next(&mut self) -> Result<Event> {
        loop {
            let len = self
                .output
                .read_u32()
                .await
                .map_err(|_| "plugin worker exited unexpectedly")?;
            let mut bytes = vec![0; size(len as usize)?];
            self.output.read_exact(&mut bytes).await.map_err(err)?;
            match serde_json::from_slice(&bytes).map_err(err)? {
                Event::Notify(text) => (self.notify)(text),
                event => return Ok(event),
            }
        }
    }

    async fn call(
        &mut self,
        key: String,
        input: String,
        bridge: Option<Bridge>,
    ) -> Result<Result<Value>> {
        self.write((key, input)).await?;
        loop {
            match self.next().await? {
                Event::Request(req) => {
                    let (tx, rx) = oneshot::channel();
                    bridge
                        .as_ref()
                        .ok_or("unexpected host request")?
                        .send((req, tx))
                        .await
                        .map_err(err)?;
                    self.write(rx.await.map_err(err)?).await?;
                }
                Event::Done(result) => return Ok(result),
                Event::Stopped(e) => return Err(e),
                _ => return Err("unexpected plugin event".into()),
            }
        }
    }
}

pub(super) async fn supervise(
    source: String,
    stop: CancellationToken,
    notify: Box<dyn Fn(String) + Send>,
    mut rx: mpsc::Receiver<Call>,
    ready: oneshot::Sender<Result<Vec<Registration>>>,
) {
    let _exit = stop.clone().drop_guard();
    let spawn = std::env::current_exe().and_then(|exe| {
        let mut cmd = Command::new(exe);
        oven_host::environment::configure(&mut cmd);
        cmd.arg(WORKER)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
    });
    let mut child = match spawn {
        Ok(child) => child,
        Err(e) => {
            let _ = ready.send(Err(format!("cannot start plugin worker: {e}")));
            return;
        }
    };
    let mut pipe = Pipe {
        input: child.stdin.take().unwrap(),
        output: child.stdout.take().unwrap(),
        notify,
    };
    let run = async {
        let init = async {
            pipe.write(source).await?;
            match pipe.next().await? {
                Event::Ready(entries) => entries,
                _ => Err("invalid plugin initialization".into()),
            }
        }
        .await;
        let failed = init.is_err();
        if ready.send(init).is_err() || failed {
            return;
        }
        loop {
            let job = tokio::select! {
                job = rx.recv() => match job { Some(job) => job, None => return },
                _ = child.wait() => return,
            };
            if job.cancel.is_cancelled() {
                continue;
            }
            let result = tokio::select! {
                biased;
                _ = job.cancel.cancelled() => return,
                r = tokio::time::timeout(TIMEOUT, pipe.call(job.key, job.input, job.bridge)) =>
                    r.unwrap_or_else(|_| Err("plugin timed out".into())),
                // During a host request the pipe is waiting for a reply, not reading EOF.
                _ = child.wait() => Err("plugin worker exited unexpectedly".into()),
            };
            match result {
                Ok(value) => {
                    let _ = job.reply.send(value);
                }
                Err(e) => {
                    rx.close();
                    let _ = job.reply.send(Err(e));
                    return;
                }
            }
        }
    };
    tokio::select! {
        _ = stop.cancelled() => {},
        _ = run => {},
    }
    stop.cancel();
    let _ = child.kill().await;
}
