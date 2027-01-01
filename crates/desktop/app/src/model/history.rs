use super::{
    diff::unified_edit,
    outcome::{Outcome, TaskSource},
};
use crate::i18n::Key;
use base64::{Engine, engine::general_purpose::STANDARD};
use oven_app::session::changes::{FileInfo, Source};
use oven_app::{AnswerTool, HistoryEntry, Question, QuestionOption, ToolView, present_tool};
use oven_llm::{ContentBlock, ImageRef, ImageSource, Role, ToolUse};
use std::{num::NonZeroU64, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockKind {
    User,
    Watch(u64, Key),
    Assistant,
    Thinking(Option<u64>),
    Stopped,
    Question(Vec<QuestionOption>),
    Reply,
    Skipped,
    Tool(String),
}
#[derive(Clone)]
pub struct Block {
    pub kind: BlockKind,
    pub summary: bool,
    pub(crate) archive_index: Option<usize>,
    pub message_index: Option<usize>,
    // Only echoes from this connection carry the local command number.
    pub(crate) local_command: Option<NonZeroU64>,
    pub timestamp_ms: Option<u64>,
    pub model: Option<Arc<str>>,
    pub images: Vec<oven_llm::ImageRef>,
    pub body: String,
    pub failed: bool,
    pub activity_title: Option<String>,
    pub tool_status: Option<crate::i18n::Key>,
    pub running: bool,
    pub detail: Option<String>,
    pub file: Option<(String, bool)>,
    pub outcome: Option<Arc<Outcome>>,
    pub workspace: Option<Arc<WorkspaceChanges>>,
}
impl Block {
    pub fn task(&self) -> Option<TaskSource> {
        match self.outcome.as_deref() {
            Some(Outcome::Task(task)) if self.archive_index.is_none() => Some(*task),
            _ => None,
        }
    }

    pub fn with_images(text: String, images: Vec<oven_llm::ImageRef>) -> Self {
        Self {
            images,
            ..Self::new(BlockKind::User, text)
        }
    }

    fn assistant_image(source: &ImageSource) -> Self {
        // Route structured blocks through the same preview and remote opt-in as Markdown.
        const MAX_BASE64: usize = (10_usize * 1024 * 1024).div_ceil(3) * 4;
        let image = match source {
            ImageSource::Asset(image) => Some(image.clone()),
            ImageSource::Base64 { data, .. } if data.len() <= MAX_BASE64 => STANDARD
                .decode(data)
                .ok()
                .and_then(|bytes| oven_app::images::from_bytes(&bytes).ok()),
            ImageSource::Url { url } => {
                if let Ok(url) = url::Url::parse(url)
                    && matches!(url.scheme(), "http" | "https")
                {
                    return Self::new(BlockKind::Assistant, format!("![](<{url}>)"));
                }
                None
            }
            _ => None,
        };
        if let Some(image) = image {
            Self {
                images: vec![image.clone()],
                ..Self::new(BlockKind::Assistant, format!("![](asset:{})", image.id))
            }
        } else {
            Self::new(BlockKind::Assistant, "![](asset:unavailable)")
        }
    }

    fn text(role: Role, text: &str) -> Self {
        if role == Role::User
            && let Some(body) = text
                .strip_prefix(oven_app::WATCH_MARK)
                .and_then(|s| s.strip_prefix(' '))
            && let Some(row) = Self::watch_notice(body)
        {
            return row;
        }
        let kind = if role == Role::User {
            BlockKind::User
        } else {
            BlockKind::Assistant
        };
        let mut row = Self::new(kind, text);
        if role == Role::Assistant {
            row.outcome = Outcome::review(text).map(Arc::new);
        }
        row
    }

    fn tool_use(call: &ToolUse, source: TaskSource) -> Self {
        if call.name() == AnswerTool::NAME
            && let Ok(q) = AnswerTool::parse(call.input())
        {
            Self::question(q)
        } else {
            let mut row = Self::tool(call.name(), present_tool(call.name(), call.input()), source);
            if matches!(call.name(), "file_read" | "file_edit" | "file_write")
                && let Some(path) = call.input()["path"].as_str()
            {
                row.file = Some((path.to_owned(), call.name() != "file_read"));
            }
            row
        }
    }

    pub fn tool(name: &str, mut view: ToolView, source: TaskSource) -> Self {
        // The same label is shown before approval, on refusal and after execution.
        if name == "bash" && view.summary.starts_with("Ran ") {
            view.summary.drain(..4);
        }
        let mut row = Self::new(BlockKind::Tool(view.summary), "");
        row.activity_title = view.activity_title.map(Arc::unwrap_or_clone);
        row.detail = view.detail;
        if name == "task" {
            row.outcome = Some(Arc::new(Outcome::Task(source)));
        }
        row
    }

    pub fn question(q: Question) -> Self {
        Self::new(BlockKind::Question(q.options), q.question)
    }

    pub fn answer(output: &str) -> Option<Self> {
        if AnswerTool::was_skipped(output) {
            Some(Self::new(BlockKind::Skipped, ""))
        } else {
            AnswerTool::reply_from_output(output).map(|text| Self::new(BlockKind::Reply, text))
        }
    }

    pub fn new(kind: BlockKind, body: impl Into<String>) -> Self {
        Self {
            kind,
            summary: false,
            archive_index: None,
            message_index: None,
            local_command: None,
            timestamp_ms: None,
            model: None,
            images: Vec::new(),
            body: body.into(),
            failed: false,
            activity_title: None,
            tool_status: None,
            running: false,
            detail: None,
            file: None,
            outcome: None,
            workspace: None,
        }
    }
}
/// Chunk before publishing so an expanded file only shapes visible lines.
#[derive(Clone, Default)]
pub struct FileChange {
    pub path: String,
    pub edits: usize,
    pub added: usize,
    pub removed: usize,
    pub failures: usize,
    pub chunks: Vec<FileChunk>,
    pub kind: Option<oven_app::ChangeKind>,
    pub uncounted: bool,
}

#[derive(Clone)]
pub struct FileChunk {
    pub attempt: usize,
    pub first: bool,
    pub failed: bool,
    pub body: Arc<str>,
}

pub struct WorkspaceChanges {
    pub summary: Arc<oven_app::TurnChanges>,
    source: Option<Source>,
}

impl WorkspaceChanges {
    pub fn new(summary: &Arc<oven_app::TurnChanges>, source: Option<&Source>) -> Arc<Self> {
        Arc::new(Self {
            summary: summary.clone(),
            source: source.cloned(),
        })
    }

    pub fn manifest(&self) -> Option<Vec<FileInfo>> {
        if let Some(inline) = &self.summary.inline {
            return Some(inline.iter().map(FileInfo::from).collect());
        }
        self.source.as_ref()?.manifest(&self.summary)
    }

    pub fn files(&self) -> Arc<Vec<FileChange>> {
        let source = self
            .summary
            .inline
            .clone()
            .or_else(|| self.source.as_ref()?.load(&self.summary));
        let files = source
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|change| {
                let (added, removed) = change.lines.unwrap_or_default();
                let mut file = FileChange {
                    path: change.path.clone(),
                    kind: Some(change.kind),
                    uncounted: change.lines.is_none(),
                    added,
                    removed,
                    ..Default::default()
                };
                file.push_chunks(change.preview.as_deref().unwrap_or_default(), 1, false);
                file
            })
            .collect();
        Arc::new(files)
    }

    fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.summary.id.len()
            + self
                .summary
                .inline
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(|f| {
                    std::mem::size_of_val(f)
                        + f.path.len()
                        + f.preview.as_ref().map_or(0, String::len)
                })
                .sum::<usize>()
    }
}

impl FileChange {
    pub(crate) fn append(&mut self, text: &str, failed: bool) {
        if failed {
            self.failures += 1;
        } else {
            self.edits += 1;
        }
        let attempt = self.edits + self.failures;
        let edit = (!failed).then(|| unified_edit(text));
        self.push_chunks(edit.as_deref().unwrap_or(text), attempt, failed);
    }

    fn push_chunks(&mut self, text: &str, attempt: usize, failed: bool) {
        let mut lines = text.lines().peekable();
        let mut first = true;
        loop {
            let mut chunk = String::new();
            for (i, line) in lines.by_ref().take(super::diff::PAGE_LINES).enumerate() {
                if self.kind.is_none() && !failed {
                    self.added += usize::from(line.starts_with('+'));
                    self.removed += usize::from(line.starts_with('-'));
                }
                if i > 0 {
                    chunk.push('\n');
                }
                chunk.push_str(line);
            }
            self.chunks.push(FileChunk {
                attempt,
                first,
                failed,
                body: chunk.into(),
            });
            if lines.peek().is_none() {
                break;
            }
            first = false;
        }
    }

    pub fn diff(&self) -> String {
        self.chunks
            .iter()
            .filter(|c| !c.failed && !c.body.is_empty())
            .map(|c| c.body.as_ref())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Clone, Default)]
pub struct History {
    pub message_count: usize,
    pub deferred: Arc<[usize]>,
    // An edit stays valid when only the viewport changes.
    generation: Arc<()>,
    // Estimate once on publication, never walk every session on each live delta.
    pub cache_bytes: usize,
    // Cloning the list to append the pending input must not copy tool bodies.
    pub blocks: Vec<Arc<Block>>,
    pub files: Arc<Vec<FileChange>>,
}
#[derive(Default)]
pub(super) struct HistoryCache {
    messages: Vec<HistoryEntry>,
    history: Arc<History>,
    unmatched_calls: bool,
    source: Option<Source>,
}

impl HistoryCache {
    pub fn snapshot(&self) -> Arc<History> {
        self.history.clone()
    }

    // A page patch reuses the last message. A replacement snapshot always
    // decodes a new tail, even when its length and timestamps are identical.
    pub fn refresh_deferred(&mut self, current: &oven_app::AppState, displayed: &mut Arc<History>) {
        let deferred = &current.deferred_history;
        let old = &self.history;
        if Arc::ptr_eq(deferred, &old.deferred)
            || deferred == &old.deferred
            || self.messages.len() > current.history.len()
            || !self
                .messages
                .last()
                .zip(current.history.get(self.messages.len().saturating_sub(1)))
                .is_some_and(|(a, b)| Arc::ptr_eq(&a.message, &b.message))
        {
            return;
        }
        let history = Arc::make_mut(&mut self.history);
        for rows in history
            .blocks
            .chunk_by_mut(|a, b| a.message_index == b.message_index)
        {
            let Some(i) = rows[0].message_index else {
                continue;
            };
            let next = &current.history[i];
            if Arc::ptr_eq(&self.messages[i].message, &next.message) {
                continue;
            }
            let bodies = next
                .message
                .content
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::Text { text } => Some(text),
                    ContentBlock::Thinking { thinking } if next.message.role == Role::Assistant => {
                        Some(thinking)
                    }
                    _ => None,
                })
                .filter(|body| !body.trim().is_empty());
            for (row, body) in rows.iter_mut().zip(bodies) {
                let row = Arc::make_mut(row);
                history.cache_bytes -=
                    row.body.capacity() + row.outcome.as_ref().map_or(0, |o| o.bytes());
                row.body = body.clone();
                if row.kind == BlockKind::Assistant {
                    row.outcome = Outcome::review(body).map(Arc::new);
                }
                history.cache_bytes +=
                    row.body.capacity() + row.outcome.as_ref().map_or(0, |o| o.bytes());
            }
            self.messages[i] = next.clone();
        }
        history.deferred = deferred.clone();
        // A live prompt or locally interrupted answer is absent from the
        // persisted history. Keep these rows and their original positions.
        if displayed.blocks.len() == history.blocks.len() {
            *displayed = self.history.clone();
        } else {
            let frame = Arc::make_mut(displayed);
            let mut rows = history.blocks.iter().filter(|r| r.message_index.is_some());
            for row in frame
                .blocks
                .iter_mut()
                .filter(|r| r.message_index.is_some())
            {
                if let Some(updated) = rows.next() {
                    *row = updated.clone();
                }
            }
            frame.deferred = deferred.clone();
            frame.cache_bytes = history.cache_bytes;
        }
    }

    pub fn project(
        &mut self,
        messages: &[HistoryEntry],
        deferred: &Arc<[usize]>,
        summarized: bool,
        changes: &oven_app::ChangeIndex,
        source: Option<&Source>,
    ) -> Arc<History> {
        let prefix = self.messages.len();
        let extends = self.source.as_ref() == source
            && messages.len() >= prefix
            && self.messages.iter().zip(messages).all(|(a, b)| {
                Arc::ptr_eq(&a.message, &b.message)
                    && a.timestamp == b.timestamp
                    && a.model == b.model
                    && a.thinking_ms == b.thinking_ms
            });
        if extends && messages.len() == prefix {
            return self.snapshot();
        }
        // A result may refer to a call in a previous batch. Replay that case,
        // as well as rewinds and compactions, with a complete call map.
        let start = if extends && !self.unmatched_calls {
            prefix
        } else {
            self.history = Arc::default();
            self.messages.clear();
            0
        };
        self.source = source.cloned();
        self.messages.extend_from_slice(&messages[start..]);
        let history = Arc::make_mut(&mut self.history);
        history.deferred = deferred.clone();
        history.generation = Arc::default();
        self.unmatched_calls = history.append(messages, start, changes, source);
        if start == 0
            && summarized
            && let Some(first) = history.blocks.first_mut()
        {
            let first = Arc::make_mut(first);
            first.summary = true;
            first.message_index = None;
        }
        history.cache_bytes = history
            .blocks
            .iter()
            .map(|row| {
                std::mem::size_of::<Block>()
                    + row.workspace.as_ref().map_or(0, |w| w.bytes())
                    + row.body.capacity()
                    + row.activity_title.as_ref().map_or(0, String::capacity)
                    + row.outcome.as_ref().map_or(0, |o| o.bytes())
                    + row.detail.as_ref().map_or(0, String::capacity)
            })
            .sum::<usize>()
            + history
                .files
                .iter()
                .flat_map(|f| &f.chunks)
                .map(|c| c.body.len())
                .sum::<usize>();
        self.snapshot()
    }
}
impl History {
    pub fn archived(page: &oven_app::session::ArchivedPage) -> Self {
        let mut history = Arc::unwrap_or_clone(HistoryCache::default().project(
            &page.messages,
            &Arc::default(),
            page.starts_with_summary,
            &page.turn_changes,
            page.change_source.as_ref(),
        ));
        for row in &mut history.blocks {
            let row = Arc::make_mut(row);
            row.archive_index = row.message_index.take();
        }
        history
    }

    pub fn with_archive(&self, archive: &History) -> Arc<Self> {
        let mut blocks = Vec::with_capacity(archive.blocks.len() + self.blocks.len());
        blocks.extend_from_slice(&archive.blocks);
        blocks.extend_from_slice(&self.blocks);
        Arc::new(Self {
            blocks,
            message_count: self.message_count,
            deferred: self.deferred.clone(),
            generation: self.generation.clone(),
            cache_bytes: self.cache_bytes + archive.cache_bytes,
            files: self.files.clone(),
        })
    }

    pub fn same_generation(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.generation, &other.generation)
    }

    pub fn deferred_message(&self, raw: usize) -> Option<usize> {
        let index = self.blocks.get(raw)?.message_index?;
        self.deferred.binary_search(&index).ok().map(|_| index)
    }

    // Reconnecting rebuilds the history and every row, even for an unchanged session.
    pub fn has_new_activity_since(&self, previous: &Self) -> bool {
        let Some(last) = self.blocks.last() else {
            return false;
        };
        self.blocks.len() != previous.blocks.len()
            || previous.blocks.last().is_some_and(|old| {
                last.timestamp_ms != old.timestamp_ms
                    || last.kind != old.kind
                    || last.body != old.body
                    || last
                        .images
                        .iter()
                        .map(|image| &image.id)
                        .ne(old.images.iter().map(|image| &image.id))
            })
    }

    fn append_change(
        files: &mut Arc<Vec<FileChange>>,
        path: &str,
        detail: &str,
        is_error: bool,
    ) -> (usize, usize) {
        let files = Arc::make_mut(files);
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
        let file = &mut files[index];
        let (added, removed) = (file.added, file.removed);
        file.append(detail, is_error);

        (file.added - added, file.removed - removed)
    }

    fn append_batch(
        files: &mut Arc<Vec<FileChange>>,
        row: &mut Block,
        edits: Vec<ToolUse>,
        allow_undo: bool,
    ) {
        let mut batch = Vec::new();
        let mut preview = row.detail.take().unwrap_or_default();
        if !preview.is_empty() {
            preview.push_str("\n\n");
        }
        for edit in edits {
            let Some(path) = edit.input()["path"].as_str() else {
                continue;
            };
            let Some(detail) = present_tool(edit.name(), edit.input()).detail else {
                continue;
            };
            preview.push_str(&format!("{path}\n{detail}\n"));
            let (added, removed) = Self::append_change(files, path, &detail, false);
            batch.push((
                path.to_owned(),
                Outcome::edit(&edit, added, removed, allow_undo),
            ));
        }
        row.outcome = Some(Arc::new(Outcome::Batch(batch)));
        row.detail = Some(preview);
    }

    fn apply_tool_result(
        &mut self,
        matched: Option<(&oven_llm::ToolUse, usize)>,
        content: &[ContentBlock],
        images: &[ImageRef],
        is_error: bool,
        timestamp: u64,
        allow_undo: bool,
    ) {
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
        if let Some((call, index)) = matched {
            if matches!(self.blocks[index].kind, BlockKind::Question(_)) {
                if !is_error && let Some(reply) = Block::answer(&output) {
                    self.blocks.push(Arc::new(reply));
                    return;
                }
                let mut row = Block::new(BlockKind::Tool(call.name().into()), output);
                row.failed = is_error;
                self.blocks.push(Arc::new(row));
                return;
            }
            let row = Arc::make_mut(&mut self.blocks[index]);
            row.timestamp_ms = Some(timestamp);
            row.body = output;
            row.images = images.to_vec();
            row.failed = is_error;
            if call.name() == "bash"
                && let Some(command) = call.input()["command"].as_str()
            {
                row.outcome = Outcome::shell(command, &row.body, is_error).map(Arc::new);
            }
            // Saved tool results retain only the error flag and the original reason.
            if is_error
                && row.body == "tool execution was not performed: the user declined permission"
            {
                row.tool_status = Some(crate::i18n::Key::TraceRejected);
            }
            if matches!(call.name(), "file_edit" | "file_write")
                && let Some(path) = call.input()["path"].as_str()
                && let Some(detail) = if is_error {
                    Some(row.body.as_str())
                } else {
                    row.detail.as_deref()
                }
            {
                let (added, removed) = Self::append_change(&mut self.files, path, detail, is_error);
                if !is_error {
                    row.outcome = Some(Arc::new(Outcome::edit(call, added, removed, allow_undo)));
                }
            } else if !is_error
                && matches!(call.name(), oven_app::APPLY_EDITS | oven_app::PTC_TOOL)
                && let Some(edits) = oven_app::session::changes::applied_edits(&row.body)
            {
                Self::append_batch(&mut self.files, row, edits, allow_undo);
            }
        } else {
            let mut row = Block::new(BlockKind::Tool(String::new()), output);
            row.images = images.to_vec();
            row.failed = is_error;
            self.blocks.push(Arc::new(row));
        }
    }

    fn attach_changes(
        &mut self,
        first: usize,
        i: usize,
        changes: &oven_app::ChangeIndex,
        source: Option<&Source>,
    ) {
        let Some(summary) = changes.get(&i).filter(|s| !s.truncated) else {
            return;
        };
        let workspace = WorkspaceChanges::new(summary, source);
        if let Some(reply) = self.blocks[first..]
            .iter_mut()
            .rev()
            .find(|r| r.kind == BlockKind::Assistant)
        {
            Arc::make_mut(reply).workspace = Some(workspace);
        } else if summary.files > 0
            || summary.incomplete.is_some()
            || self.blocks[..first]
                .iter()
                .rev()
                .take_while(|r| match summary.first_message(i) {
                    Some(start) => r.message_index.is_some_and(|index| index >= start),
                    None => r.kind != BlockKind::User,
                })
                .any(|r| {
                    matches!(
                        r.outcome.as_deref(),
                        Some(Outcome::Edit { .. } | Outcome::Batch(_))
                    )
                })
        {
            let mut row = Block::new(BlockKind::Stopped, "");
            row.workspace = Some(workspace);
            self.blocks.push(Arc::new(row));
        }
    }

    fn append(
        &mut self,
        messages: &[HistoryEntry],
        start: usize,
        changes: &oven_app::ChangeIndex,
        source: Option<&Source>,
    ) -> bool {
        self.message_count = messages.len();
        let mut calls = std::collections::HashMap::new();
        for (i, entry) in messages.iter().enumerate().skip(start) {
            let msg = &entry.message;
            let first = self.blocks.len();
            if msg.role == Role::System {
                continue;
            }
            if msg.role == Role::User {
                let images: Vec<_> = msg.image_refs().cloned().collect();
                if !images.is_empty() {
                    let mut row = Block::with_images(msg.text(), images);
                    row.message_index = Some(i);
                    row.timestamp_ms = Some(entry.timestamp);
                    self.blocks.push(Arc::new(row));
                    self.attach_changes(first, i, changes, source);
                    continue;
                }
            }
            let mut ordinal = 0;
            for block in &msg.content {
                match block {
                    ContentBlock::Thinking { thinking }
                        if msg.role == Role::Assistant && !thinking.trim().is_empty() =>
                    {
                        self.blocks.push(Arc::new(Block::new(
                            BlockKind::Thinking(entry.thinking_ms),
                            thinking,
                        )));
                    }
                    ContentBlock::Text { text } if !text.trim().is_empty() => {
                        self.blocks.push(Arc::new(Block::text(msg.role, text)));
                    }
                    ContentBlock::Image { source } if msg.role == Role::Assistant => {
                        self.blocks.push(Arc::new(Block::assistant_image(source)));
                    }
                    ContentBlock::ToolUse(call) => {
                        let row = Block::tool_use(
                            call,
                            TaskSource::Saved {
                                message: i,
                                ordinal,
                            },
                        );
                        ordinal += 1;
                        calls.insert(call.id(), (call, self.blocks.len()));
                        self.blocks.push(Arc::new(row));
                    }
                    ContentBlock::ToolResult {
                        tool_use_id,
                        content,
                        images,
                        is_error,
                    } => {
                        // A rewind or branch can keep a tool edit but remove the
                        // end of its measured execution. Never offer legacy undo
                        // for that edit, even across intervening user messages.
                        let truncated = changes
                            .range(i..)
                            .next()
                            .is_some_and(|(&last, s)| s.truncated && last - i < s.message_count);
                        self.apply_tool_result(
                            calls.remove(tool_use_id.as_str()),
                            content,
                            images,
                            *is_error,
                            entry.timestamp,
                            !truncated,
                        );
                    }
                    _ => {}
                }
            }
            self.attach_changes(first, i, changes, source);
            for row in &mut self.blocks[first..] {
                let row = Arc::make_mut(row);
                row.message_index = Some(i);
                row.timestamp_ms = Some(entry.timestamp);
                if matches!(row.kind, BlockKind::Assistant | BlockKind::Question(_)) {
                    row.model.clone_from(&entry.model);
                }
            }
        }
        !calls.is_empty()
    }
}

#[cfg(test)]
impl HistoryCache {
    fn project_test(
        &mut self,
        messages: &[Arc<oven_llm::Message>],
        timestamps: &[u64],
    ) -> Arc<History> {
        let entries = messages
            .iter()
            .enumerate()
            .map(|(index, message)| HistoryEntry {
                model: None,
                message: message.clone(),
                timestamp: timestamps.get(index).copied().unwrap_or_default(),
                thinking_ms: None,
            })
            .collect::<Vec<_>>();
        self.project(&entries, &Arc::default(), false, &Default::default(), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_llm::Message;
    use serde_json::json;

    fn tool_call(id: &str, name: &str, input: serde_json::Value) -> Arc<Message> {
        Arc::new(Message::assistant([ContentBlock::tool_use(
            id, name, input,
        )]))
    }

    fn tool_result(id: &str, text: impl Into<String>, failed: bool) -> Arc<Message> {
        Arc::new(Message::tool_result(id, text, failed))
    }

    #[test]
    fn activity_titles_survive_replay_without_replacing_commands_or_code() {
        let rows = HistoryCache::default().project_test(
            &[
                tool_call(
                    "a",
                    "bash",
                    json!({"command":"cargo test","activity_title":"运行单元测试"}),
                ),
                tool_result("a", "ok", false),
                tool_call(
                    "b",
                    "run_code",
                    json!({"code":"return 42","activity_title":"检查返回值"}),
                ),
                tool_result("b", "error", true),
            ],
            &[],
        );
        let [a, b] = rows.blocks.as_slice() else {
            panic!("missing tool rows")
        };
        assert_eq!(a.activity_title.as_deref(), Some("运行单元测试"));
        assert_eq!(a.kind, BlockKind::Tool("cargo test".into()));
        assert_eq!(b.activity_title.as_deref(), Some("检查返回值"));
        assert_eq!(b.detail.as_deref(), Some("return 42"));
        assert!(b.failed);
    }

    #[test]
    fn workspace_history_projection_keeps_only_the_summary_until_requested() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("history.assets/changes");
        std::fs::create_dir_all(&folder).unwrap();
        let source = Source::session(dir.path(), "history").unwrap();
        let summary = Arc::new(oven_app::TurnChanges {
            id: uuid::Uuid::now_v7().to_string(),
            files: 1,
            added: 1,
            ..Default::default()
        });
        let asset = folder.join(&summary.id);
        let write = |preview: &str| {
            let files = [oven_app::ChangedFile {
                undo_fingerprint: None,
                path: "file".into(),
                kind: oven_app::ChangeKind::Added,
                lines: Some((1, 0)),
                preview: Some(preview.into()),
            }];
            std::fs::write(&asset, serde_json::to_vec(&files).unwrap()).unwrap();
        };
        write(&"x".repeat(1 << 20));
        let entries = [crate::model::history_entry(Message::assistant_text("done"))];
        let changes = Arc::new([(0, summary)].into());
        let mut cache = HistoryCache::default();
        let history = cache.project(&entries, &Arc::default(), false, &changes, Some(&source));
        assert!(history.cache_bytes < 4096);
        let turn = history.blocks[0].workspace.as_ref().unwrap();
        assert_eq!(turn.manifest().unwrap()[0].path, "file");
        write("+loaded on demand");
        assert_eq!(turn.files()[0].diff(), "+loaded on demand");
        let other = Source::session(dir.path(), "other").unwrap();
        let switched = cache.project(&entries, &Arc::default(), false, &changes, Some(&other));
        assert!(
            switched.blocks[0]
                .workspace
                .as_ref()
                .unwrap()
                .manifest()
                .is_none()
        );
    }

    #[test]
    fn incremental_projection_keeps_message_indices_and_timestamps() {
        let mut cache = HistoryCache::default();
        let mut messages = vec![Arc::new(Message::user_text("start"))];
        cache.project_test(&messages, &[500]);
        messages.push(Arc::new(Message::assistant(vec![
            ContentBlock::text("part one"),
            ContentBlock::text("part two"),
        ])));
        let history = cache.project_test(&messages, &[500, 181_500]);
        assert_eq!(history.blocks.len(), 3);
        assert_eq!(history.blocks[0].timestamp_ms, Some(500));
        for row in &history.blocks[1..] {
            assert_eq!(row.message_index, Some(1));
            assert_eq!(row.timestamp_ms, Some(181_500));
        }
    }

    #[test]
    fn assistant_image_blocks_preserve_order_and_share_the_media_renderer() {
        let image = oven_app::images::from_rgba(1, 1, vec![255; 4]).unwrap();
        let message = Message::assistant(vec![
            ContentBlock::Image {
                source: ImageSource::Asset(image.clone()),
            },
            ContentBlock::text("说明"),
            ContentBlock::Image {
                source: ImageSource::Url {
                    url: "https://example.invalid/a.png".into(),
                },
            },
            ContentBlock::Image {
                source: ImageSource::Base64 {
                    media_type: "image/png".into(),
                    data: STANDARD.encode(image.read().unwrap()),
                },
            },
        ]);
        let history = HistoryCache::default().project_test(&[Arc::new(message)], &[]);
        let rows = &history.blocks;
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].body, format!("![](asset:{})", image.id));
        assert_eq!(rows[1].body, "说明");
        assert_eq!(rows[2].body, "![](<https://example.invalid/a.png>)");
        assert_eq!(rows[3].images[0].width, 1);
        assert!(
            rows.iter()
                .all(|r| r.kind == BlockKind::Assistant && r.message_index == Some(0))
        );
    }

    #[test]
    fn image_only_history_keeps_a_user_row_and_the_reader() {
        let image = oven_app::images::from_rgba(1, 1, vec![255; 4]).unwrap();
        let message = Message::user(vec![ContentBlock::Image {
            source: oven_llm::ImageSource::Asset(image.clone()),
        }]);
        let mut cache = HistoryCache::default();
        let history = cache.project_test(&[Arc::new(message)], &[]);
        assert_eq!(history.blocks.len(), 1);
        let row = &history.blocks[0];
        assert_eq!(row.kind, BlockKind::User);
        assert_eq!(row.images[0].read().unwrap(), image.read().unwrap());
        assert!(cache.project_test(&[], &[]).blocks.is_empty());
    }

    #[test]
    fn append_reuses_rows_and_replacement_or_rewind_rebuilds() {
        let mut cache = HistoryCache::default();
        let mut messages = vec![Arc::new(Message::user_text("first"))];
        let first = cache.project_test(&messages, &[]);
        assert!(Arc::ptr_eq(&first, &cache.project_test(&messages, &[])));
        messages.push(Arc::new(Message::assistant_text("second")));
        let next = cache.project_test(&messages, &[]);
        assert!(Arc::ptr_eq(&first.blocks[0], &next.blocks[0]));
        assert!(Arc::ptr_eq(&first.files, &next.files));
        assert_eq!(first.blocks.len(), 1);
        assert_eq!(next.blocks.len(), 2);
        messages[0] = Arc::new(Message::user_text("changed"));
        assert_eq!(cache.project_test(&messages, &[]).blocks[0].body, "changed");
        assert_eq!(cache.project_test(&messages[..1], &[]).blocks.len(), 1);
        assert!(cache.project_test(&[], &[]).blocks.is_empty());
    }

    #[test]
    fn declined_shell_command_is_not_presented_as_executed() {
        let mut cache = HistoryCache::default();
        let messages = [
            tool_call("check", "bash", json!({"command":"echo hello"})),
            tool_result(
                "check",
                "tool execution was not performed: the user declined permission",
                true,
            ),
        ];
        let history = cache.project_test(&messages, &[]);
        assert_eq!(history.blocks[0].kind, BlockKind::Tool("echo hello".into()));
        assert_eq!(
            history.blocks[0].tool_status,
            Some(crate::i18n::Key::TraceRejected)
        );
    }

    #[test]
    fn batch_results_restore_only_successful_edits() {
        for (name, failed) in [
            (oven_app::APPLY_EDITS, false),
            (oven_app::PTC_TOOL, false),
            (oven_app::PTC_TOOL, true),
            (oven_app::APPLY_EDITS, true),
        ] {
            let messages = [
                tool_call("batch",name,json!({"proposal":"edit_1","code":"return await applyEdits(p)"})),
                tool_result("batch", json!({"changes":[{"paths":["a.rs","b.rs"],"old_string":"before","new_string":"after"}]}).to_string(), failed)
            ];
            let history = HistoryCache::default().project_test(&messages, &[]);
            if failed {
                assert!(history.files.is_empty());
                continue;
            }
            assert_eq!(history.files.len(), 2);
            assert_eq!(history.files[1].path, "b.rs");
            if name == oven_app::PTC_TOOL {
                assert!(
                    history.blocks[0]
                        .detail
                        .as_deref()
                        .unwrap()
                        .contains("return await applyEdits(p)")
                );
            }
            assert!(
                history.blocks[0]
                    .detail
                    .as_deref()
                    .unwrap()
                    .contains("a.rs\n- before\n+ after")
            );
            assert!(
                matches!(history.blocks[0].outcome.as_deref(),Some(Outcome::Batch(items)) if items.len()==2)
            );
        }
    }

    #[test]
    fn result_in_next_batch_keeps_tool_label_and_diff() {
        let mut cache = HistoryCache::default();
        let call = ContentBlock::tool_use(
            "edit",
            "file_edit",
            json!({
                "path": "a.rs", "edit": [{"old_string":"a", "new_string":"b"}]
            }),
        );
        let mut messages = vec![Arc::new(Message::assistant([call]))];
        let before = cache.project_test(&messages, &[]);
        messages.push(tool_result("edit", "ok", false));
        let after = cache.project_test(&messages, &[]);
        assert!(matches!(&after.blocks[0].kind, BlockKind::Tool(label) if !label.is_empty()));
        assert!(before.files.is_empty());
        assert_eq!(after.files[0].path, "a.rs");
        assert_eq!(after.files[0].edits, 1);
        assert!(before.blocks[0].outcome.is_none());
        assert!(matches!(
            after.blocks[0].outcome.as_deref(),
            Some(Outcome::Edit {
                added: 1,
                removed: 1,
                undo: Some(_)
            })
        ));
    }

    #[test]
    fn git_queries_keep_tool_output_without_commit_cards() {
        for (command, output) in [
            ("git log --oneline", "cafef00 first\n1234567 second"),
            (
                "git show HEAD",
                "commit abc12345ef001122\nAuthor: Example\n\n    Update examples",
            ),
        ] {
            let messages = [
                tool_call("query", "bash", json!({"command":command})),
                tool_result("query", output, false),
            ];
            let history = HistoryCache::default().project_test(&messages, &[]);
            assert_eq!(history.blocks[0].body, output);
            assert!(history.blocks[0].outcome.is_none());
        }
    }

    #[test]
    fn execution_results_stay_attached_to_their_calls() {
        let mut cache = HistoryCache::default();
        let call =
            |id, command: &str| ContentBlock::tool_use(id, "bash", json!({"command":command}));
        let history = cache.project_test(
            &[
                Arc::new(Message::user_text("check")),
                Arc::new(Message::assistant(vec![
                    call("a", "git commit -m 'Fix title'"),
                    call("b", "cargo test"),
                ])),
                tool_result(
                    "b",
                    "test result: ok. 1 passed; 0 failed; 0 ignored;",
                    false,
                ),
                tool_result("a", "[main aabbccdd] Fix title", false),
                Arc::new(Message::assistant_text("[P1] src/lib.rs:10")),
            ],
            &[],
        );
        assert!(matches!(
            history.blocks[1].outcome.as_deref(),
            Some(Outcome::Commits(_))
        ));
        assert!(matches!(
            history.blocks[2].outcome.as_deref(),
            Some(Outcome::Tests { passed: 1, .. })
        ));
        assert!(matches!(
            history.blocks[3].outcome.as_deref(),
            Some(Outcome::Findings(_))
        ));
    }

    #[test]
    fn failed_write_keeps_reason_in_order_without_changing_diff() {
        let mut cache = HistoryCache::default();
        let mut messages = Vec::new();
        for (id, failed) in [("first", false), ("second", true), ("third", false)] {
            messages.push(tool_call(
                id,
                "file_write",
                json!({"path":"中文 文件","content":id}),
            ));
            messages.push(tool_result(id, "- denied\n+ retry", failed));
        }
        let history = cache.project_test(&messages, &[]);
        let file = &history.files[0];
        assert_eq!(
            (file.edits, file.failures, file.added, file.removed),
            (2, 1, 2, 0)
        );
        assert_eq!(file.diff(), "+ first\n+ third");
        assert_eq!(file.chunks[1].body.as_ref(), "- denied\n+ retry");
        assert!(file.chunks[1].failed);
        assert_eq!(file.chunks[2].attempt, 3);
    }

    #[test]
    fn answer_history_keeps_markdown_choices_free_text_and_skip() {
        let prompt = "输出是什么？\n\n```cpp\nint n = 7;\n```";
        for (output, kind, body) in [
            ("the user answered: 7", BlockKind::Reply, "7"),
            ("the user answered: 其他想法", BlockKind::Reply, "其他想法"),
            (
                "the user skipped the question without answering",
                BlockKind::Skipped,
                "",
            ),
        ] {
            let call = ContentBlock::tool_use(
                "q",
                "answer",
                json!({
                    "question":prompt,"options":[{"label":"7","description":"整数"}]
                }),
            );
            let mut cache = HistoryCache::default();
            let mut messages = vec![Arc::new(Message::assistant([call]))];
            let pending = cache.project_test(&messages, &[]);
            assert_eq!(pending.blocks[0].body, prompt);
            messages.push(tool_result("q", output, false));
            let history = cache.project_test(&messages, &[]);
            assert_eq!(history.blocks.len(), 2);
            assert!(matches!(&history.blocks[0].kind, BlockKind::Question(opts)
                if opts[0].description.as_deref() == Some("整数")));
            assert_eq!(history.blocks[1].kind, kind);
            assert_eq!(history.blocks[1].body, body);
        }
    }
}
