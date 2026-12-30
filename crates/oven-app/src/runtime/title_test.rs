use super::{
    App, AppConfig, AppId, BoxStream, CallOptions, ModelId, ModelInfo, Provider, ProviderError,
    ProviderName, Request, Response, Session, StreamEvent, agent_from, canonical_root, history,
    session_records, spawn_runtime, text_response, wait_settled,
};
use crate::session::session_title;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::Notify;
use tokio::time::timeout;

const CHAT: &str = "mock/chat";
const TITLE: &str = "mock/title";
const ANSWER: &str = "Here is the answer";
const SUBJECT: &str = "调试菜单";
const DEADLINE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Calls {
    foreground: Mutex<Vec<bool>>,
    background: Mutex<Vec<(Request, CallOptions)>>,
    started: Notify,
    release: Notify,
    dropped: Notify,
}

struct Finished<'a>(&'a Notify);
impl Drop for Finished<'_> {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

struct Fixture {
    calls: Arc<Calls>,
    native: bool,
    fail: bool,
}

#[async_trait]
impl Provider for Fixture {
    async fn complete(
        &self,
        req: &Request,
        options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        if options.model.as_str() == TITLE {
            let _finished = Finished(&self.calls.dropped);
            self.calls
                .background
                .lock()
                .unwrap()
                .push((req.clone(), options.clone()));
            self.calls.started.notify_one();
            self.calls.release.notified().await;
            if self.fail {
                return Err(ProviderError::Api {
                    status: 400,
                    body: "title unavailable".into(),
                });
            }
            return Ok(text_response(&format!("「{SUBJECT}」")));
        }
        assert_eq!(options.model.as_str(), CHAT);
        self.calls
            .foreground
            .lock()
            .unwrap()
            .push(options.conversation_title.is_some());
        if let Some(slot) = &options.conversation_title
            && !self.fail
        {
            slot.set(SUBJECT.into()).unwrap();
        }
        Ok(text_response(ANSWER))
    }
    async fn stream(
        &self,
        _: &Request,
        _: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        unreachable!()
    }
    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }
    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("mock".into())
    }
    fn supports_conversation_title(&self) -> bool {
        self.native
    }
}

async fn fixture(model: Option<&str>, native: bool, fail: bool) -> (TempDir, App, Arc<Calls>) {
    let root = tempfile::tempdir().unwrap();
    let calls = Arc::new(Calls::default());
    let mut agents = agent_from(Box::new(Fixture {
        calls: calls.clone(),
        native,
        fail,
    }));
    agents.main.set_model(CHAT);
    agents.main.ensure_session_meta(canonical_root(root.path()));
    let session = Session::open(&root.path().join("sessions"), "chat")
        .await
        .unwrap()
        .lock_writer()
        .await
        .unwrap();
    let mut config = AppConfig::empty();
    config.title_model = model.map(str::to_owned);
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        Some(session),
        root.path().into(),
        config,
        None,
    );
    (root, handle, calls)
}

async fn saved(root: &TempDir) -> Option<String> {
    session_title(&session_records(&root.path().join("sessions"), "chat").await)
}

#[tokio::test]
async fn native_title_commits_in_first_header_without_an_extra_call() {
    for (model, native, fail, expected) in [
        (None, true, false, Some(SUBJECT)),
        (Some(CHAT), true, false, Some(SUBJECT)),
        (None, true, true, None),
        (Some("off"), true, false, None),
        (None, false, false, None),
        (Some("unconfigured/title"), true, false, None),
    ] {
        let (root, app, calls) = fixture(model, native, fail).await;
        assert_eq!(app.prompt("first").await.unwrap(), ANSWER);
        assert_eq!(app.prompt("second").await.unwrap(), ANSWER);
        assert_eq!(app.state().levels.session.title.as_deref(), expected);
        assert_eq!(saved(&root).await.as_deref(), expected);
        assert_eq!(
            *calls.foreground.lock().unwrap(),
            [native && (model.is_none() || model == Some(CHAT)), false]
        );
        assert!(calls.background.lock().unwrap().is_empty());
        app.shutdown().await;
    }
}

#[tokio::test]
async fn selected_model_runs_once_in_background_and_only_sees_bounded_text() {
    let (root, app, calls) = fixture(Some(TITLE), true, false).await;
    let prompt = "图".repeat(700);
    assert_eq!(
        timeout(DEADLINE, app.prompt(prompt))
            .await
            .unwrap()
            .unwrap(),
        ANSWER
    );
    timeout(DEADLINE, calls.started.notified()).await.unwrap();
    assert_eq!(
        timeout(DEADLINE, app.prompt("second"))
            .await
            .unwrap()
            .unwrap(),
        ANSWER
    );
    assert!(saved(&root).await.is_none());
    assert_eq!(*calls.foreground.lock().unwrap(), [false, false]);
    {
        let requests = calls.background.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let (request, options) = &requests[0];
        assert!(request.tools.is_empty());
        assert_eq!(request.messages.len(), 1);
        assert_eq!(request.messages[0].text(), "图".repeat(600));
        assert_eq!(options.sampling.max_tokens, Some(128));
        assert!(options.conversation_title.is_none());
    }
    let mut states = app.watch_state();
    calls.release.notify_one();
    timeout(
        DEADLINE,
        states.wait_for(|state| state.levels.session.title.is_some()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(app.state().levels.session.title.as_deref(), Some(SUBJECT));
    assert_eq!(saved(&root).await.as_deref(), Some(SUBJECT));
    assert_eq!(history(&app).len(), 4);
    app.shutdown().await;
}

#[tokio::test]
async fn manual_rename_clear_and_shutdown_cancel_pending_generation() {
    for action in ["rename", "remove", "clear", "shutdown", "failure"] {
        let (root, app, calls) = fixture(Some(TITLE), false, action == "failure").await;
        assert_eq!(app.prompt("first").await.unwrap(), ANSWER);
        timeout(DEADLINE, calls.started.notified()).await.unwrap();
        match action {
            "rename" => app
                .rename_session("chat", Some("Mine".into()))
                .await
                .unwrap(),
            "remove" => app.rename_session("chat", None).await.unwrap(),
            "clear" => {
                let mut events = app.subscribe();
                app.submit(app.classify("/clear")).await.unwrap();
                wait_settled(&mut events).await;
                assert!(app.session_id().is_none());
            }
            "shutdown" => {
                app.shutdown().await;
            }
            _ => calls.release.notify_one(),
        }
        timeout(DEADLINE, calls.dropped.notified()).await.unwrap();
        let title = (action == "rename").then_some("Mine");
        assert_eq!(saved(&root).await.as_deref(), title);
        assert_eq!(app.state().levels.session.title.as_deref(), title);
        if action != "shutdown" {
            app.shutdown().await;
        }
    }
}
