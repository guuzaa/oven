#![cfg_attr(windows, windows_subsystem = "windows")]
mod desktop;
mod i18n;
mod model;
mod runtime;
mod ui;

use desktop::Desktop;
use gpui::{prelude::*, *};
use runtime::Workers;
#[cfg(feature = "e2e")]
use std::{cell::Cell, rc::Rc, time::Duration};
use std::{path::PathBuf, sync::Arc};
use tokio::runtime::Runtime;
fn main() -> anyhow::Result<()> {
    oven_app::init_plugin_processes();
    #[cfg(feature = "e2e")]
    let started = std::time::Instant::now();
    // Finder doesn't inherit the terminal's PATH. Set it before starting threads.
    #[cfg(target_os = "macos")]
    {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs: Vec<_> = std::env::split_paths(&path)
            .filter(|p| p.is_absolute())
            .collect();
        for bin in ["/usr/bin", "/bin", "/opt/homebrew/bin", "/usr/local/bin"] {
            let dir = PathBuf::from(bin);
            if !dirs.contains(&dir) {
                dirs.push(dir)
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            let cargo = PathBuf::from(home).join(".cargo/bin");
            if cargo.is_absolute()
                && !dirs.contains(&cargo)
                && std::env::join_paths([&cargo]).is_ok()
            {
                dirs.push(cargo);
            }
        }
        // SAFETY: main has not started Tokio or the platform event loop yet.
        unsafe { std::env::set_var("PATH", std::env::join_paths(dirs)?) }
    }
    let rt = Runtime::new()?;
    let (project, window_check) = startup_project()?;
    #[cfg(feature = "e2e")]
    let measure = window_check
        && std::env::args_os()
            .nth(4)
            .is_some_and(|a| a == "--measure-render");
    // Overlap disk reads with platform and window initialization.
    let (configured, ready) = tokio::sync::oneshot::channel();
    let preferences = rt.spawn_blocking(move || {
        let settings = runtime::preferences::load();
        let _ = configured.send(());
        (settings, runtime::preferences::pins())
    });
    // GPUI enumerates Metal devices when it opens the first native window.
    // Start driver discovery alongside AppKit initialization, without picking
    // a device or changing GPUI's preference for low-power GPUs.
    #[cfg(target_os = "macos")]
    rt.spawn_blocking(|| drop(objc2_metal::MTLCopyAllDevices()));
    let workers = Arc::new(Workers::new(rt));
    let startup = workers.startup(project, ready);
    #[cfg(feature = "e2e")]
    let checked = Rc::new(Cell::new(false));
    #[cfg(feature = "e2e")]
    let passed = checked.clone();
    #[cfg(feature = "e2e")]
    let quit_status = checked.clone();
    let owner = workers.clone();
    #[cfg(feature = "e2e")]
    let platform_start = started.elapsed();
    gpui_platform::application()
        .with_assets(ui::Icons)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            #[cfg(feature = "e2e")]
            let app_ready = started.elapsed();
            let ((lang, general), pins) = owner
                .rt
                .block_on(preferences)
                .expect("load desktop preferences");
            let text = cx.text_system().clone();
            owner
                .rt
                .spawn_blocking(move || ui::prewarm_text(&text, lang));
            cx.set_global(lang);
            cx.set_global(general);
            let shutdown = owner.clone();
            cx.on_app_quit(move |_| {
                shutdown.shutdown();
                // AppKit may terminate directly, without returning from Application::run.
                #[cfg(feature = "e2e")]
                if window_check {
                    if !quit_status.get() {
                        eprintln!("Desktop window check failed");
                        std::process::exit(1);
                    }
                    println!("Oven window, project, mode update and conversation verified");
                }
                async {}
            })
            .detach();
            let minimum = size(px(780.), px(580.));
            let initial = if window_check {
                minimum
            } else {
                size(px(1080.), px(760.))
            };
            let bounds = Bounds::centered(None, initial, cx);
            #[cfg(feature = "e2e")]
            let window_start = started.elapsed();
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    #[cfg(target_os = "macos")]
                    titlebar: Some(TitlebarOptions {
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(16.), px(21.))),
                        ..Default::default()
                    }),
                    window_min_size: Some(minimum),
                    ..Default::default()
                },
                move |w, cx| {
                    #[cfg(feature = "e2e")]
                    let window_ready = started.elapsed();
                    w.set_window_title("Oven");
                    cx.new(move |cx| {
                        let desktop = Desktop::new(owner, startup, pins, w, cx);
                        #[cfg(feature = "e2e")]
                        let mut desktop = desktop;
                        #[cfg(feature = "e2e")]
                        if window_check {
                            if measure {
                                eprintln!(
                                    "launch {} {} {} {}",
                                    platform_start.as_micros(),
                                    (app_ready - platform_start).as_micros(),
                                    (window_start - app_ready).as_micros(),
                                    (window_ready - window_start).as_micros()
                                );
                                desktop.render_check = Some(desktop::RenderCheck::new(started));
                            }
                            run_window_check(passed, cx);
                        }
                        desktop
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    workers.shutdown();
    #[cfg(feature = "e2e")]
    if window_check {
        anyhow::ensure!(checked.get(), "desktop window check failed");
    }
    Ok(())
}

#[cfg(feature = "e2e")]
fn run_window_check(passed: Rc<Cell<bool>>, cx: &mut Context<Desktop>) {
    cx.spawn(async move |view, cx| {
        let mut check = desktop::WindowCheck::default();
        // The upgrade path takes dozens of frames. Leave headroom for slow CI
        // renders and still report the last stage before the harness kills the app.
        let started = std::time::Instant::now();
        let failure = loop {
            if started.elapsed() >= Duration::from_secs(30) {
                break Some("timed out");
            }
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            match view.update_in(cx, |s, w, cx| check.advance(s, w, cx)) {
                Ok(Some(true)) => {
                    passed.set(true);
                    break None;
                }
                Ok(Some(false)) => break Some("unexpected state"),
                Ok(None) => continue,
                Err(_) => break Some("window closed"),
            }
        };
        if let Some(failure) = failure {
            eprintln!(
                "Window check stopped at {check:?} after {:?}: {failure}",
                started.elapsed()
            );
        }
        let _ = view.update(cx, |_, cx| cx.quit());
    })
    .detach();
}

fn startup_project() -> anyhow::Result<(Option<PathBuf>, bool)> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let window_check = first.as_ref().is_some_and(|s| s == "--window-check");
    anyhow::ensure!(
        !window_check || cfg!(feature = "e2e"),
        "--window-check requires the e2e feature"
    );
    let project = if window_check {
        let path = args.next().map(PathBuf::from).filter(|p| p.is_dir());
        anyhow::ensure!(
            path.is_some(),
            "--window-check requires a project directory"
        );
        path
    } else {
        first.map(PathBuf::from)
    }
    .map(std::path::absolute)
    .transpose()?;
    Ok((project, window_check))
}
