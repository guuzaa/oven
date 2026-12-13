//! One Tokio worker owns each live App. A slow window only retains the latest frame.
use oven_app::*;
use oven_llm::{ContentBlock, Role};
use oven_proto::Record;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{broadcast::error::TryRecvError, mpsc, watch};

#[derive(Clone)]
pub struct Row {
    pub label: String,
    pub body: String,
    pub failed: bool,
}
impl Row {
    fn new(label: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            body: body.into(),
            failed: false,
        }
    }
}
/// Chunk before publishing so an expanded file only shapes visible lines.
#[derive(Default)]
pub struct FileChange {
    pub path: String,
    pub edits: usize,
    pub added: usize,
    pub removed: usize,
    pub chunks: Vec<String>,
}

impl FileChange {
    fn append(&mut self, diff: &str) {
        self.edits += 1;
        let mut chunk = String::new();
        for (i, line) in diff.lines().enumerate() {
            if i > 0 && i % 48 == 0 {
                self.chunks.push(std::mem::take(&mut chunk));
            }
            self.added += usize::from(line.starts_with('+'));
            self.removed += usize::from(line.starts_with('-'));
            if !chunk.is_empty() {
                chunk.push('\n');
            }
            chunk.push_str(line);
        }
        if !chunk.is_empty() {
            self.chunks.push(chunk);
        }
    }
}

#[derive(Default)]
pub struct History {
    pub rows: Vec<Row>,
    pub files: Arc<Vec<FileChange>>,
}
impl History {
    fn read(state: &AppState) -> Self {
        let mut result = Self::default();
        let mut files: Vec<FileChange> = vec![];
        let mut calls = std::collections::HashMap::new();
        for msg in &state.history {
            if msg.role == Role::System {
                continue;
            }
            for block in &msg.content {
                match block {
                    ContentBlock::Text { text } if !text.is_empty() => result.rows.push(Row::new(
                        if msg.role == Role::User {
                            "你"
                        } else {
                            "Oven"
                        },
                        text,
                    )),
                    ContentBlock::ToolUse(call) => {
                        let view = present_tool(call.name(), call.input());
                        calls.insert(call.id(), (call, view));
                    }
                    ContentBlock::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    } => {
                        let output = content
                            .iter()
                            .filter_map(|b| {
                                if let ContentBlock::Text { text } = b {
                                    Some(text.as_str())
                                } else {
                                    None
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        let mut row = Row::new("工具结果", output);
                        row.failed = *is_error;
                        if let Some((call, view)) = calls.remove(tool_use_id.as_str()) {
                            row.label = view.summary;
                            if matches!(call.name(), "file_edit" | "file_write")
                                && !is_error
                                && let Some(path) = call.input()["path"].as_str()
                                && let Some(diff) = view.detail
                            {
                                let index = files
                                    .iter()
                                    .position(|file| file.path == path)
                                    .unwrap_or_else(|| {
                                        files.push(FileChange {
                                            path: path.into(),
                                            ..Default::default()
                                        });
                                        files.len() - 1
                                    });
                                files[index].append(&diff);
                            }
                        }
                        result.rows.push(row);
                    }
                    _ => {}
                }
            }
        }
        result.files = Arc::new(files);
        result
    }
}

#[derive(Clone)]
pub struct Prompt {
    pub id: UserRequestId,
    pub text: String,
    pub options: Vec<(String, UserResponse)>,
    pub free: bool,
}
impl Prompt {
    fn from_event(event: AgentEvent) -> Option<Self> {
        use UserResponse::*;
        match event {
            AgentEvent::Tool(ToolEvent::ApprovalRequested {
                request_id,
                name,
                view,
                ..
            }) => Some(Self {
                id: request_id,
                text: format!(
                    "请求执行 {name}\n{}\n{}",
                    view.summary,
                    view.detail.unwrap_or_default()
                ),
                options: vec![
                    ("拒绝".into(), Approval(ApprovalDecision::Rejected)),
                    ("允许本次".into(), Approval(ApprovalDecision::Approved)),
                ],
                free: false,
            }),
            AgentEvent::Tool(ToolEvent::QuestionAsked {
                request_id,
                question,
            }) => {
                let mut options: Vec<_> = question
                    .options
                    .into_iter()
                    .map(|o| {
                        let label = match o.description {
                            Some(d) => format!("{} · {d}", o.label),
                            None => o.label.clone(),
                        };
                        (label, Answer(AnswerResponse::Answered { answer: o.label }))
                    })
                    .collect();
                options.push(("跳过".into(), Answer(AnswerResponse::Declined)));
                Some(Self {
                    id: request_id,
                    text: question.question,
                    options,
                    free: true,
                })
            }
            AgentEvent::Turn(TurnEvent::LoopLimitReached {
                request_id,
                max_iters,
            }) => Some(Self {
                id: request_id,
                text: format!("已达到 {max_iters} 步上限，是否继续？"),
                options: vec![
                    ("结束".into(), LoopLimit(LoopLimitDecision::Exit)),
                    ("继续".into(), LoopLimit(LoopLimitDecision::Continue)),
                ],
                free: false,
            }),
            _ => None,
        }
    }
}
#[derive(Clone)]
pub struct Frame {
    pub levels: AppLevels,
    pub history: Arc<History>,
    pub pending: Option<Prompt>,
    pub live: String,
    cancelled: bool,
    pub progress: String,
    pub error: Option<String>,
    pub notice: Option<(String, Instant)>,
}
impl Frame {
    fn event(&mut self, kind: &AppEventKind) {
        match kind {
            AppEventKind::Error { message } => self.error = Some(message.clone()),
            AppEventKind::Notification { text } => {
                self.notice = Some((text.clone(), Instant::now()))
            }
            AppEventKind::Agent(a) if a.agent_id == self.levels.agent_id => match &a.event {
                AgentEvent::Stream(StreamEvent::TextDelta { text }) => self.live.push_str(text),
                AgentEvent::Turn(TurnEvent::StepStarted { index }) => {
                    self.progress = format!("第 {index} 步 · 正在生成")
                }
                AgentEvent::Turn(TurnEvent::Cancelled { .. }) => self.cancelled = true,
                AgentEvent::Turn(TurnEvent::Failed { error, .. }) => {
                    self.error = Some(error.to_string())
                }
                AgentEvent::Tool(ToolEvent::Started { view, .. }) => {
                    self.progress = view.summary.clone()
                }
                AgentEvent::Tool(ToolEvent::Finished { name, .. }) => {
                    self.live.push_str(&format!("\n\n· {name}\n\n"))
                }
                _ => {}
            },
            _ => {}
        }
    }
}
pub struct Connection {
    pub send: mpsc::UnboundedSender<Command>,
    pub frames: watch::Receiver<Frame>,
}
pub async fn connect(
    root: PathBuf,
    id: Option<String>,
    mut quit: watch::Receiver<bool>,
    ready: tokio::sync::oneshot::Sender<anyhow::Result<Connection>>,
) {
    let result = async {
        anyhow::ensure!(root.is_dir(), "项目目录不可用");
        anyhow::ensure!(dirs::sessions_dir().is_some(), "未找到会话存储目录");
        let mut builder = AppBuilder::new(root);
        builder.load_config().await?;
        builder.load_memory().await;
        Ok(builder.open_session(id.as_deref()).await?)
    }
    .await;
    let app = match result {
        Ok(app) => app,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let mut events = app.subscribe_bounded();
    let mut state = app.watch_state();
    let initial = app.state();
    let mut frame = Frame {
        history: Arc::new(History::read(&initial)),
        levels: initial.levels,
        pending: None,
        cancelled: false,
        live: String::new(),
        progress: String::new(),
        error: app.startup_notice().map(str::to_owned),
        notice: None,
    };
    let (send, mut commands) = mpsc::unbounded_channel();
    let (tx, frames) = watch::channel(frame.clone());
    let _ = ready.send(Ok(Connection { send, frames }));
    // The runtime persists completed steps. Keep any interrupted delta in
    // this window, outside the model context and the JSONL history.
    let mut interrupted: Vec<(usize, String)> = vec![];
    let mut submitted = None;
    loop {
        tokio::select! {
            _=quit.changed()=>break,
            _=tx.closed()=>break,
            command=commands.recv()=>{
                let Some(command)=command else{break};
                frame.error=None;
                if let Command::Submit{input:Input::Chat(text)}=&command{
                    submitted=Some(text.clone());
                }
                match app.apply(command).await {
                    Err(e)=>frame.error=Some(e.to_string()),
                    Ok(CommandResult::Refused)=>frame.error=Some("请求已失效，请检查当前状态".into()),
                    _=>{}
                }
            }
            result=state.changed()=>if result.is_err(){break},
            event=events.recv()=>match event{
                Ok(e)=>frame.event(&e.kind),
                Err(tokio::sync::broadcast::error::RecvError::Closed)=>break,
                Err(_)=>{events=app.subscribe_bounded();frame.live.clear()}
            }
        }
        tokio::time::sleep(Duration::from_millis(16)).await;
        loop {
            match events.try_recv() {
                Ok(e) => frame.event(&e.kind),
                Err(TryRecvError::Lagged(_)) => {
                    events = app.subscribe_bounded();
                    frame.live.clear();
                    break;
                }
                Err(_) => break,
            }
        }
        let current = state.borrow_and_update().clone();
        if current.levels.phase.is_active()
            && let Some(text) = submitted.take()
        {
            let mut rows = frame.history.rows.clone();
            rows.push(Row::new("你", text));
            frame.history = Arc::new(History {
                rows,
                files: frame.history.files.clone(),
            });
        }
        if current.levels.phase.is_idle() {
            if current.levels.session.id != frame.levels.session.id
                && frame.levels.session.id.is_some()
            {
                interrupted.clear()
            }
            let mut history = History::read(&current);
            if frame.cancelled && !frame.live.is_empty() {
                interrupted.push((history.rows.len(), std::mem::take(&mut frame.live)));
            }
            frame.cancelled = false;
            for (at, text) in interrupted.iter().rev() {
                if *at <= history.rows.len() {
                    history.rows.insert(*at, Row::new("Oven · 已停止", text))
                }
            }
            frame.history = Arc::new(history);
            frame.live.clear();
            frame.progress.clear();
        }
        frame.levels = current.levels;
        frame.pending = app
            .pending_request()
            .and_then(|(_, event)| Prompt::from_event(event));
        tx.send_replace(frame.clone());
    }
    app.shutdown().await;
}

pub async fn saved(root: &Path) -> anyhow::Result<Vec<(String, String)>> {
    let Some(dir) = dirs::sessions_dir() else {
        return Ok(vec![]);
    };
    if !dir.is_dir() {
        return Ok(vec![]);
    }
    let root = session::canonical_root(root);
    let mut entries = tokio::fs::read_dir(&dir).await?;
    let mut found = vec![];
    'entries: while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        if path.extension().is_none_or(|x| x != "jsonl") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        // Only inspect the meta and first user record, even for large transcripts.
        if !entry.file_type().await?.is_file() {
            continue;
        }
        let Ok(file) = tokio::fs::File::open(&path).await else {
            continue;
        };
        let mut lines = BufReader::new(file).lines();
        let mut matches_root = false;
        while let Ok(Some(line)) = lines.next_line().await {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Record>(&line) {
                Ok(Record::SessionMeta(m)) if m.working_dir.as_ref() == Some(&root) => {
                    matches_root = true
                }
                Ok(Record::Message { message, .. })
                    if matches_root && message.role == Role::User =>
                {
                    found.push((id.to_owned(), message.text().chars().take(64).collect()));
                    break;
                }
                _ if !matches_root => continue 'entries,
                _ => {}
            }
        }
    }
    found.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    Ok(found)
}

pub fn tools() -> String {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let names = if cfg!(windows) {
        ["powershell.exe", "git.exe", "rg.exe"]
    } else {
        ["bash", "git", "rg"]
    };
    names
        .into_iter()
        .map(|name| {
            let found = std::env::split_paths(&path).any(|dir| dir.join(name).is_file());
            if found {
                name.to_owned()
            } else {
                format!("{name} 缺失")
            }
        })
        .collect::<Vec<_>>()
        .join("  ·  ")
}

pub async fn check() -> anyhow::Result<()> {
    let app = AppBuilder::new(std::env::current_dir()?)
        .with_trace_mode(trace::TraceMode::Quiet)
        .open_interactive()
        .await?;
    let mut state = app.watch_state();
    let events = app.subscribe_bounded();
    app.apply(Command::SetMode {
        mode: AgentMode::Plan,
    })
    .await?;
    let changed = state.borrow_and_update().levels.mode == AgentMode::Plan;
    let unsent = app.shutdown().await;
    anyhow::ensure!(
        changed && unsent == 0 && app.session_id().is_none() && app.pending_request().is_none(),
        "unexpected workspace state"
    );
    drop(events);
    println!("Oven · {}", tools());
    Ok(())
}

#[cfg(test)]
mod tests;
