//! Worker scenarios run with a temporary HOME. In-memory scenarios use the GPUI fixture.
//! Only retry while awaiting a worker or layout.
use super::gpui_tests::key;
use super::{Desktop, LocalSessionId, Panel, Section};
use crate::{i18n::Key, model::BlockKind};
use gpui::{Context, TestAppContext, VisualTestContext, Window, WindowHandle, px};
use oven_app::AgentMode;
use std::time::{Duration, Instant};

#[cfg(debug_assertions)]
mod access;
mod branching;
mod e2e;
mod first_session;
mod image_review;
mod language;
mod memory;
pub(super) mod observation;
mod onboarding;
mod parallel;
#[cfg(debug_assertions)]
mod project_consent;
mod projects;
#[cfg(debug_assertions)]
mod ptc;
mod settings;
#[cfg(debug_assertions)]
mod stability;
#[cfg(debug_assertions)]
mod usage;

#[path = "../common/mod.rs"]
mod common;

enum Startup {
    SavedSandbox,
    #[cfg(debug_assertions)]
    Review,
    Benchmark,
}

// Relaunch this exact GPUI test because HOME and the working directory are
// process-wide. Only the parent provisions the fixture and owns the HTTP server.
fn isolated(
    cx: &mut TestAppContext,
    module: &str,
    prepare: impl AsyncFnOnce(&str) -> anyhow::Result<()>,
    steps: impl FnOnce(&mut Scenario) -> anyhow::Result<()>,
) {
    run_isolated(cx, module, prepare, Startup::SavedSandbox, steps)
}

#[cfg(debug_assertions)]
fn isolated_untrusted(
    cx: &mut TestAppContext,
    module: &str,
    prepare: impl AsyncFnOnce(&str) -> anyhow::Result<()>,
    steps: impl FnOnce(&mut Scenario) -> anyhow::Result<()>,
) {
    run_isolated(cx, module, prepare, Startup::Review, steps)
}

fn run_isolated(
    cx: &mut TestAppContext,
    module: &str,
    prepare: impl AsyncFnOnce(&str) -> anyhow::Result<()>,
    startup: Startup,
    steps: impl FnOnce(&mut Scenario) -> anyhow::Result<()>,
) {
    let Some(home) = std::env::var_os("OVEN_SCENARIO_HOME") else {
        let module = module.split_once("::").unwrap().1;
        let name = format!("{module}::{}", cx.test_function_name().unwrap());
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(prepare(&name))
            .unwrap();
        return;
    };
    let home = std::path::PathBuf::from(home);
    assert_eq!(std::env::home_dir().as_ref(), Some(&home));
    assert!(home.join(".settings-test").is_file() || home.join(".first-chat-test").is_file());
    let project = std::env::current_dir().unwrap().canonicalize().unwrap();
    assert_eq!(
        project.parent(),
        Some(home.canonicalize().unwrap().as_path())
    );
    let benchmark = matches!(startup, Startup::Benchmark);
    if matches!(startup, Startup::SavedSandbox) {
        let choice = oven_app::trust::Project::open(&project).unwrap();
        if choice.decision().unwrap().is_none() {
            choice
                .remember(oven_app::trust::Environment::Sandbox)
                .unwrap();
        }
    }
    // The tests use real Tokio workers for filesystem and loopback I/O.
    cx.dispatcher.allow_parking();
    let workers = std::sync::Arc::new(crate::runtime::Workers::new(
        tokio::runtime::Runtime::new().unwrap(),
    ));
    let guided = home.join(".guide-test").exists();
    let ((lang, general, layout), onboarding, state) = crate::runtime::preferences::load_desktop();
    let pins = crate::runtime::preferences::pins();
    let size = state.size.map_or_else(crate::minimum_size, |size| {
        cx.update(|cx| {
            crate::launch::window_options(false, Some(size), state.display, state.maximized, cx)
        })
        .window_bounds
        .unwrap()
        .get_bounds()
        .size
    });
    let startup = workers.startup(
        (!guided && !restarted()).then_some(project),
        if benchmark { None } else { state.session },
        benchmark,
    );
    cx.set_global(lang);
    cx.set_global(general);
    cx.set_global(layout);
    let window = cx.open_window(size, |w, cx| {
        Desktop::remember_window(w, cx);
        let mut desktop = Desktop::new(workers.clone(), startup, pins, w, cx);
        if guided {
            desktop.start_onboarding(workers.rt.block_on(onboarding.initial()), cx);
        }
        desktop
    });
    let mut run = Scenario {
        app: VisualTestContext::from_window(window.into(), cx),
        window,
        started: Instant::now(),
    };
    let result = steps(&mut run);
    // Shutdown drains preference writes. Restart scenarios verify persistence in
    // the next process so a polling reader cannot block replacement on Windows.
    workers.shutdown();
    cx.quit();
    result.unwrap();
    if benchmark {
        assert!(!home.join(".oven/project-trust-v1").exists());
    }
    std::fs::write(home.join(common::receipt(restarted())), "").unwrap();
}

fn restarted() -> bool {
    std::env::var_os("OVEN_SCENARIO_RESTART").is_some()
}

#[gpui::test]
fn benchmark_scenes_complete_without_native_rendering(cx: &mut TestAppContext) {
    run_isolated(
        cx,
        module_path!(),
        common::benchmark,
        Startup::Benchmark,
        validate_benchmark,
    );
}

#[gpui::test]
fn benchmark_chat_switches_without_native_rendering(cx: &mut TestAppContext) {
    run_isolated(
        cx,
        module_path!(),
        common::benchmark_chat,
        Startup::Benchmark,
        validate_benchmark,
    );
}

fn validate_benchmark(run: &mut Scenario) -> anyhow::Result<()> {
    run.window.update(&mut run.app, |d, _, cx| {
        let mut probe = super::render_bench::RenderCheck::new(run.started);
        probe.validate_only = true;
        d.render_check = Some(probe);
        cx.notify();
    })?;
    let result = run.step("benchmark scenes", |d, w, cx| {
        assert!(
            d.project_review.is_none(),
            "unexpected folder prompt: {}",
            super::render_bench::failure_context(d)
        );
        assert!(matches!(
            d.active_session()?.access,
            crate::runtime::Access::Sandbox
        ));
        super::render_bench::advance(d, w, cx)
    });
    if matches!(result, Ok(true)) {
        return Ok(());
    }
    let context = run.window.update(&mut run.app, |d, _, _| {
        super::render_bench::failure_context(d)
    })?;
    let failure = result
        .err()
        .unwrap_or_else(|| anyhow::anyhow!("benchmark scene failed"));
    Err(failure.context(context))
}

fn fixture_home(marker: &str) -> anyhow::Result<std::path::PathBuf> {
    let home = std::env::home_dir().ok_or_else(|| anyhow::anyhow!("missing test home"))?;
    anyhow::ensure!(
        home.join(marker).is_file(),
        "scenario requires an isolated home"
    );
    Ok(home)
}

struct Scenario {
    app: VisualTestContext,
    window: WindowHandle<Desktop>,
    started: Instant,
}

impl Scenario {
    #[cfg(debug_assertions)]
    fn click(&mut self, selector: &'static str) {
        self.app.update(|w, cx| w.simulate_next_frame(cx));
        let position = self.app.debug_bounds(selector).expect(selector).center();
        self.app.simulate_click(position, Default::default());
    }

    /// Run one action when the project is ready. Only the outer readiness
    /// checks can retry, so a mutating action cannot be applied twice.
    fn perform(
        &mut self,
        name: &str,
        mut action: impl FnMut(&mut Desktop, &mut Window, &mut Context<Desktop>),
    ) -> anyhow::Result<()> {
        self.step(name, |d, w, cx| {
            action(d, w, cx);
            Some(())
        })
    }

    fn session<T>(
        &mut self,
        name: &str,
        mut action: impl FnMut(&mut super::Session, &mut Window, &mut Context<Desktop>) -> Option<T>,
    ) -> anyhow::Result<T> {
        self.step(name, |d, w, cx| action(d.active_session_mut()?, w, cx))
    }

    fn step<T>(
        &mut self,
        name: &str,
        mut action: impl FnMut(&mut Desktop, &mut Window, &mut Context<Desktop>) -> Option<T>,
    ) -> anyhow::Result<T> {
        self.wait(name, |d, w, cx| {
            assert!(
                d.error.is_none() && d.active.is_some(),
                "project unavailable at {name}: {:?}",
                d.error.as_ref().map(|error| &error.message)
            );
            action(d, w, cx)
        })
    }

    fn wait<T>(
        &mut self,
        name: &str,
        mut action: impl FnMut(&mut Desktop, &mut Window, &mut Context<Desktop>) -> Option<T>,
    ) -> anyhow::Result<T> {
        loop {
            anyhow::ensure!(
                self.started.elapsed() < Duration::from_secs(30),
                "timeout at {name}"
            );
            self.app
                .executor()
                .advance_clock(Duration::from_millis(100));
            self.app.run_until_parked();
            self.app.update(|w, cx| w.simulate_next_frame(cx));
            let result = self.window.update(&mut self.app, |d, w, cx| {
                if d.refocus || d.navigation.loading() || d.branching {
                    return None;
                }
                let result = action(d, w, cx);
                if result.is_some() {
                    cx.notify();
                }
                result
            })?;
            if let Some(value) = result {
                return Ok(value);
            }
            // Tokio and the loopback server run outside the virtual clock.
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
