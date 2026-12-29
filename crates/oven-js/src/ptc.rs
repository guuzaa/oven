//! Single-use QuickJS process. The parent treats every frame as untrusted.
mod policy;
pub use policy::{
    Isolation, ProcessConsent, Revision, Settings, available, configured, user_config,
};
#[cfg(not(windows))]
mod sandbox;

use crate::{Budget, engine, err};
use futures::{StreamExt, stream};
use oven_plugin::{MAX_HOST_REQUESTS, Result};
use rquickjs::{CatchResultExt, CaughtError, Function, Object, Promise};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    cell::RefCell,
    io::{Read, Write},
    process::Stdio,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};
use tokio_util::sync::CancellationToken;

pub const SUPPORTED: bool = cfg!(any(
    target_os = "macos",
    all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    )
));
static INITIALIZED: AtomicBool = AtomicBool::new(false);
const WORKER: &str = "--oven-ptc-worker";
const MAX_CODE: usize = 32 * 1024;
const MAX_RESULT: usize = 32 * 1024;
const PREVIEW_BYTES: usize = 512;
const MAX_FRAME: usize = 128 * 1024;
const MAX_TOTAL: usize = 2 * 1024 * 1024;
const PARALLEL: usize = 4;
const DEADLINE: Duration = Duration::from_secs(15);

#[derive(Serialize, Deserialize)]
enum Message {
    Batch(Vec<(String, Value)>),
    Done(Result<(String, bool)>),
}

pub(crate) fn init() {
    INITIALIZED.store(true, Ordering::Relaxed);
    if std::env::args_os().nth(1).is_some_and(|arg| arg == WORKER) {
        let result = policy::start().and_then(|()| evaluate());
        let sent = send(Message::Done(result));
        std::process::exit(i32::from(sent.is_err()));
    }
}

fn size(n: usize, limit: usize) -> Result<usize> {
    if n > limit {
        return Err(format!("PTC byte limit exceeded ({limit})"));
    }
    Ok(n)
}

fn send(message: Message) -> Result<()> {
    let bytes = serde_json::to_vec(&message).map_err(err)?;
    let len = size(bytes.len(), MAX_FRAME)? as u32;
    let mut out = std::io::stdout().lock();
    out.write_all(&len.to_be_bytes()).map_err(err)?;
    out.write_all(&bytes).map_err(err)?;
    out.flush().map_err(err)
}

fn receive() -> Result<String> {
    let mut input = std::io::stdin().lock();
    let mut len = [0; 4];
    input.read_exact(&mut len).map_err(err)?;
    let mut bytes = vec![0; size(u32::from_be_bytes(len) as usize, MAX_TOTAL)?];
    input.read_exact(&mut bytes).map_err(err)?;
    String::from_utf8(bytes).map_err(err)
}

fn tool_error(error: CaughtError<'_>) -> String {
    // QuickJS adds two lines for AsyncFunction and ptc.js adds strict mode.
    const WRAPPER_LINES: usize = 3;
    let location = match &error {
        CaughtError::Exception(ex) => ex.stack().and_then(|stack| {
            let (_, frame) = stack.split_once("<input>:")?;
            let (line, _) = frame.split_once(':')?;
            line.parse::<usize>().ok()?.checked_sub(WRAPPER_LINES)
        }),
        _ => None,
    };
    let message = crate::tool_error(error);
    let message = &message[..message.floor_char_boundary(1024)];
    match location {
        Some(line) if line > 0 => format!("JS line {line}: {message}"),
        _ => message.to_owned(),
    }
}

fn evaluate() -> Result<(String, bool)> {
    let (code, allowed): (String, Vec<String>) = serde_json::from_str(&receive()?).map_err(err)?;
    size(code.len(), MAX_CODE)?;
    let budget = Rc::new(RefCell::new(Budget::new(CancellationToken::new())));
    let (_rt, vm) = engine(budget.clone())?;
    let result = vm.with(|ctx| {
        let init: Function = ctx
            .eval(include_str!("../../../runtime/js/ptc.js"))
            .catch(&ctx)
            .map_err(tool_error)?;
        let api: Object = init.call((code, allowed)).catch(&ctx).map_err(tool_error)?;
        let promise: Promise = api.get("result").map_err(err)?;
        let take: Function = api.get("take").map_err(err)?;
        let resume: Function = api.get("resume").map_err(err)?;
        loop {
            let result = promise.finish::<String>();
            if budget.borrow().expired() {
                return Err("PTC JavaScript time limit exceeded".into());
            }
            let calls: String = take.call(()).catch(&ctx).map_err(tool_error)?;
            size(calls.len(), MAX_FRAME)?;
            let batch: Vec<(String, Value)> = serde_json::from_str(&calls).map_err(err)?;
            if !matches!(result, Err(rquickjs::Error::WouldBlock)) {
                let text = result.catch(&ctx).map_err(tool_error)?;
                if !batch.is_empty() || budget.borrow().rejected {
                    return Err("PTC unawaited call or unhandled rejection".into());
                }
                if text.len() > MAX_RESULT {
                    let preview = &text[..text.floor_char_boundary(PREVIEW_BYTES)];
                    let summary = serde_json::json!({
                        "bytes": text.len(),
                        "preview": preview,
                        "hint": "Result exceeds 32 KiB. Filter and aggregate in JS before returning."
                    });
                    return Ok((summary.to_string(), true));
                }
                return Ok((text,false));
            }
            if batch.is_empty() {
                return Err("PTC promise stalled".into());
            }
            send(Message::Batch(batch))?;
            let wait = Instant::now();
            let replies = receive()?;
            budget.borrow_mut().deadline += wait.elapsed();
            resume
                .call::<_, ()>((replies,))
                .catch(&ctx)
                .map_err(tool_error)?;
        }
    });
    if budget.borrow().expired() {
        return Err("PTC JavaScript time limit exceeded".into());
    }
    result
}

fn append_response(reply: &mut Vec<u8>, result: Result<Value>, remaining: usize) -> Result<()> {
    if reply.len() > 1 {
        reply.push(b',');
    }
    let pair = match result {
        Ok(value) => (None, value),
        Err(message) => (Some(message), Value::Null),
    };
    serde_json::to_writer(&mut *reply, &pair).map_err(err)?;
    size(reply.len(), remaining)?;
    Ok(())
}

#[derive(Debug)]
pub struct Output {
    pub value: Value,
    pub truncated: bool,
}

pub async fn run<F, Fut>(code: &str, allowed: &[&str], host: F) -> Result<Output>
where
    F: Fn(String, Value) -> Fut,
    Fut: Future<Output = Result<Value>>,
{
    size(code.len(), MAX_CODE)?;
    const UNAVAILABLE: &str = "PTC requires an initialized executable and authorized isolation";
    if !INITIALIZED.load(Ordering::Relaxed) || !(SUPPORTED || cfg!(windows)) {
        return Err(UNAVAILABLE.into());
    }
    #[cfg(windows)]
    let consent = ProcessConsent::read().map_err(|_| UNAVAILABLE)?;
    let mut child = Command::new(std::env::current_exe().map_err(err)?)
        .arg(WORKER)
        .current_dir(std::env::temp_dir())
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(err)?;
    let mut input = child.stdin.take().ok_or("PTC stdin unavailable")?;
    let mut output = child.stdout.take().ok_or("PTC stdout unavailable")?;
    let mut deadline = tokio::time::Instant::now() + DEADLINE;
    #[cfg(windows)]
    input.write_all(policy::PROCESS_START).await.map_err(err)?;
    let mut reply = serde_json::to_vec(&(code, allowed)).map_err(err)?;
    let mut remaining = MAX_TOTAL;
    let mut calls = 0;
    loop {
        remaining -= size(reply.len(), remaining)?;
        let bytes = tokio::time::timeout_at(deadline, async {
            input.write_u32(reply.len() as u32).await.map_err(err)?;
            input.write_all(&reply).await.map_err(err)?;
            let len = output
                .read_u32()
                .await
                .map_err(|_| "PTC worker exited unexpectedly")?;
            let mut bytes = vec![0; size(len as usize, MAX_FRAME)?];
            output.read_exact(&mut bytes).await.map_err(err)?;
            Ok::<_, String>(bytes)
        })
        .await
        .map_err(|_| "PTC wall time limit exceeded")??;
        remaining -= size(bytes.len(), remaining)?;
        match serde_json::from_slice(&bytes).map_err(err)? {
            Message::Done(result) => {
                let (text, truncated) = result?;
                size(text.len(), MAX_RESULT)?;
                return Ok(Output {
                    value: serde_json::from_str(&text).map_err(err)?,
                    truncated,
                });
            }
            Message::Batch(batch) => {
                #[cfg(windows)]
                if !consent.valid() {
                    return Err("PTC authorization is no longer available".into());
                }
                calls += batch.len();
                if batch.is_empty() || calls > MAX_HOST_REQUESTS {
                    return Err("PTC host request limit exceeded".into());
                }
                if batch
                    .iter()
                    .any(|(name, args)| !allowed.contains(&name.as_str()) || !args.is_object())
                {
                    return Err("PTC unavailable operation".into());
                }
                if batch.len() > 1
                    && batch.iter().any(|(name, _)| {
                        matches!(
                            name.as_str(),
                            "applyEdits" | "proposeEdits" | "bash" | "createFile"
                        )
                    })
                {
                    return Err("await each edit or command separately".into());
                }
                let command = batch[0].0 == "bash";
                let requests = stream::iter(batch)
                    .map(|(name, args)| host(name, args))
                    .buffered(PARALLEL);
                tokio::pin!(requests);
                reply.clear();
                reply.push(b'[');
                if command {
                    // Host approval and the cancellable shell have independent deadlines.
                    let start = tokio::time::Instant::now();
                    let result = requests.next().await.ok_or("missing command")?;
                    deadline += start.elapsed();
                    append_response(&mut reply, result, remaining)?;
                } else {
                    while let Some(result) = tokio::time::timeout_at(deadline, requests.next())
                        .await
                        .map_err(|_| "PTC wall time limit exceeded")?
                    {
                        append_response(&mut reply, result, remaining)?;
                    }
                }
                reply.push(b']');
            }
        }
    }
}
