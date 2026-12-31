mod focus;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(windows, test))]
mod quit;
#[cfg(windows)]
mod tray;

use super::{Caption, Desktop, Key, Locale, OpenRequest, Workers, runtime, sidebar, view};
use crate::i18n::error::describe;
use gpui::{App, Context, PromptButton, PromptLevel, Window};
use runtime::preferences::{General, LastSession, WindowState};
use std::{cell::Cell, collections::BTreeSet, rc::Rc, sync::Arc, time::Duration};

pub(super) struct WindowError {
    pub message: Caption,
    pub retry: Option<Box<OpenRequest>>,
}

impl<T: Into<Caption>> From<T> for WindowError {
    fn from(message: T) -> Self {
        Self {
            message: message.into(),
            retry: None,
        }
    }
}

impl Desktop {
    pub(super) fn open_failed(&mut self, message: impl Into<Caption>, request: OpenRequest) {
        self.error = Some(WindowError {
            message: message.into(),
            retry: Some(Box::new(request)),
        });
    }

    pub(crate) fn workspace_ready(&self) -> Option<bool> {
        if self.navigation.loading() || self.refocus {
            return None;
        }
        Some(
            self.error.is_none()
                && self
                    .active
                    .is_some_and(|id| self.sessions[&id].error().is_none()),
        )
    }

    pub(super) fn confirm_warning(
        &self,
        title: Key,
        detail: &str,
        action: Key,
        w: &mut Window,
        cx: &mut Context<Self>,
        confirm: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let answer = w.prompt(
            PromptLevel::Warning,
            self.lang.get(title),
            Some(detail),
            &[
                PromptButton::cancel(self.lang.get(Key::CancelDelete)),
                PromptButton::new(self.lang.get(action)),
            ],
            cx,
        );
        cx.spawn_in(w, async move |view, cx| {
            if matches!(answer.await, Ok(1)) {
                let _ = view.update_in(cx, confirm);
            }
        })
        .detach();
    }

    pub(crate) fn listen_launches(
        mut requests: tokio::sync::mpsc::Receiver<Option<std::path::PathBuf>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(w, async move |view, cx| {
            while let Some(root) = requests.recv().await {
                if view
                    .update_in(cx, |s, w, cx| s.reopen(root, w, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn reopen(&mut self, root: Option<std::path::PathBuf>, w: &Window, cx: &mut Context<Self>) {
        cx.activate(true);
        // On Windows GPUI already restores the minimized window. A second
        // SW_RESTORE would take a maximized window back to its normal size.
        w.activate_window();
        if let Some(root) = root {
            self.switch_workspace(root, cx);
        }
    }

    pub(super) fn zoom_window(w: &Window) {
        // GPUI's Windows zoom only maximizes, unlike the caption button.
        #[cfg(windows)]
        if w.is_maximized() {
            return tray::restore(w);
        }
        w.zoom_window();
    }

    pub(super) fn hide_window(_w: &Window, cx: &mut App) {
        // GPUI's test platform has no native hide or minimize operation.
        if cx.is_test() {
            return;
        }
        #[cfg(target_os = "macos")]
        cx.hide();
        #[cfg(windows)]
        tray::hide(_w);
        #[cfg(not(any(target_os = "macos", windows)))]
        _w.minimize_window();
    }

    fn follow_directory(&self, cx: &mut Context<Self>) {
        let (tx, mut directory) = tokio::sync::mpsc::channel(16);
        self.workers.rt.spawn(async move {
            while !tx.is_closed() {
                if oven_client::directory(tx.clone()).await.is_ok() {
                    break;
                }
                if tx.send(Vec::new()).await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
        cx.spawn(async move |view, cx| {
            while let Some(list) = directory.recv().await {
                if view
                    .update(cx, |s, cx| {
                        let roots = s.apply_directory(list, cx);
                        s.sync_saved_sessions(cx);
                        s.load_history(roots, cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn refresh_timestamps(&mut self, cx: &mut Context<Self>) {
        // The transcript is cached independently of the sidebar.
        for id in [self.active, self.side_id()].into_iter().flatten() {
            if let Some(session) = self.sessions.get(&id) {
                session.transcript.update(cx, |_, cx| cx.notify());
            }
        }
        if self.sidebar.timestamps_visible() {
            self.sidebar.revision += 1;
            cx.notify();
        }
    }

    pub(crate) fn remember_window(w: &mut Window, cx: &mut Context<Self>) {
        // Monitor handles are valid only for the current desktop configuration.
        // Resolve the persistent identifier on display changes, not every resize.
        let display = Rc::new(Cell::new(w.display(cx).and_then(|d| d.uuid().ok())));
        let current = display.clone();
        w.observe_window_display(move |w, cx| {
            #[cfg(windows)]
            if tray::minimized(w) {
                return;
            }
            current.set(w.display(cx).and_then(|d| d.uuid().ok()));
        })
        .detach();
        let bounds = Rc::new(Cell::new(Some(w.window_bounds())));
        let latest = bounds.clone();
        cx.observe_window_bounds(w, move |_, w, _| {
            #[cfg(windows)]
            if tray::minimized(w) {
                return;
            }
            latest.set(Some(w.window_bounds()));
        })
        .detach();
        #[cfg(windows)]
        {
            tray::install(w, cx);
            let latest = bounds.clone();
            let current = display.clone();
            cx.observe_window_visibility(w, move |desktop, _, w, cx| {
                if tray::minimized(w)
                    && let Some(bounds) = latest.get()
                {
                    desktop.save_window(bounds, current.get(), cx);
                }
            })
            .detach();
            let latest = bounds.clone();
            let current = display.clone();
            cx.on_app_quit(move |desktop, cx| {
                if let Some(bounds) = latest.take() {
                    desktop.save_window(bounds, current.get(), cx);
                }
                async {}
            })
            .detach();
        }
        cx.on_release(move |desktop, cx| {
            if let Some(bounds) = bounds.take() {
                desktop.save_window(bounds, display.get(), cx);
            }
        })
        .detach();
    }

    fn save_window(&self, bounds: gpui::WindowBounds, display: Option<uuid::Uuid>, cx: &App) {
        let mut state = WindowState {
            display,
            size: Some(bounds.get_bounds().size),
            maximized: cfg!(windows) && matches!(bounds, gpui::WindowBounds::Maximized(_)),
            session: None,
        };
        if cx.global::<General>().restore_window
            && let Some(session) = self.active_session()
            && let Some(id) = session.saved_id()
        {
            state.session = Some(LastSession {
                root: session.root.clone(),
                id: id.to_owned(),
            });
        }
        // App quit may have already drained the ordinary preference writer.
        if let Err(error) = state.save() {
            eprintln!("Failed to save desktop window: {error}");
        }
    }

    pub fn new(
        owner: Arc<Workers>,
        startup: runtime::Startup,
        pins: BTreeSet<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            let _ = view.update(cx, Self::dismiss_project_review);
            Self::hide_window(w, cx);
            false
        });
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        cx.on_release(|d, cx| d.pictures.clear(cx)).detach();
        let mut desktop = Desktop {
            window: w.window_handle(),
            theme: crate::ui::current_theme(w, cx),
            lang: *cx.global::<Locale>(),
            schedules: None,
            usage: None,
            skills: None,
            guide: None,
            preferences: Default::default(),
            project_review: None,
            bar: None,
            app_menu: None,
            workers: owner,
            focus,
            sessions: Default::default(),
            active: None,
            git_branch: None,
            branch_revision: 0,
            navigation: Default::default(),
            #[cfg(test)]
            render_check: None,
            regions: view::Regions::new(cx),
            sidebar: sidebar::Sidebar::new(pins, cx),
            #[cfg(target_os = "macos")]
            glass: None,
            session_layout: view::layout::SessionLayout::new(cx.global()),
            deleting: None,
            branching: false,
            editor: None,
            menu: None,
            error: None,
            pictures: Default::default(),
            preview: None,
            text_preview: None,
            copy_feedback: None,
            refocus: false,
            workbench_return: None,
        };
        #[cfg(target_os = "macos")]
        if !cx.is_test() {
            desktop.sync_display_options(w, cx);
        }
        cx.observe_window_activation(w, |_s, w, cx| {
            if w.is_window_active() {
                #[cfg(target_os = "macos")]
                if !cx.is_test() {
                    _s.sync_display_options(w, cx);
                }
                cx.notify();
            }
        })
        .detach();
        desktop.listen_notifications(cx);
        if !cx.is_test() {
            desktop.follow_directory(cx);
            Self::on_task(
                desktop.workers.read(runtime::update::startup()),
                cx,
                |s, cached, cx| {
                    if let Ok(Some(ready)) = cached
                        && matches!(s.preferences.update, runtime::update::Update::Idle)
                    {
                        s.preferences.update = runtime::update::Update::Ready(ready);
                    }
                    s.schedule_updates(cx);
                },
            );
        }
        // Relative timestamps should advance even when all sessions are idle.
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                if view.update(cx, Self::refresh_timestamps).is_err() {
                    break;
                }
            }
        })
        .detach();
        desktop.load_parents(cx);
        let runtime::Startup {
            mut opening,
            mut recent,
            mut history,
        } = startup;
        // When the workspace is ready, paint it in the first frame. Slow
        // lookups remain cancellable through the normal navigation path.
        if let Ok(workspace) = opening.try_recv() {
            if let Some(workspace) = workspace {
                let id = desktop.navigation.begin_startup();
                desktop.resume_open(id, workspace, cx);
            }
        } else {
            let id = desktop.navigation.begin_startup();
            Self::on_task(opening, cx, move |s, result, cx| {
                if let Ok(Some(workspace)) = result {
                    s.resume_open(id, workspace, cx);
                } else {
                    s.navigation.finish(id, None);
                }
            });
        }

        if let Ok(roots) = recent.try_recv() {
            desktop.sidebar.merge_recent(roots);
        } else {
            Self::on_task(recent, cx, |s, result, _| {
                s.sidebar.merge_recent(result.unwrap_or_default());
            });
        }
        if let Ok(result) = history.try_recv() {
            desktop.finish_startup_history(result, cx);
        } else {
            Self::on_result(history, cx, Self::finish_startup_history);
        }
        desktop
    }

    fn finish_startup_history(
        &mut self,
        result: anyhow::Result<runtime::WorkspaceHistory>,
        cx: &mut Context<Self>,
    ) {
        match self.sidebar.finish_startup_history(result) {
            Ok(missing) if !missing.is_empty() => self.load_history(missing, cx),
            Ok(_) => {}
            Err(error) => self.error = Some(describe(Key::HistoryFailed, error).into()),
        }
        if !cx.is_test() {
            let job = self.workers.read(runtime::preferences::missed_schedules());
            Self::on_result(job, cx, |s, result, cx| {
                if let Ok(runs) = result {
                    let active = s
                        .active_session()
                        .and_then(|session| session.saved_id())
                        .map(str::to_owned);
                    s.sidebar.restore_scheduled_results(runs, active.as_deref());
                    cx.notify();
                }
            });
        }
    }
}
