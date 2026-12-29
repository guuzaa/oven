use super::{
    BlockKind, LocalSessionId, Scenario, common, fixture_home, isolated, projects::start_scheduler,
};
use crate::desktop::{Session, commands};
use anyhow::Result;
use axum::{
    Router,
    response::sse::{Event, Sse},
    routing::post,
};
use futures::{StreamExt, stream};
use gpui::TestAppContext;
use oven_client::TurnEnd;
use serde_json::{Value, json};
use std::{convert::Infallible, fs, path::PathBuf};
use tokio::sync::{mpsc, oneshot};

const FIRST: &str = "first parallel question";
const SECOND: &str = "other parallel question";
const DRAFT: &str = "keep this draft";
type Gate = oneshot::Sender<()>;

async fn provider() -> Result<mpsc::UnboundedReceiver<Gate>> {
    let home = fixture_home(".settings-test")?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    fs::write(
        home.join(".oven/config.toml"),
        format!(
            r#"active = "fixture"
max_retries = 0
[providers.fixture]
model = "local"
api_key = "test-only"
base_url = "http://{address}/v1"
"#
        ),
    )?;
    let (tx, rx) = mpsc::unbounded_channel();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |body: String| async move {
            let request: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(request["stream"], true);
            let mut users = request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "user");
            let text = users.next().unwrap()["content"].to_string();
            assert!(users.next().is_none());
            let prompt = [FIRST, SECOND]
                .into_iter()
                .find(|s| text.contains(s))
                .unwrap();
            let (release, wait) = oneshot::channel();
            tx.send(release).unwrap();
            let chunks = stream::iter([
                (prompt, None),
                (" complete", Some(wait)),
                ("", None),
                ("[DONE]", None),
            ])
            .then(|(part, gate)| async move {
                if let Some(gate) = gate {
                    let _ = gate.await;
                }
                let data = if part == "[DONE]" {
                    part.to_owned()
                } else {
                    json!({
                        "id": "reply", "model": "local",
                        "choices": [{"index":0, "delta":{"content":part},
                            "finish_reason":part.is_empty().then_some("stop")}]
                    })
                    .to_string()
                };
                Ok::<_, Infallible>(Event::default().data(data))
            });
            Sse::new(chunks)
        }),
    );
    tokio::spawn(axum::serve(listener, router).into_future());
    Ok(rx)
}

fn open(run: &mut Scenario, root: PathBuf) -> Result<LocalSessionId> {
    run.step("open a shared chat", |d, _, cx| {
        let id = d.navigation.begin(None)?;
        d.resume_open(id, d.workers.open_shared(root.clone()), cx);
        Some(())
    })?;
    run.step("shared chat ready", |d, w, cx| {
        let id = d.active?;
        let chat = &d.sessions[&id];
        assert_eq!(chat.root, root);
        assert!(!chat.read_only());
        assert_eq!(chat.frame.levels.model, "fixture/local");
        (chat.idle() && chat.composer.draft.read(cx).focus.is_focused(w)).then_some(id)
    })
}

fn streamed(run: &mut Scenario, id: LocalSessionId, prompt: &str) -> Result<String> {
    run.step("partial reply", |d, _, _| {
        let chat = &d.sessions[&id];
        assert!(chat.error().is_none(), "{:?}", chat.error());
        assert!(
            !chat.detached(),
            "left an active chat without its controller"
        );
        chat.frame
            .live
            .iter()
            .find(|r| r.kind == BlockKind::Assistant && r.body == prompt)?;
        chat.frame.levels.session.id.clone()
    })
}

fn completed(run: &mut Scenario, id: LocalSessionId, prompt: &str) -> Result<()> {
    run.step("one complete answer", |d, _, _| {
        let chat = &d.sessions[&id];
        let end = chat.frame.end?;
        assert!(matches!(end, TurnEnd::Completed(_)), "{end:?}");
        if !chat.idle() {
            return None;
        }
        let rows = &chat.frame.history.blocks;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, BlockKind::User);
        assert_eq!(rows[0].body, prompt);
        assert_eq!(rows[1].kind, BlockKind::Assistant);
        assert_eq!(rows[1].body, format!("{prompt} complete"));
        Some(())
    })
}

#[gpui::test]
fn switching_between_streaming_chats_keeps_both_writers(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        run.app.update(|_, cx| commands::install(cx));
        let workers = start_scheduler(run)?;
        let mut pending = workers.rt.block_on(provider())?;
        let root = std::env::current_dir()?.canonicalize()?;
        let first = open(run, root.clone())?;
        run.app.simulate_input(FIRST);
        run.app.simulate_keystrokes("enter");
        let first_id = streamed(run, first, FIRST)?;
        let finish_first = pending.try_recv()?;
        run.app.simulate_input(DRAFT);
        let second = open(run, root.clone())?;
        assert_ne!(first, second);
        run.app.simulate_input(SECOND);
        run.app.simulate_keystrokes("enter");
        let second_id = streamed(run, second, SECOND)?;
        assert_ne!(first_id, second_id);
        let finish_second = pending.try_recv()?;
        let observer = workers.rt.block_on(oven_client::open_interactive(
            &root,
            Some(&second_id),
            false,
            oven_app::trust::Environment::Sandbox,
        ))?;
        let _events = observer.subscribe();
        let state = observer.watch_state();
        assert!(observer.is_read_only());
        run.step(
            "switch back while both replies are streaming",
            |d, _, cx| {
                assert!(d.sessions[&first].frame.levels.phase.is_active());
                d.activate(first, cx);
                Some(())
            },
        )?;
        streamed(run, first, FIRST)?;
        streamed(run, second, SECOND)?;
        assert!(observer.is_read_only());
        finish_second.send(()).unwrap();
        completed(run, second, SECOND)?;
        run.step("release only the idle chat", |d, _, _| {
            assert_eq!(d.active, Some(first));
            assert!(d.sessions[&first].frame.levels.phase.is_active());
            assert!(d.sessions[&second].detached());
            assert!(state.has_changed().is_ok(), "observer disconnected");
            (!state.borrow().levels.session.read_only).then_some(())
        })?;
        workers.rt.block_on(observer.shutdown());
        finish_first.send(()).unwrap();
        completed(run, first, FIRST)?;
        run.step("each draft stayed with its owner", |d, _, cx| {
            assert_eq!(d.sessions[&first].composer.draft.read(cx).text, DRAFT);
            assert!(d.sessions[&second].composer.draft.read(cx).text.is_empty());
            Some(())
        })?;
        assert!(pending.is_empty());
        Ok(())
    });
}

#[gpui::test]
fn switching_workspaces_in_the_submission_frame_keeps_the_request(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        run.app.update(|_, cx| commands::install(cx));
        let workers = start_scheduler(run)?;
        let mut pending = workers.rt.block_on(provider())?;
        let foreground = open(run, std::env::current_dir()?.canonicalize()?)?;
        run.app.simulate_input(FIRST);
        run.app.simulate_keystrokes("enter");
        streamed(run, foreground, FIRST)?;
        let _held = pending.try_recv()?;
        let root = fixture_home(".settings-test")?.join("another");
        fs::create_dir(&root)?;
        let background = open(run, root.canonicalize()?)?;
        run.step(
            "submit and switch before the first acknowledgement",
            |d, _, cx| {
                d.sessions[&background]
                    .composer
                    .draft
                    .update(cx, |f, cx| f.set(SECOND.into(), cx));
                d.session_action(background, cx, Session::send);
                d.activate(foreground, cx);
                Some(())
            },
        )?;
        streamed(run, background, SECOND)?;
        run.app.dispatch_action(commands::Stop);
        run.step("stop only the foreground turn", |d, _, _| {
            let end = d.sessions[&foreground].frame.end?;
            assert!(matches!(end, TurnEnd::Cancelled(_)), "{end:?}");
            assert!(d.sessions[&background].frame.levels.phase.is_active());
            Some(())
        })?;
        pending.try_recv()?.send(()).unwrap();
        completed(run, background, SECOND)?;
        run.step("the background result did not change focus", |d, _, _| {
            assert_eq!(d.active, Some(foreground));
            assert!(d.sessions[&background].detached());
            Some(())
        })?;
        assert!(pending.is_empty());
        Ok(())
    });
}
