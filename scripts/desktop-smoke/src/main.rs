//! Native build and event-loop probe. Never sends a model request.
use std::error::Error;
use std::path::PathBuf;

use gpui::{
    App, AppContext, Context, IntoElement, ParentElement, QuitMode, Render, Styled, TaskExt,
    Window, WindowOptions, div, rgb,
};
use oven_app::{AgentMode, AppBuilder, AppError, Command, trace::TraceMode};
use tokio::runtime::Runtime;

struct Probe(String);

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0x161b22))
            .text_color(rgb(0xc9d1d9))
            .flex()
            .items_center()
            .justify_center()
            .child(self.0.clone())
    }
}

async fn check(root: PathBuf) -> Result<String, AppError> {
    let oven = AppBuilder::new(root)
        .with_trace_mode(TraceMode::Quiet)
        .open_interactive()
        .await?;
    let state = oven.watch_state();
    let outcome = oven
        .apply(Command::SetMode {
            mode: AgentMode::Plan,
        })
        .await;
    let mode = state.borrow().levels.mode;
    let unsent = oven.shutdown().await;
    outcome?;
    if mode != AgentMode::Plan || unsent != 0 || oven.session_id().is_some() {
        return Err(AppError::Runtime("Unexpected workspace state".into()));
    }
    Ok(format!("Oven  ·  {} mode  ·  桌面连接正常", mode.label()))
}

fn main() -> Result<(), Box<dyn Error>> {
    let runtime = Runtime::new()?;
    let worker = runtime.spawn(check(std::env::current_dir()?));
    if std::env::args().any(|arg| arg == "--check") {
        println!("{}", runtime.block_on(worker)??);
        return Ok(());
    }

    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            cx.open_window(WindowOptions::default(), move |_, cx| {
                cx.new(move |cx: &mut Context<Probe>| {
                    cx.spawn(async move |view, cx| {
                        let status = match worker.await {
                            Ok(Ok(text)) => text,
                            Ok(Err(error)) => error.to_string(),
                            Err(error) => error.to_string(),
                        };
                        let _ = view.update(cx, |probe, cx| {
                            probe.0 = status;
                            cx.notify();
                        });
                    })
                    .detach();
                    Probe("Connecting to Oven…".into())
                })
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    Ok(())
}
