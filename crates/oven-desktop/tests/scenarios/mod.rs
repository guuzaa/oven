//! In-process side of the isolated E2E child. Only retry while awaiting a worker or layout.
use super::{ChatId, Desktop, Panel, Section};
use crate::{i18n::Key, model::RowKind};
use gpui::{Context, HeadlessAppContext, KeyDownEvent, Keystroke, Window, WindowHandle, px};
use oven_app::AgentMode;
use std::time::{Duration, Instant};

mod branching;
mod first_chat;
mod memory;
mod settings;

pub(crate) fn run(
    build: impl FnOnce(&mut Window, &mut gpui::App) -> gpui::Entity<Desktop>,
) -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    let text = std::sync::Arc::new(gpui_platform_apple::AppleTextSystem::new());
    #[cfg(not(target_os = "macos"))]
    let text = std::sync::Arc::new(gpui::NoopTextSystem::new());
    let mut app =
        HeadlessAppContext::with_asset_source(text, std::sync::Arc::new(crate::ui::Icons));
    #[cfg(feature = "render-bench")]
    if std::env::args_os()
        .nth(3)
        .is_some_and(|a| a == "--bench-scenes")
    {
        // Validate the benchmark driver in a virtual window. Only native runs report timings.
        let started = Instant::now();
        let window = app.open_window(crate::minimum_size(), |w, cx| {
            let view = build(w, cx);
            view.update(cx, |d, _| {
                let mut probe = super::render_bench::RenderCheck::new(started);
                probe.validate_only = true;
                d.render_check = Some(probe);
            });
            view
        })?;
        let mut run = Scenario {
            app,
            window,
            started,
        };
        anyhow::ensure!(
            run.step("benchmark scenes", super::render_bench::advance)?,
            "benchmark scene failed"
        );
        return Ok(());
    }
    let window = app.open_window(crate::minimum_size(), build)?;
    let mut run = Scenario {
        app,
        window,
        started: Instant::now(),
    };
    match std::env::args_os()
        .nth(3)
        .as_deref()
        .and_then(|a| a.to_str())
    {
        Some("--first-chat") => {
            first_chat::first_chat(&mut run)?;
            branching::branch(&mut run)
        }
        Some("--settings") => settings::preferences(&mut run),
        Some("--check-upgrade") => memory::restore(&mut run),
        None => run.step("Open project", |_, _, _| Some(())),
        _ => anyhow::bail!("unknown desktop test scenario"),
    }
}

struct Scenario {
    app: HeadlessAppContext,
    window: WindowHandle<Desktop>,
    started: Instant,
}

impl Scenario {
    fn step<T>(
        &mut self,
        name: &str,
        mut action: impl FnMut(&mut Desktop, &mut Window, &mut Context<Desktop>) -> Option<T>,
    ) -> anyhow::Result<T> {
        loop {
            anyhow::ensure!(
                self.started.elapsed() < Duration::from_secs(30),
                "timeout at {name}"
            );
            self.app.advance_clock(Duration::from_millis(100));
            self.app.run_until_parked();
            self.app
                .update_window(self.window.into(), |_, w, cx| w.simulate_next_frame(cx))?;
            let result = self.window.update(&mut self.app, |d, w, cx| {
                if d.refocus || d.navigation.loading() || d.branching {
                    return Ok(None);
                }
                anyhow::ensure!(
                    d.error.is_none() && d.active.is_some(),
                    "project unavailable at {name}"
                );
                let result = action(d, w, cx);
                if result.is_some() {
                    cx.notify();
                }
                Ok(result)
            })??;
            if let Some(value) = result {
                return Ok(value);
            }
            // Tokio and the loopback server run outside the virtual clock.
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn left_click(position: gpui::Point<gpui::Pixels>, w: &mut Window, cx: &mut Context<Desktop>) {
    w.defer(cx, move |w, cx| {
        w.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position,
                button: gpui::MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        w.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                position,
                button: gpui::MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    });
}

fn right_click(position: gpui::Point<gpui::Pixels>, w: &mut Window, cx: &mut Context<Desktop>) {
    w.defer(cx, move |w, cx| {
        w.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position,
                button: gpui::MouseButton::Right,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    });
}

fn key(name: &'static str) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke::parse(name).unwrap(),
        is_held: false,
        prefer_character_input: false,
    }
}
