#[path = "launch/recovery.rs"]
mod recovery;

use crate::desktop::Desktop;
use crate::{runtime, ui};
use gpui::{prelude::*, *};
use runtime::Workers;
use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

pub(crate) const APP_ID: &str = "io.github.guuzaa.oven";

type Advance = fn(&mut Desktop, &mut Window, &mut Context<Desktop>) -> Option<bool>;

pub(crate) struct Check {
    pub start: fn(&mut Desktop, Instant, [Duration; 4]),
    pub advance: Advance,
}

fn notify_on_catalog_update(ready: tokio::sync::oneshot::Receiver<()>, cx: &mut Context<Desktop>) {
    cx.spawn(async move |view, cx| {
        if ready.await.is_ok() {
            let _ = view.update(cx, |_, cx| cx.notify());
        }
    })
    .detach();
}

// Finder doesn't inherit the terminal's PATH. Set it before starting threads.
#[cfg(target_os = "macos")]
fn prepare_path() -> anyhow::Result<()> {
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
        if cargo.is_absolute() && !dirs.contains(&cargo) && std::env::join_paths([&cargo]).is_ok() {
            dirs.push(cargo);
        }
    }
    // SAFETY: main has not started Tokio or the platform event loop yet.
    unsafe { std::env::set_var("PATH", std::env::join_paths(dirs)?) }
    Ok(())
}

pub(crate) fn run(
    workspace: Option<PathBuf>,
    check: Option<Check>,
    started: Instant,
) -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    prepare_path()?;
    let rt = Runtime::new()?;
    let is_check = check.is_some();
    let (launches, requests) = mpsc::channel(32);
    let conflict = if is_check {
        None
    } else {
        match rt.block_on(oven_server::desktop_instance(
            workspace.clone(),
            launches.clone(),
        )) {
            Ok(true) => None,
            Ok(false) => return Ok(()),
            Err(error) => Some(recovery::interactive_error(error)?),
        }
    };
    let workers = Arc::new(Workers::new(rt));
    let checked = Rc::new(Cell::new(false));
    let window_error = Rc::new(Cell::new(None));
    let owner = workers.clone();
    let passed = checked.clone();
    let failure = window_error.clone();
    let start =
        move |workspace| prepare(owner, workspace, requests, check, started, passed, failure);
    if let Some(issue) = conflict {
        let lang = workers
            .rt
            .spawn_blocking(runtime::preferences::startup_language);
        let rt = workers.rt.handle().clone();
        let failure = window_error.clone();
        run_application(launches.clone(), move |cx| {
            cx.spawn(async move |cx| {
                let retry = async || {
                    rt.spawn(oven_server::desktop_instance(
                        workspace.clone(),
                        launches.clone(),
                    ))
                    .await?
                };
                let lang = lang
                    .await
                    .unwrap_or_else(|_| runtime::preferences::default_language());
                match recovery::show(issue, lang, retry, cx).await {
                    Ok(true) => cx.update(start(workspace)),
                    Ok(false) => cx.update(|cx| cx.quit()),
                    Err(error) => {
                        eprintln!("{issue}\nFailed to open the recovery window: {error:#}");
                        failure.set(Some(error));
                        cx.update(|cx| cx.quit());
                    }
                }
            })
            .detach();
        });
    } else {
        run_application(launches, start(workspace));
    }
    workers.shutdown();
    if let Some(error) = window_error.take() {
        return Err(error);
    }
    if is_check {
        anyhow::ensure!(checked.get(), "desktop window check failed");
    }
    Ok(())
}

fn run_application(
    launches: mpsc::Sender<Option<PathBuf>>,
    start: impl FnOnce(&mut App) + 'static,
) {
    let app = gpui_platform::application()
        .with_assets(ui::Icons)
        .with_quit_mode(QuitMode::Explicit);
    app.on_reopen(move |_| {
        let _ = launches.try_send(None);
    });
    app.run(move |cx| {
        cx.set_app_identity(APP_ID, "Oven");
        start(cx);
    });
}

// Begin disk reads before initializing the platform, but only after registration.
fn prepare(
    owner: Arc<Workers>,
    workspace: Option<PathBuf>,
    requests: mpsc::Receiver<Option<PathBuf>>,
    check: Option<Check>,
    started: Instant,
    passed: Rc<Cell<bool>>,
    failure: Rc<Cell<Option<anyhow::Error>>>,
) -> impl FnOnce(&mut App) {
    let is_check = check.is_some();
    let launch = owner.clone();
    let (updated, catalog_ready) = tokio::sync::oneshot::channel();
    let preferences = owner.rt.spawn_blocking(move || {
        let (settings, onboarding, state) = runtime::preferences::load_desktop();
        let startup = launch.startup(
            workspace,
            if is_check { None } else { state.session },
            is_check,
        );
        if !is_check && let Some(path) = oven_app::dirs::model_cache_path() {
            oven_models::load_cache(&path);
            launch.rt.spawn(async move {
                if matches!(oven_models::refresh(path).await, Ok(true)) {
                    let _ = updated.send(());
                }
            });
        }
        let onboarding = if is_check {
            runtime::preferences::Onboarding::Done
        } else {
            launch.rt.block_on(onboarding.initial())
        };
        let shortcuts = oven_app::keybindings::Keymap::load(oven_app::keybindings::Client::Desktop);
        (
            settings,
            runtime::preferences::pins(),
            onboarding,
            shortcuts,
            (state.size, state.maximized, state.display),
            startup,
        )
    });
    // GPUI enumerates Metal devices when it opens the first native window.
    // Start driver discovery alongside AppKit initialization, without picking
    // a device or changing GPUI's preference for low-power GPUs.
    #[cfg(target_os = "macos")]
    owner
        .rt
        .spawn_blocking(|| drop(objc2_metal::MTLCopyAllDevices()));
    let quit_status = passed.clone();
    let platform_start = started.elapsed();
    move |cx| {
        let app_ready = started.elapsed();
        let (
            (lang, general, layout),
            pins,
            onboarding,
            shortcuts,
            (size, maximized, display),
            startup,
        ) = owner
            .rt
            .block_on(preferences)
            .expect("load desktop preferences");
        let text = cx.text_system().clone();
        owner.rt.spawn_blocking(move || {
            ui::prewarm_text(&text, lang);
            // Build the shared grammar registry off the first code block's render path.
            let _ = limn::lang::all();
        });
        match shortcuts {
            Ok(map) => cx.set_global(crate::desktop::commands::bindings::Bindings(map)),
            Err(e) => eprintln!("keybindings.toml · {e}"),
        }
        crate::desktop::commands::install(cx);
        cx.set_global(lang);
        cx.set_global(general);
        cx.set_global(layout);
        let shutdown = owner.clone();
        cx.on_app_quit(move |_| {
            shutdown.shutdown();
            // AppKit may terminate directly, without returning from Application::run.
            if is_check {
                if !quit_status.get() {
                    eprintln!("Desktop window check failed");
                    std::process::exit(1);
                }
                println!("Oven workspace opened and workers stopped");
            }
            async {}
        })
        .detach();
        let options = window_options(is_check, size, display, maximized, cx);
        let window_start = started.elapsed();
        let window = cx.open_window(options, move |w, cx| {
            let window_ready = started.elapsed();
            w.set_window_title("Oven");
            cx.new(move |cx| {
                if !is_check {
                    Desktop::remember_window(w, cx);
                    Desktop::listen_launches(requests, w, cx);
                }
                let mut desktop = Desktop::new(owner, startup, pins, w, cx);
                desktop.start_onboarding(onboarding, cx);
                notify_on_catalog_update(catalog_ready, cx);
                if let Some(check) = check {
                    (check.start)(
                        &mut desktop,
                        started,
                        [
                            platform_start,
                            app_ready - platform_start,
                            window_start - app_ready,
                            window_ready - window_start,
                        ],
                    );
                    verify_native_startup(passed, check.advance, cx);
                }
                desktop
            })
        });
        cx.spawn(async move |cx| {
            if let Err(error) = window.await {
                eprintln!("Failed to open Oven Desktop: {error:#}");
                failure.set(Some(error));
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    }
}

pub(crate) fn minimum_size() -> Size<Pixels> {
    size(px(780.), px(580.))
}

pub(crate) fn window_options(
    is_check: bool,
    restored: Option<Size<Pixels>>,
    saved_display: Option<uuid::Uuid>,
    maximized: bool,
    cx: &App,
) -> WindowOptions {
    let minimum = minimum_size();
    let initial = if is_check {
        minimum
    } else if let Some(size) = restored {
        size.max(&minimum)
    } else {
        size(px(1080.), px(760.))
    };
    let display_id = saved_display.filter(|_| !is_check).and_then(|id| {
        cx.displays()
            .into_iter()
            .find(|d| d.uuid().ok() == Some(id))
            .map(|d| d.id())
    });
    // The origin and size are logical pixels on the target monitor. Pass the
    // same display to the platform so it converts them using that monitor's DPI.
    let bounds = Bounds::centered(display_id, initial, cx);
    WindowOptions {
        display_id,
        window_bounds: Some(if cfg!(windows) && !is_check && maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }),
        #[cfg(target_os = "linux")]
        app_id: Some(APP_ID.into()),
        #[cfg(any(windows, target_os = "macos"))]
        titlebar: Some(TitlebarOptions {
            appears_transparent: true,
            #[cfg(target_os = "macos")]
            traffic_light_position: Some(point(px(16.), px(21.))),
            ..Default::default()
        }),
        window_min_size: Some(minimum.min(&bounds.size)),
        ..Default::default()
    }
}

fn verify_native_startup(passed: Rc<Cell<bool>>, advance: Advance, cx: &mut Context<Desktop>) {
    cx.spawn(async move |view, cx| {
        let started = Instant::now();
        let failure = loop {
            if started.elapsed() >= Duration::from_secs(30) {
                break Some("timed out");
            }
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            match view.update_in(cx, advance) {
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
