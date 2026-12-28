//! A second opener follows the writer's JSONL without starting a runtime,
//! connecting tools, loading session plugins or touching the recent index.
use super::*;
use crate::core::{
    config::{AppConfig, ProviderConfig},
    session::{Session, working_dir_notice},
    state::app_state,
};
use crate::runtime::hydrate_session;
use oven_agent::Agent;
use oven_llm::Router;
use oven_proto::SessionState;
use std::time::{Duration, SystemTime};

impl App {
    pub(crate) async fn open_reader(
        session: Session,
        root: PathBuf,
        config: &AppConfig,
    ) -> Result<Self, AppError> {
        let stamp = file_stamp(&session).await;
        let records = session.load_live_records().await?;
        let startup_notice = working_dir_notice(&records, &root);
        // Reuse the same history, thinking time, usage and todo restoration as
        // a writer. This agent has no providers or tools and never runs a turn.
        let mut agent = Agent::new(Router::new(), Vec::new());
        let mut selection = agent.selection();
        selection.set_permissions(config.startup_permissions());
        agent.set_selection(selection);
        hydrate_session(&mut agent, &records);
        let provider = config.active_provider_config();
        let mut initial = app_state(
            &agent,
            provider.map(ProviderConfig::view).unwrap_or_default(),
            config.configured_providers(),
            SessionState {
                archive: None,
                persisted: true,
                id: Some(session.id().to_owned()),
                title: crate::session::session_title(&records),
                read_only: true,
            },
        );
        initial.levels.model = provider
            .map(ProviderConfig::effective_model)
            .unwrap_or_default();
        let (tx, state) = watch::channel(initial);
        let join = tokio::spawn(follow(session, agent, stamp, tx));
        Ok(Self {
            id: AppId::next(),
            driver: None,
            remote: None,
            subscribers: Subscribers::default(),
            join: Arc::new(Mutex::new(Some(join))),
            root,
            state,
            startup_notice,
        })
    }
}

// Title edits atomically replace the file while preserving its activity time.
#[derive(PartialEq)]
struct FileStamp {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    inode: u64,
    #[cfg(not(unix))]
    created: Option<SystemTime>,
}

async fn file_stamp(session: &Session) -> Option<FileStamp> {
    let metadata = tokio::fs::metadata(session.path()).await.ok()?;
    Some(FileStamp {
        len: metadata.len(),
        modified: metadata.modified().ok()?,
        #[cfg(unix)]
        inode: std::os::unix::fs::MetadataExt::ino(&metadata),
        #[cfg(not(unix))]
        created: metadata.created().ok(),
    })
}

async fn follow(
    session: Session,
    mut agent: Agent,
    mut stamp: Option<FileStamp>,
    tx: watch::Sender<AppState>,
) {
    loop {
        tokio::select! {
            _ = tx.closed() => return,
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
        }
        let next = file_stamp(&session).await;
        if next == stamp {
            continue;
        }
        // Rewind can truncate or replace the file. Keep the last consistent
        // snapshot until a read completes without a concurrent change.
        let Ok(records) = session.load_live_records().await else {
            continue;
        };
        if file_stamp(&session).await != next {
            continue;
        }
        stamp = next;
        hydrate_session(&mut agent, &records);
        let history = agent.history_snapshot();
        tx.send_modify(|state| {
            state.history = history;
            state.turn_changes = agent.turn_changes();
            state.levels.session.archive = agent.archive().cloned();
            state.levels.session.title = crate::session::session_title(&records);
            state.levels.todos = agent.todos().clone();
            state.levels.last_turn_usage = agent.last_turn_usage();
            state.levels.context_breakdown = agent.context_breakdown();
            state.levels.context_tokens = crate::core::state::context_tokens(&agent);
            state.revision += 1;
        });
    }
}
