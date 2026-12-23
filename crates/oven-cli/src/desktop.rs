use std::env;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{self, Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const MAC: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));
const WINDOWS: bool = cfg!(all(
    windows,
    any(target_arch = "x86_64", target_arch = "aarch64")
));

const LINUX: bool = cfg!(all(target_os = "linux", target_arch = "x86_64"));

fn headless() -> bool {
    cfg!(target_os = "linux")
        && (env::var_os("GPUI_HEADLESS").is_some()
            || !["DISPLAY", "WAYLAND_DISPLAY"]
                .iter()
                .any(|key| env::var_os(key).is_some_and(|s| !s.is_empty())))
}

fn discover() -> Option<PathBuf> {
    if let Some(path) = env::var_os("OVEN_DESKTOP") {
        return Some(path.into());
    }
    if !MAC && !WINDOWS && !LINUX {
        return None;
    }
    let exe = env::current_exe().ok()?;
    let bin = exe.parent()?;
    let mut candidates = vec![bin.join(format!("oven-desktop{}", env::consts::EXE_SUFFIX))];
    if MAC {
        const APP: &str = "Oven.app/Contents/MacOS/Oven";
        if bin.ends_with("Contents/Helpers") {
            candidates.push(bin.parent()?.join("MacOS/Oven"));
        }
        if let Some(home) = env::home_dir() {
            candidates.push(home.join("Applications").join(APP));
        }
        candidates.push(Path::new("/Applications").join(APP));
    } else if WINDOWS {
        if bin.ends_with("bin") {
            candidates.push(bin.parent()?.join("Oven.exe"));
        }
        if let Some(local) = env::var_os("LOCALAPPDATA") {
            candidates.push(PathBuf::from(local).join("Programs/Oven/Oven.exe"));
        }
    } else {
        candidates.push(PathBuf::from("/usr/bin/oven-desktop"));
    }
    candidates
        .into_iter()
        .find(|p| p.is_absolute() && p.is_file())
}

pub(crate) fn launch(project: &Path) -> ExitCode {
    if headless() {
        eprintln!(
            "error: Oven Desktop requires a graphical session (X11 or Wayland). Use oven tui"
        );
        return ExitCode::FAILURE;
    }
    match discover() {
        Some(exe) => open(&exe, project),
        None => {
            if MAC || WINDOWS {
                eprintln!(
                    "error: Oven Desktop not found. Install it from https://github.com/guuzaa/oven/releases or run oven tui"
                );
            } else if LINUX {
                eprintln!(
                    "error: Oven Desktop not found. Set OVEN_DESKTOP to a local build or run oven tui"
                );
            } else {
                eprintln!(
                    "error: Oven Desktop is packaged for Apple Silicon Macs and Windows x64/ARM64. Use oven tui on this platform"
                );
            }
            ExitCode::FAILURE
        }
    }
}

fn open(exe: &Path, project: &Path) -> ExitCode {
    if !exe.is_absolute() {
        eprintln!("error: OVEN_DESKTOP must be an absolute executable path");
        return ExitCode::from(2);
    }
    if let Ok(path) = exe.canonicalize()
        && env::current_exe()
            .and_then(|p| p.canonicalize())
            .is_ok_and(|p| p == path)
    {
        eprintln!("error: OVEN_DESKTOP points to the oven CLI itself");
        return ExitCode::from(2);
    }
    let result = path::absolute(project).and_then(|root| {
        let mut cmd = Command::new(exe);
        cmd.arg(root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        cmd.process_group(0);
        cmd.spawn()
    });
    match result {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!(
                "error: could not launch {}: {error}. Try oven tui",
                oven_host::display_path(exe)
            );
            ExitCode::FAILURE
        }
    }
}
