#![cfg_attr(windows, windows_subsystem = "windows")]
mod desktop;
mod i18n;
mod model;
mod runtime;
mod ui;

use desktop::Desktop;
use gpui::{prelude::*, *};
use runtime::Workers;
#[cfg(any(feature = "e2e", feature = "render-bench"))]
use std::{cell::Cell, rc::Rc, time::Duration};
use std::{path::PathBuf, sync::Arc};
use tokio::runtime::Runtime;
fn main() -> anyhow::Result<()> {
    oven_app::init_plugin_processes();
    #[cfg(feature = "render-bench")]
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
    let (project, mode) = startup_project()?;
    let is_check = mode != Launch::App;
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
    if mode != Launch::Headless {
        rt.spawn_blocking(|| drop(objc2_metal::MTLCopyAllDevices()));
    }
    let workers = Arc::new(Workers::new(rt));
    let startup = workers.startup(project, ready);
    #[cfg(feature = "e2e")]
    if mode == Launch::Headless {
        let ((lang, general), pins) = workers.rt.block_on(preferences)?;
        let result = desktop::scenarios::run(|w, cx| {
            cx.set_global(lang);
            cx.set_global(general);
            cx.new(|cx| Desktop::new(workers.clone(), startup, pins, w, cx))
        });
        workers.shutdown();
        return result;
    }
    #[cfg(any(feature = "e2e", feature = "render-bench"))]
    let checked = Rc::new(Cell::new(false));
    #[cfg(any(feature = "e2e", feature = "render-bench"))]
    let passed = checked.clone();
    #[cfg(any(feature = "e2e", feature = "render-bench"))]
    let quit_status = checked.clone();
    let owner = workers.clone();
    #[cfg(feature = "render-bench")]
    let platform_start = started.elapsed();
    gpui_platform::application()
        .with_assets(ui::Icons)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            #[cfg(feature = "render-bench")]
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
                #[cfg(any(feature = "e2e", feature = "render-bench"))]
                if is_check {
                    if !quit_status.get() {
                        eprintln!("Desktop window check failed");
                        std::process::exit(1);
                    }
                    println!("Oven project opened and workers stopped");
                }
                async {}
            })
            .detach();
            let options = window_options(is_check, cx);
            #[cfg(feature = "render-bench")]
            let window_start = started.elapsed();
            cx.open_window(options, move |w, cx| {
                #[cfg(feature = "render-bench")]
                let window_ready = started.elapsed();
                w.set_window_title("Oven");
                cx.new(move |cx| {
                    let desktop = Desktop::new(owner, startup, pins, w, cx);
                    #[cfg(feature = "render-bench")]
                    let mut desktop = desktop;
                    #[cfg(any(feature = "e2e", feature = "render-bench"))]
                    if is_check {
                        #[cfg(feature = "render-bench")]
                        if mode == Launch::Benchmark {
                            eprintln!(
                                "launch {} {} {} {}",
                                platform_start.as_micros(),
                                (app_ready - platform_start).as_micros(),
                                (window_start - app_ready).as_micros(),
                                (window_ready - window_start).as_micros()
                            );
                            desktop.render_check =
                                Some(desktop::render_bench::RenderCheck::new(started));
                        }
                        verify_native_startup(passed, cx);
                    }
                    desktop
                })
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    workers.shutdown();
    #[cfg(any(feature = "e2e", feature = "render-bench"))]
    if is_check {
        anyhow::ensure!(checked.get(), "desktop window check failed");
    }
    Ok(())
}

fn minimum_size() -> Size<Pixels> {
    size(px(780.), px(580.))
}

fn window_options(is_check: bool, cx: &App) -> WindowOptions {
    let minimum = minimum_size();
    let initial = if is_check {
        minimum
    } else {
        size(px(1080.), px(760.))
    };
    let bounds = Bounds::centered(None, initial, cx);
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
    }
}

#[cfg(any(feature = "e2e", feature = "render-bench"))]
fn verify_native_startup(passed: Rc<Cell<bool>>, cx: &mut Context<Desktop>) {
    cx.spawn(async move |view, cx| {
        let started = std::time::Instant::now();
        let failure = loop {
            if started.elapsed() >= Duration::from_secs(30) {
                break Some("timed out");
            }
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            match view.update_in(cx, |s, _w, _cx| {
                #[cfg(feature = "render-bench")]
                if s.render_check.is_some() {
                    return desktop::render_bench::advance(s, _w, _cx);
                }
                s.project_ready()
            }) {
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
                "Native check stopped after {:?}: {failure}",
                started.elapsed()
            );
        }
        let _ = view.update(cx, |_, cx| cx.quit());
    })
    .detach();
}

#[derive(Clone, Copy, PartialEq)]
enum Launch {
    App,
    NativeCheck,
    Benchmark,
    Headless,
}

fn startup_project() -> anyhow::Result<(Option<PathBuf>, Launch)> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let mode = match first.as_deref().and_then(|arg| arg.to_str()) {
        Some("--render-bench") => Launch::Benchmark,
        Some("--window-check") => Launch::NativeCheck,
        Some("--headless-check") => Launch::Headless,
        _ => Launch::App,
    };
    let project = if mode != Launch::App {
        if mode == Launch::Benchmark {
            anyhow::ensure!(
                cfg!(feature = "render-bench"),
                "benchmark requires render-bench"
            );
        } else {
            anyhow::ensure!(
                cfg!(feature = "e2e"),
                "desktop check requires the e2e feature"
            );
        }
        let path = args.next().map(PathBuf::from).filter(|p| p.is_dir());
        anyhow::ensure!(path.is_some(), "desktop check requires a project directory");
        path
    } else {
        first.map(PathBuf::from)
    }
    .map(std::path::absolute)
    .transpose()?;
    Ok((project, mode))
}
