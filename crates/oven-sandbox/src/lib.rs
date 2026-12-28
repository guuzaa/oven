//! Offline, one command per MXC process. The live repository is never a
//! writable mount. File tools and import use the same workspace boundary.
pub mod files;
use files::Root;
use std::{sync::Arc, time::Duration};
use tokio::sync::{OnceCell, Semaphore};
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
pub struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub truncated: bool,
}

static PROBE: OnceCell<Result<(), String>> = OnceCell::const_new();
static SLOTS: std::sync::LazyLock<Arc<Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(Semaphore::new(4)));

pub fn status() -> Option<Result<(), String>> {
    PROBE.get().cloned()
}

/// A process-wide opt-in, fixed before the first probe. Never retry a
/// command with a different UI policy or accept this from tool arguments.
#[cfg(windows)]
pub fn container_ui_enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var_os("OVEN_MXC_WINDOWS_CONTAINER_UI").as_deref()
            == Some(std::ffi::OsStr::new("1"))
    });
    *ENABLED
}

pub async fn probe() -> Result<(), String> {
    PROBE
        .get_or_init(|| async {
            tokio::task::spawn_blocking(native::probe)
                .await
                .map_err(|e| e.to_string())?
        })
        .await
        .clone()
}

pub async fn run(
    root: Root,
    command: String,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<Output, String> {
    probe().await?;
    let token = cancel.child_token();
    let _on_drop = token.clone().drop_guard();
    let slot = tokio::select! {
        biased;
        ()=token.cancelled()=>return Err("cancelled".into()),
        permit=SLOTS.clone().acquire_owned()=>permit.map_err(|e|e.to_string())?,
    };
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        if token.is_cancelled() {
            return Err("cancelled".into());
        }
        native::run(root, command, timeout, token)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(any(
    target_os = "macos",
    all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(
        windows,
        target_env = "msvc",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
mod native;

#[cfg(not(any(
    target_os = "macos",
    all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(
        windows,
        target_env = "msvc",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
)))]
mod native {
    use super::*;
    pub fn probe() -> Result<(), String> {
        Err("MXC unavailable on this target. Supported builds require macOS, Linux GNU or Windows MSVC on x86_64 or ARM64".into())
    }
    pub fn run(_: Root, _: String, _: Duration, _: CancellationToken) -> Result<Output, String> {
        Err("MXC unavailable on this target. Supported builds require macOS, Linux GNU or Windows MSVC on x86_64 or ARM64".into())
    }
}
