//! QuickJS objects never leave their owning thread. Only JSON and owned requests cross it.
use oven_plugin::Result;
use rquickjs::{CatchResultExt, Context};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};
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
fn engine(budget: Rc<RefCell<Budget>>) -> Result<(rquickjs::Runtime, Context)> {
    let rt = rquickjs::Runtime::new().map_err(err)?;
    rt.set_memory_limit(8 * 1024 * 1024);
    rt.set_max_stack_size(512 * 1024);
    let rejected = budget.clone();
    rt.set_host_promise_rejection_tracker(Some(Box::new(move |_, _, _, handled| {
        if !handled {
            rejected.borrow_mut().rejected = true;
        }
    })));
    rt.set_interrupt_handler(Some(Box::new(move || budget.borrow().expired())));
    let ctx = Context::full(&rt).map_err(err)?;
    Ok((rt, ctx))
}

fn envelope(result: Result<Value>) -> String {
    match result {
        Ok(v) => json!([null, v]),
        Err(e) => json!([e, null]),
    }
    .to_string()
}
