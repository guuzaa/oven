#![cfg_attr(windows, windows_subsystem = "windows")]
mod desktop;
mod i18n;
mod model;
mod runtime;
mod ui;

use desktop::Desktop;
use gpui::{prelude::*, *};
use runtime::Workers;
use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc, time::Duration};
use tokio::runtime::Runtime;
fn main() -> anyhow::Result<()> {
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
    let window_check = std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--window-check");
    let measure = window_check
        && std::env::args_os()
            .nth(4)
            .is_some_and(|a| a == "--measure-render");
    let project = std::env::args_os()
        .nth(if window_check { 2 } else { 1 })
        .map(PathBuf::from)
        .filter(|p| !window_check || p.is_dir())
        .map(std::path::absolute)
        .transpose()?;
    anyhow::ensure!(
        !window_check || project.is_some(),
        "--window-check requires a project directory"
    );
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
    let checked = Rc::new(Cell::new(false));
    let passed = checked.clone();
    let quit_status = checked.clone();
    let owner = workers.clone();
    let platform_start = started.elapsed();
    gpui_platform::application()
        .with_assets(ui::Icons)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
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
                    let window_ready = started.elapsed();
                    w.set_window_title("Oven");
                    cx.new(move |cx| {
                        let mut desktop = Desktop::new(owner, startup, pins, w, cx);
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
                            run_window_check(passed, measure, cx);
                        }
                        desktop
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    workers.shutdown();
    if window_check {
        anyhow::ensure!(checked.get(), "desktop window check failed");
    }
    Ok(())
}

fn run_window_check(passed: Rc<Cell<bool>>, measure: bool, cx: &mut Context<Desktop>) {
    cx.spawn(async move |view, cx| {
        let mut check = desktop::WindowCheck::default();
        let limit = if measure { 300 } else { 100 };
        for _ in 0..limit {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let result = view.update_in(cx, |s, w, cx| check.advance(s, w, cx));
            match result {
                Ok(Some(success)) => {
                    passed.set(success);
                    break;
                }
                Ok(None) => continue,
                Err(_) => break,
            }
        }
        if !passed.get() {
            eprintln!("Window check stopped at {check:?}");
        }
        let _ = view.update(cx, |_, cx| cx.quit());
    })
    .detach();
}
