#![cfg_attr(windows, windows_subsystem = "windows")]
mod desktop;
mod i18n;
mod model;
mod runtime;
mod ui;

use desktop::Desktop;
use gpui::{prelude::*, *};
use runtime::Workers;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::runtime::Runtime;
fn main() -> anyhow::Result<()> {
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
        // SAFETY: main has not started Tokio or the platform event loop yet.
        unsafe { std::env::set_var("PATH", std::env::join_paths(dirs)?) }
    }
    let rt = Runtime::new()?;
    if std::env::args().any(|a| a == "--check") {
        return rt.block_on(runtime::check());
    }
    let window_check = std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--window-check");
    let project = std::env::args_os()
        .nth(if window_check { 2 } else { 1 })
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .map(std::path::absolute)
        .transpose()?;
    let lang = runtime::preferences::load();
    let workers = Arc::new(Workers::new(rt));
    let owner = workers.clone();
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            cx.set_global(lang);
            let shutdown = owner.clone();
            cx.on_app_quit(move |_| {
                shutdown.shutdown();
                async {}
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(1080.), px(760.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(780.), px(580.))),
                    ..Default::default()
                },
                move |w, cx| {
                    w.set_window_title("Oven");
                    cx.new(move |cx| {
                        let desktop = Desktop::new(owner, project, w, cx);
                        if window_check {
                            cx.spawn(async move |view, cx| {
                                cx.background_executor().timer(Duration::from_secs(3)).await;
                                let _ = view.update(cx, |s, cx| {
                                    assert!(s.ready(), "window failed to load");
                                    println!("Oven window ready, {} sessions", s.count());
                                    cx.quit()
                                });
                            })
                            .detach();
                        }
                        desktop
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    workers.shutdown();
    Ok(())
}
