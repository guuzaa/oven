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

// MXC's ProcessContainer backend has a different support matrix from the
// optional Windows Sandbox app. Unknown builds still get the real probe.
// See mxc/docs/backends/process-container/os-version-support.md at our pin.
#[cfg(any(windows, test))]
fn windows_too_old(build: u32, revision: u32) -> bool {
    let minimum = match build {
        1..26100 => return true,
        26100 | 26200 => 9278,
        26300 => 9550,
        28000 => 2804,
        _ => return false,
    };
    revision != 0 && revision < minimum
}

/// A negative platform check is conclusive. A positive one never authorizes
/// execution. Only a successful isolation probe can do that.
pub fn unsupported() -> Option<&'static str> {
    static REASON: std::sync::LazyLock<Option<&'static str>> = std::sync::LazyLock::new(|| {
        if !native::COMPILED {
            return Some("MXC is not supported by this build of Oven");
        }
        #[cfg(windows)]
        if windows_too_old(
            windows_version::OsVersion::current().build,
            windows_version::revision(),
        ) {
            return Some("This Windows version does not support MXC process isolation");
        }
        None
    });
    *REASON
}

pub fn status() -> Option<Result<(), String>> {
    unsupported()
        .map(|reason| Err(reason.to_owned()))
        .or_else(|| PROBE.get().cloned())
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
    if let Some(reason) = unsupported() {
        return Err(reason.to_owned());
    }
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
    pub(super) const COMPILED: bool = false;
    pub fn probe() -> Result<(), String> {
        Err("MXC unavailable on this target. Supported builds require macOS, Linux GNU or Windows MSVC on x86_64 or ARM64".into())
    }
    pub fn run(_: Root, _: String, _: Duration, _: CancellationToken) -> Result<Output, String> {
        Err("MXC unavailable on this target. Supported builds require macOS, Linux GNU or Windows MSVC on x86_64 or ARM64".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_container_checks_known_windows_builds_before_probing() {
        for build in [19041, 19045, 22000, 22631] {
            assert!(windows_too_old(build, 99999));
        }
        for (build, minimum) in [(26100, 9278), (26200, 9278), (26300, 9550), (28000, 2804)] {
            assert!(windows_too_old(build, minimum - 1));
            assert!(!windows_too_old(build, minimum));
            assert!(!windows_too_old(build, 0));
        }
        assert!(!windows_too_old(0, 0));
        assert!(!windows_too_old(30000, 1));
    }
}
