//! QuickJS objects never leave their owning thread. Only JSON and owned requests cross it.
use oven_plugin::Result;
use rquickjs::{CatchResultExt, Context, Runtime};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    io::{Read, Write},
    process::Stdio,
    rc::Rc,
    time::{Duration, Instant},
};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

pub mod bundled;
mod checklist;
mod commands;
mod package;
mod plugin;
pub mod profile;
pub mod ptc;
pub mod tools;

pub use commands::command_source;
pub use plugin::{JsRuntime, init_plugin_processes};
const LIMIT: usize = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(2);
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

// The caller controls the environment and working directory for its worker.
fn worker_command(worker: &str) -> std::io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg(worker)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    Ok(command)
}

// Workers share length-prefixed framing. Each protocol validates its own limits
// before writing the header or allocating an inbound payload.
fn send_frame(
    value: impl serde::Serialize,
    check_size: impl FnOnce(usize) -> Result<usize>,
) -> Result<()> {
    let bytes = serde_json::to_vec(&value).map_err(err)?;
    let len = check_size(bytes.len())? as u32;
    let mut out = std::io::stdout().lock();
    out.write_all(&len.to_be_bytes()).map_err(err)?;
    out.write_all(&bytes).map_err(err)?;
    out.flush().map_err(err)
}

fn receive_frame(check_size: impl FnOnce(usize) -> Result<usize>) -> Result<Vec<u8>> {
    let mut input = std::io::stdin().lock();
    let mut len = [0; 4];
    input.read_exact(&mut len).map_err(err)?;
    let mut bytes = vec![0; check_size(u32::from_be_bytes(len) as usize)?];
    input.read_exact(&mut bytes).map_err(err)?;
    Ok(bytes)
}

fn tool_error(e: rquickjs::CaughtError<'_>) -> String {
    if let rquickjs::CaughtError::Exception(ex) = &e
        && let Some(message) = ex.message()
    {
        return message;
    }
    e.to_string()
}
fn initialize(ctx: &rquickjs::Ctx<'_>, source: &str) -> Result<()> {
    let value: rquickjs::Value = ctx.eval(source).catch(ctx).map_err(err)?;
    if value.is_promise() {
        return Err("async initialization unsupported".into());
    }
    Ok(())
}
struct Budget {
    rejected: bool,
    cancel: CancellationToken,
    deadline: Instant,
}
impl Budget {
    fn new(cancel: CancellationToken) -> Self {
        Self {
            cancel,
            rejected: false,
            deadline: Instant::now() + TIMEOUT,
        }
    }
    fn expired(&self) -> bool {
        self.cancel.is_cancelled() || Instant::now() >= self.deadline
    }
}
struct Vm {
    clock: Rc<RefCell<Budget>>,
    runtime: Runtime,
    context: Context,
}

impl Vm {
    fn new(cancel: CancellationToken) -> Result<Self> {
        let clock = Rc::new(RefCell::new(Budget::new(cancel)));
        let runtime = Runtime::new().map_err(err)?;
        runtime.set_memory_limit(8 * 1024 * 1024);
        runtime.set_max_stack_size(512 * 1024);
        let rejected = clock.clone();
        runtime.set_host_promise_rejection_tracker(Some(Box::new(move |_, _, _, handled| {
            if !handled {
                rejected.borrow_mut().rejected = true;
            }
        })));
        let budget = clock.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || budget.borrow().expired())));
        let context = Context::full(&runtime).map_err(err)?;
        Ok(Self {
            clock,
            runtime,
            context,
        })
    }
}

fn envelope(result: Result<Value>) -> String {
    match result {
        Ok(v) => json!([null, v]),
        Err(e) => json!([e, null]),
    }
    .to_string()
}
