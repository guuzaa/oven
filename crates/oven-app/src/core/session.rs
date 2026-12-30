//! Conversation persistence as JSONL.
//!
//! Records live at `<data_dir>/oven/sessions/<id>.jsonl`. Images are stored
//! in a sibling `<id>.assets` directory under a content digest. The
//! file holds one JSON record per line — a `Message` or a `TokenUsage`
//! record, each with a Unix-millisecond timestamp — appended as the
//! conversation progresses so a crash never loses already-committed turns
//! beyond the last flushed line. A single `TokenUsage` line is written right
//! after the final assistant message of each user turn, so messages no
//! longer carry per-message usage.
//!
//! Reading is backward compatible: lines written by older versions — a bare
//! `Message` or the `{"message": ..., "usage": ...}` envelope — are accepted
//! with timestamp 0, and a non-zero envelope usage becomes a `TokenUsage`
//! record after its message.
//!
//! The session meta record names the format the file was written in. A file
//! that records a newer format than this build reads is refused rather than
//! half-understood.
//!
//! The meta also names the directory the session was started in, so a session
//! resumed somewhere else can say so. A file written before that was recorded
//! names none, and there is nothing to compare it against.

mod archive;
pub use archive::{ArchiveCursor, ArchivedPage};
mod branch;
mod catalog;
pub mod changes;
mod title;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
pub use title::rename;
pub(crate) use title::session_title;

use tokio::fs;
use tokio::io::AsyncWriteExt;

use oven_agent::CancellationToken;
use oven_errors::Report;
use oven_llm::Usage;
use oven_proto::{Record, SESSION_FORMAT_VERSION, SESSION_FORMAT_WITHOUT_VERSION, SessionMeta};
use thiserror::Error;

const SESSION_SPAN_NAME: &str = "session";
const SESSION_SPAN_ID_FIELD: &str = "id";

#[derive(Debug, Error)]
pub enum SessionError {
    #[error(transparent)]
    Attachment(#[from] Report),
    #[error("The session has no editable metadata.")]
    MissingMeta,
    #[error("The selected message is no longer available for branching.")]
    InvalidBranch,
    #[error("Cannot determine the project for session {path}. No sessions were deleted.", path = oven_host::display_path(.0))]
    UnknownProject(PathBuf),
    #[error("session images must use external attachment references")]
    InlineImage,
    #[error(
        "session {0} is already open for writing. Close it in the other window or terminal first."
    )]
    Busy(String),
    #[error("session is read-only. Reopen it after the other writer closes.")]
    ReadOnly,
    #[error("session io {path}: {1}", path = oven_host::display_path(.0))]
    Io(PathBuf, #[source] std::io::Error),
    #[error("session parse {path} line {1}: {2}", path = oven_host::display_path(.0))]
    Parse(PathBuf, usize, serde_json::Error),
    #[error("session id '{0}' contains path separators")]
    BadId(String),
    /// The version as the file writes it (possibly not a valid `u32`, e.g.
    /// `-1`), and the newest format this build reads.
    #[error(
        "session {path} is in format v{1}; this build reads v{first} to v{2}",
        path = oven_host::display_path(.0), first = SESSION_FORMAT_WITHOUT_VERSION
    )]
    UnsupportedFormat(PathBuf, String, u32),
}

/// Absolute, symlink-resolved form of a workspace root, falling back to the
/// raw path when canonicalization fails. Used as the key for both the session
/// meta record and the recent sessions table so they match.
#[inline]
pub fn canonical_root(root: &Path) -> String {
    root.canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// The short form of a session id: the last few characters, the way a
/// session is named in a log line.
pub use crate::platform::id::short_session_id;

pub(crate) fn session_span(id: Option<&str>) -> tracing::Span {
    match id {
        Some(id) => {
            tracing::info_span!(parent: None, SESSION_SPAN_NAME, id = %short_session_id(id))
        }
        None => tracing::Span::none(),
    }
}

pub(crate) fn current_or_session_span(id: Option<&str>) -> tracing::Span {
    let current = tracing::Span::current();
    if current
        .metadata()
        .is_some_and(|meta| meta.name() == SESSION_SPAN_NAME)
    {
        current
    } else {
        session_span(id)
    }
}

pub(crate) fn record_session_span(id: &str) {
    tracing::Span::current().record(
        SESSION_SPAN_ID_FIELD,
        tracing::field::display(short_session_id(id)),
    );
}

#[derive(Debug)]
struct WriterLock(File);

impl Drop for WriterLock {
    fn drop(&mut self) {
        // Closing our descriptor alone can leave the lock held by a child until exec.
        let _ = self.0.unlock();
    }
}

#[derive(Debug, Clone)]
pub struct Session {
    id: String,
    path: PathBuf,
    // Held across JSONL replacement and shared by all runtime clones.
    writer: Option<Arc<WriterLock>>,
}

impl Session {
    /// Resolve a session ID for a read-only metadata lookup, without creating
    /// the directory or taking a writer lock.
    pub fn file_path(dir: &Path, id: &str) -> Result<PathBuf, SessionError> {
        validate_id(id)?;
        Ok(dir.join(format!("{id}.jsonl")))
    }

    /// Open (or create) the session file for `id`. The file is created lazily
    /// on the first append.
    pub async fn open(dir: &Path, id: &str) -> Result<Self, SessionError> {
        let path = Self::file_path(dir, id)?;
        fs::create_dir_all(dir)
            .await
            .map_err(|e| SessionError::Io(dir.to_path_buf(), e))?;
        Ok(Self {
            writer: None,
            id: id.to_string(),
            path,
        })
    }

    // A separate, stable inode keeps the lock valid across rewinds. Never
    // unlink it on release, since a new owner may already hold the lock.
    pub(crate) async fn lock_writer(mut self) -> Result<Self, SessionError> {
        let path = self.path.with_extension("lock");
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .await
            .map_err(|e| SessionError::Io(path.clone(), e))?
            .into_std()
            .await;
        file.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => SessionError::Busy(self.id.clone()),
            std::fs::TryLockError::Error(e) => SessionError::Io(path, e),
        })?;
        self.writer = Some(Arc::new(WriterLock(file)));
        Ok(self)
    }

    pub async fn resolve(dir: &Path, id: Option<&str>) -> Result<Self, SessionError> {
        if let Some(id) = id {
            let candidate = Self::open(dir, id).await?;
            if fs::try_exists(candidate.path()).await.unwrap_or(false) {
                return Ok(candidate);
            }
        }

        let uuid = uuid::Uuid::now_v7().to_string();
        Self::open(dir, &uuid).await
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Only run on initial resume with a writer lock, after a successful
    /// full read. A rewind can still have a draft using the removed images
    /// until this writer closes.
    pub(crate) async fn collect_unused_images(&self, records: &[Record]) {
        if self.writer.is_none() || session_format_version(records) != 3 || records.is_empty() {
            return;
        }
        let dir = self.path.with_extension("assets");
        if !fs::symlink_metadata(&dir).await.is_ok_and(|m| m.is_dir()) {
            return;
        }
        changes::collect(&dir, records).await;
        let Ok(mut entries) = fs::read_dir(&dir).await else {
            return;
        };
        let mut keep = std::collections::HashSet::new();
        for record in records {
            if let Record::Message { message, .. } = record {
                keep.extend(message.image_refs().map(|image| image.id.as_str()));
            }
        }
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name();
            let Some((id, "png" | "jpg")) = name.to_str().and_then(|n| n.split_once('.')) else {
                continue;
            };
            if crate::images::valid_digest(id)
                && !keep.contains(id)
                && entry.file_type().await.is_ok_and(|t| t.is_file())
            {
                let _ = fs::remove_file(entry.path()).await;
            }
        }
    }

    /// Read all records (messages and token usage) from disk. Returns an
    /// empty Vec if the file does not yet exist. Accepts the current
    /// `Record` format, the legacy `{"message": ..., "usage": ...}` envelope
    /// (a non-zero usage becomes a `TokenUsage` record after its message),
    /// and legacy bare-`Message` lines (timestamp 0).
    ///
    /// A file that records a format newer than this build reads is refused:
    /// its records may mean something this build does not know. The refusal
    /// comes first: the file is refused when its meta is read, before the
    /// records behind it are read at all.
    pub async fn load_records(&self) -> Result<Vec<Record>, SessionError> {
        self.read_records(false).await
    }

    /// A live writer may still be appending the last JSONL record.
    pub(crate) async fn load_live_records(&self) -> Result<Vec<Record>, SessionError> {
        self.read_records(true).await
    }

    async fn read_records(&self, live: bool) -> Result<Vec<Record>, SessionError> {
        let session = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            session.read_until(live, |mut record| {
                if let Record::Message { message, .. } = &mut record {
                    crate::images::bind(&session.path, &mut message.content);
                }
                out.push(record);
                false
            })?;
            Ok(out)
        })
        .await
        .map_err(|e| SessionError::Io(self.path.clone(), e.into()))?
    }

    // Use the same version checks and legacy decoding for previews and resume.
    fn read_until(
        &self,
        live: bool,
        mut stop: impl FnMut(Record) -> bool,
    ) -> Result<(), SessionError> {
        let file = match std::fs::File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(SessionError::Io(self.path.clone(), e)),
        };
        let mut reader = BufReader::new(file);
        let mut line = Vec::new();
        let mut first = true;
        let mut line_no = 0usize;
        // Same rule as `session_format_version`: the first record names the
        // file's format.
        let mut version = SESSION_FORMAT_WITHOUT_VERSION;
        loop {
            line.clear();
            if reader
                .read_until(b'\n', &mut line)
                .map_err(|e| SessionError::Io(self.path.clone(), e))?
                == 0
            {
                break;
            }
            line_no += 1;
            let line = match std::str::from_utf8(&line) {
                Ok(line) => line,
                Err(e) if live && e.error_len().is_none() => break,
                Err(e) => {
                    return Err(SessionError::Io(
                        self.path.clone(),
                        std::io::Error::new(std::io::ErrorKind::InvalidData, e),
                    ));
                }
            };
            if line.trim().is_empty() {
                continue;
            }
            let parse_error = |e| SessionError::Parse(self.path.clone(), line_no, e);
            let value: serde_json::Value = match serde_json::from_str(line) {
                Err(e) if live && !line.ends_with('\n') && e.is_eof() => break,
                result => result.map_err(parse_error)?,
            };
            // Peek the version before deserializing, so an unknown format is
            // refused as such rather than as a parse error. Any meta can
            // refuse the file.
            let line_version = match meta_format_version(&value) {
                Some(Err(named)) => {
                    return Err(SessionError::UnsupportedFormat(
                        self.path.clone(),
                        named,
                        SESSION_FORMAT_VERSION,
                    ));
                }
                Some(Ok(named)) => {
                    // A later meta is read in its own format but does not
                    // change the file's.
                    if first {
                        version = named;
                    }
                    named
                }
                None => version,
            };
            for record in parse_value(value, line_version).map_err(parse_error)? {
                first = false;
                if stop(record) {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Append many records (messages and token usage) in one open/flush
    /// cycle.
    pub(crate) async fn append_records(&self, records: &[Record]) -> Result<(), SessionError> {
        if records.is_empty() {
            return Ok(());
        }
        validate_images(records)?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .await
            .map_err(|e| SessionError::Io(self.path.clone(), e))?;
        file.write_all(encode_records(records).as_bytes())
            .await
            .map_err(|e| SessionError::Io(self.path.clone(), e))?;
        file.flush()
            .await
            .map_err(|e| SessionError::Io(self.path.clone(), e))
    }

    /// Replace the entire session file with `records`. Used by rewind, which
    /// truncates the persisted conversation together with its usage.
    pub(crate) async fn overwrite(&self, records: &[Record]) -> Result<(), SessionError> {
        validate_images(records)?;
        let path = self.path.clone();
        let data = encode_records(records);
        tokio::task::spawn_blocking(move || {
            use std::io::Write;
            let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
            temp.write_all(data.as_bytes())?;
            temp.persist(path).map_err(|e| e.error)?;
            Ok::<_, std::io::Error>(())
        })
        .await
        .map_err(|e| SessionError::Io(self.path.clone(), e.into()))?
        .map_err(|e| SessionError::Io(self.path.clone(), e))
    }
}

struct SharedSession {
    session: Session,
    title: Option<String>,
    pending_title: Option<CancellationToken>,
    has_content: bool,
    /// The format the session file is in. A file keeps the format it was
    /// written in, so the records written into it are written in that format.
    format_version: u32,
}

#[derive(Clone)]
pub(crate) struct SessionStore {
    pub(crate) dir: PathBuf,
    pub(crate) root: String,
    shared: Arc<Mutex<SharedSession>>,
    writes: Arc<tokio::sync::Mutex<()>>,
}

impl SessionStore {
    pub(crate) fn new(
        session: Session,
        root: &Path,
        has_content: bool,
        format_version: u32,
    ) -> Self {
        let dir = session
            .path()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        Self {
            dir,
            root: canonical_root(root),
            writes: Default::default(),
            shared: Arc::new(Mutex::new(SharedSession {
                session,
                title: None,
                pending_title: None,
                has_content,
                format_version,
            })),
        }
    }

    pub(crate) fn current(&self) -> Session {
        self.shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .session
            .clone()
    }

    pub(crate) fn set_current(&self, session: Session) {
        let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        shared.cancel_title();
        shared.session = session;
        shared.title = None;
        shared.has_content = false;
        shared.format_version = SESSION_FORMAT_VERSION;
    }

    /// Appends records to the current session file, written in the format
    /// that file is in.
    pub(crate) async fn append_records(&self, records: Vec<Record>) -> Result<(), SessionError> {
        let _guard = self.writes.lock().await;
        let records = self.records_for_version(records);
        self.current().append_records(&records).await
    }

    /// Rewrites the current session file, written in the format that file is
    /// in.
    pub(crate) async fn overwrite(&self, records: Vec<Record>) -> Result<(), SessionError> {
        let _guard = self.writes.lock().await;
        let records = self.records_for_version(records);
        self.current().overwrite(&records).await
    }

    fn records_for_version(&self, mut records: Vec<Record>) -> Vec<Record> {
        // Rewind and compaction rebuild history from the agent's original header.
        if let Some(Record::SessionMeta(meta)) = records.first_mut() {
            meta.title = self.title();
        }
        let version = self.format_version();
        records
            .into_iter()
            .map(|record| record.into_version(version))
            .collect()
    }

    pub(crate) fn format_version(&self) -> u32 {
        self.shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .format_version
    }

    pub(crate) fn mark_content(&self, has_content: bool) {
        self.shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .has_content = has_content;
    }

    pub(crate) fn session_id(&self) -> Option<String> {
        let shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        shared.has_content.then(|| shared.session.id().to_string())
    }

    pub(crate) fn state(&self) -> oven_proto::SessionState {
        let shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        if !shared.has_content {
            return Default::default();
        }
        oven_proto::SessionState {
            archive: None,
            persisted: true,
            id: Some(shared.session.id().to_owned()),
            title: shared.title.clone(),
            read_only: false,
        }
    }

    /// The session file that is current, including one `/clear` just opened
    /// that has no messages yet.
    pub(crate) fn current_id(&self) -> String {
        self.current().id().to_string()
    }
}

/// A project-scoped preview. The remainder of the session is only validated on resume.
pub struct SessionSummary {
    pub root: PathBuf,
    pub id: String,
    pub title: Option<String>,
    pub first_user_text: String,
    pub modified: std::time::SystemTime,
}

/// Scan once for the requested projects without acquiring writer locks.
/// Files without project metadata or a user message have no preview.
pub async fn summaries(dir: &Path, roots: &[PathBuf]) -> Result<Vec<SessionSummary>, SessionError> {
    scan(dir, roots, false).await
}

async fn scan(
    dir: &Path,
    roots: &[PathBuf],
    for_deletion: bool,
) -> Result<Vec<SessionSummary>, SessionError> {
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    // Preview discovery reads only the first records of most files. Keep
    // traversal, decoding and metadata together on the blocking pool.
    let directory = dir.to_owned();
    let roots = roots.to_owned();
    tokio::task::spawn_blocking(move || scan_directory(&directory, &roots, for_deletion))
        .await
        .map_err(|e| SessionError::Io(dir.to_owned(), e.into()))?
}

type Preview = (PathBuf, Option<String>, String);

enum Projects<'a> {
    All,
    Selected(&'a [PathBuf]),
}

impl Projects<'_> {
    fn contains(&self, root: &Path) -> bool {
        match self {
            Self::All => true,
            Self::Selected(roots) => roots.iter().any(|candidate| candidate == root),
        }
    }
}

impl Session {
    fn preview(
        &self,
        roots: Projects<'_>,
        for_deletion: bool,
    ) -> Result<Option<Preview>, SessionError> {
        let mut root = None;
        let mut title = None;
        let mut text = None;
        let result = self.read_until(false, |record| match record {
            Record::SessionMeta(meta) => {
                title = meta.title;
                if let Some(archive) = meta.archive {
                    text = Some(if archive.first_prompt.is_empty() {
                        "[Image]".into()
                    } else {
                        archive.first_prompt
                    });
                }
                // Legacy metadata can carry only the original project root.
                root = meta
                    .working_dir
                    .or_else(|| for_deletion.then_some(meta.root))
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from);
                for_deletion
                    || text.is_some()
                    || root.as_ref().is_none_or(|path| !roots.contains(path))
            }
            Record::Message { message, .. } if message.role == oven_llm::Role::User => {
                let caption = message.text();
                text = Some(
                    if caption.is_empty()
                        && message
                            .content
                            .iter()
                            .any(|b| matches!(b, oven_llm::ContentBlock::Image { .. }))
                    {
                        "[Image]".into()
                    } else {
                        caption
                    },
                );
                true
            }
            _ => root.is_none(),
        });
        if let Err(error) = result {
            if for_deletion {
                return Err(error);
            }
            if matches!(error, SessionError::Io(..)) {
                return Err(error);
            }
            return Ok(None);
        }
        if for_deletion {
            if root.is_none() {
                return Err(SessionError::UnknownProject(self.path.clone()));
            }
            text = Some(String::new());
        }
        Ok(root
            .filter(|path| roots.contains(path))
            .zip(text)
            .map(|(root, text)| (root, title, text)))
    }
}

fn scan_directory(
    dir: &Path,
    roots: &[PathBuf],
    for_deletion: bool,
) -> Result<Vec<SessionSummary>, SessionError> {
    if !for_deletion && dir.is_dir() {
        match catalog::summaries(dir, roots) {
            Ok(rows) => return Ok(rows),
            Err(error) => tracing::warn!(%error,"reading session previews without the index"),
        }
    }
    scan_files(dir, roots, for_deletion)
}
fn scan_files(
    dir: &Path,
    roots: &[PathBuf],
    for_deletion: bool,
) -> Result<Vec<SessionSummary>, SessionError> {
    let mut summaries = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(summaries),
        Err(e) => return Err(SessionError::Io(dir.to_owned(), e)),
    };
    for entry in entries {
        let entry = entry.map_err(|e| SessionError::Io(dir.to_owned(), e))?;
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "jsonl") {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_file() => {}
            Err(e) if for_deletion => return Err(SessionError::Io(path, e)),
            _ => continue,
        }
        let Some(id) = path
            .file_stem()
            .and_then(|name| name.to_str())
            .filter(|id| validate_id(id).is_ok())
        else {
            if for_deletion {
                return Err(SessionError::UnknownProject(path));
            }
            continue;
        };
        let session = Session {
            id: id.to_owned(),
            path,
            writer: None,
        };
        let preview = session.preview(Projects::Selected(roots), for_deletion);
        if !for_deletion && preview.is_err() {
            continue;
        }
        if let Some((root, title, first_user_text)) = preview? {
            let modified = if for_deletion {
                std::time::SystemTime::UNIX_EPOCH
            } else {
                entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
            };
            summaries.push(SessionSummary {
                root,
                id: session.id,
                title,
                first_user_text,
                modified,
            });
        }
    }
    Ok(summaries)
}

async fn recent_job<T: Send + 'static>(
    dir: &Path,
    work: impl FnOnce(&Path) -> oven_store::Result<T> + Send + 'static,
) -> Result<T, SessionError> {
    let directory = dir.to_owned();
    oven_store::blocking(move || work(&directory))
        .await
        .map_err(|error| match error {
            oven_store::Error::Legacy(path, e) => SessionError::Parse(path, 1, e),
            oven_store::Error::File(path, e) => SessionError::Io(path, e),
            other => SessionError::Io(
                oven_store::state_path(oven_store::store_root(dir, "sessions")),
                std::io::Error::other(other),
            ),
        })
}

pub async fn load_recent(dir: &Path) -> Result<BTreeMap<String, String>, SessionError> {
    recent_job(dir, oven_store::sessions::all).await
}

/// Delete a saved conversation only after obtaining the same writer lock as resume.
/// The lock file itself must survive so all writers continue using the same inode.
pub async fn delete(dir: &Path, id: &str) -> Result<(), SessionError> {
    delete_locked(dir, lock_for_update(dir, id).await?).await
}

async fn lock_for_update(dir: &Path, id: &str) -> Result<Session, SessionError> {
    let candidate = Session::open(dir, id).await?;
    // Rename and delete may race the previous writer releasing its lock
    // after a chat is hidden. A continuing owner must still return Busy.
    let mut writer = candidate.clone().lock_writer().await;
    for delay in [10, 30, 60] {
        if !matches!(writer, Err(SessionError::Busy(_))) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        writer = candidate.clone().lock_writer().await;
    }
    writer
}

/// Check session ownership while the desktop still holds its open chats and drafts.
/// Deletion scans again after the writers have closed.
pub async fn check_project_deletion(dir: &Path, root: &Path) -> Result<(), SessionError> {
    project_sessions(dir, root).await.map(drop)
}

async fn project_sessions(dir: &Path, root: &Path) -> Result<Vec<SessionSummary>, SessionError> {
    scan(dir, &[PathBuf::from(canonical_root(root))], true).await
}

/// Acquire all project writers before removing anything. A session in use by
/// another client must leave the rest of the project intact.
pub async fn delete_project(dir: &Path, root: &Path) -> Result<Vec<String>, SessionError> {
    lock_project_for_deletion(dir, root).await?.delete().await
}

/// Keep all writer locks while Desktop verifies and pauses the workspace's tasks.
pub struct ProjectDeletion<'a> {
    dir: &'a Path,
    locked: Vec<Session>,
}

pub async fn lock_project_for_deletion<'a>(
    dir: &'a Path,
    root: &Path,
) -> Result<ProjectDeletion<'a>, SessionError> {
    let entries = project_sessions(dir, root).await?;
    let mut locked = Vec::new();
    for entry in entries {
        locked.push(lock_for_update(dir, &entry.id).await?);
    }
    Ok(ProjectDeletion { dir, locked })
}

impl ProjectDeletion<'_> {
    pub async fn delete(self) -> Result<Vec<String>, SessionError> {
        let mut removed = Vec::new();
        for session in self.locked {
            removed.push(session.id.clone());
            delete_locked(self.dir, session).await?;
        }
        Ok(removed)
    }
}

async fn delete_locked(dir: &Path, session: Session) -> Result<(), SessionError> {
    let id = session.id.as_str();
    let path = session.path.clone();
    let key = id.to_owned();
    let lock = session.writer.clone();
    let removed = recent_job(dir, move |dir| {
        let _lock = lock;
        oven_store::sessions::remove(dir, &key, || match std::fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(oven_store::Error::File(path, e)),
        })
    })
    .await?;
    if !removed {
        return Ok(());
    }
    let history = crate::dirs::traces_for_sessions(dir).join(format!("{id}.jsonl"));
    if let Err(e) = fs::remove_file(&history).await
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(SessionError::Io(history, e));
    }
    let dir = session.path().with_extension("assets");
    match fs::remove_dir_all(&dir).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(SessionError::Io(dir, e)),
        _ => Ok(()),
    }
}

pub async fn record_recent(dir: &Path, root: &Path, session_id: &str) -> Result<(), SessionError> {
    let root = canonical_root(root);
    let id = session_id.to_owned();
    recent_job(dir, move |dir| {
        oven_store::sessions::record(dir, &root, &id)
    })
    .await
}

pub async fn recent_session_id(dir: &Path, root: &Path) -> Result<Option<String>, SessionError> {
    let root = canonical_root(root);
    recent_job(dir, move |dir| oven_store::sessions::latest(dir, &root)).await
}

/// Parse one JSONL line into records.
///
/// Keep in sync with `oven_proto::Record` variants. Unknown tags are skipped
/// so a newer session file still loads on this version.
const KNOWN_RECORD_TYPES: &[&str] = &[
    "message",
    "token_usage",
    "thinking",
    "turn_changes",
    "session_meta",
    "todo_list",
];

/// `version` is the format the line was written in.
///
/// 1. Invalid JSON → Err.
/// 2. `type` tag → [`upgrade_line`], then known tag → `Record` (malformed =
///    Err), unknown tag → skip.
/// 3. No `type`: legacy envelope or bare `Message`, read as format 1.
#[cfg(test)]
fn parse_line(line: &str, version: u32) -> Result<Vec<Record>, serde_json::Error> {
    parse_value(serde_json::from_str(line)?, version)
}

/// [`parse_line`] for a line already read as JSON.
fn parse_value(value: serde_json::Value, version: u32) -> Result<Vec<Record>, serde_json::Error> {
    if value.get("type").is_some_and(serde_json::Value::is_string) {
        return Ok(read_typed(value, version)?.into_iter().collect());
    }
    // Untyped lines predate records: rewrite them as format 1 lines so they
    // go through the same upgrade steps.
    let mut out = Vec::new();
    for typed in legacy_as_typed(value)? {
        out.extend(read_typed(typed, SESSION_FORMAT_WITHOUT_VERSION)?);
    }
    // The envelope always carried a usage; a zero one is not a record.
    out.retain(
        |record| !matches!(record, Record::TokenUsage { usage, .. } if *usage == Usage::default()),
    );
    Ok(out)
}

/// A typed line written in `version` as its record; `None` for an unknown
/// type.
fn read_typed(value: serde_json::Value, version: u32) -> Result<Option<Record>, serde_json::Error> {
    // Upgrade before checking the tag: a step may rename it.
    let value = upgrade_line(value, version);
    match value.get("type").and_then(|t| t.as_str()) {
        Some(tag) if KNOWN_RECORD_TYPES.contains(&tag) => serde_json::from_value(value).map(Some),
        _ => Ok(None),
    }
}

/// An untyped legacy line as format 1 lines with timestamp 0.
///
/// The `{"message": ..., "usage": ...}` envelope becomes a message line and,
/// if it has a usage, a usage line; anything else is a bare `Message`.
fn legacy_as_typed(value: serde_json::Value) -> Result<Vec<serde_json::Value>, serde_json::Error> {
    match value {
        serde_json::Value::Object(mut fields) if fields.contains_key("message") => {
            let message = fields.remove("message").unwrap_or_default();
            let mut out = vec![tagged("message", message)?];
            if let Some(usage) = fields.remove("usage") {
                out.push(tagged("token_usage", usage)?);
            }
            Ok(out)
        }
        other => Ok(vec![tagged("message", other)?]),
    }
}

/// The body of a legacy line as a typed line: tagged `tag`, timestamp 0.
fn tagged(tag: &str, body: serde_json::Value) -> Result<serde_json::Value, serde_json::Error> {
    let serde_json::Value::Object(mut fields) = body else {
        return Err(serde::de::Error::custom(format!(
            "a legacy {tag} line must be an object"
        )));
    };
    fields.insert("type".into(), tag.into());
    fields.insert("timestamp".into(), 0.into());
    Ok(serde_json::Value::Object(fields))
}

/// Runs [`upgrade_step`] for each version from `version` up to
/// [`SESSION_FORMAT_VERSION`]. `version` is always readable: other files are
/// refused before parsing.
fn upgrade_line(mut value: serde_json::Value, version: u32) -> serde_json::Value {
    debug_assert!(SessionMeta::format_is_readable_by_this_build(version));
    for from in version..SESSION_FORMAT_VERSION {
        value = upgrade_step(value, from);
    }
    value
}

/// Turns a line in `from` into one in `from + 1`. A format that changes a
/// record's shape adds its step here.
fn upgrade_step(value: serde_json::Value, from: u32) -> serde_json::Value {
    match from {
        // 2 only added an optional field.
        1 | 2 => value, // v3 adds an image source, existing records are unchanged.
        // Never asked for: `upgrade_line` stops at this build's format.
        _ => value,
    }
}

/// The format a session meta line names, read from the raw JSON: `Ok` if
/// readable, `Err` with the version as written otherwise.
///
/// A missing field means format 1. Any integer, including a negative or
/// oversized one, counts as a version. A non-integer returns `None` and is
/// left to deserialization to reject.
fn meta_format_version(value: &serde_json::Value) -> Option<Result<u32, String>> {
    if value.get("type").and_then(|t| t.as_str()) != Some("session_meta") {
        return None;
    }
    let Some(named) = value.get("format_version") else {
        return Some(Ok(SESSION_FORMAT_WITHOUT_VERSION));
    };
    let serde_json::Value::Number(number) = named else {
        return None;
    };
    if number.as_u64().is_none() && number.as_i64().is_none() {
        return None;
    }
    let readable = number
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| SessionMeta::format_is_readable_by_this_build(n));
    Some(readable.ok_or_else(|| number.to_string()))
}

/// The session's meta: the first record of a file that has one.
fn session_meta(records: &[Record]) -> Option<&SessionMeta> {
    match records.first() {
        Some(Record::SessionMeta(meta)) => Some(meta),
        _ => None,
    }
}

/// The format a session file is in.
///
/// The first record's meta names it (the same rule `Session::load_records`
/// uses). No leading meta means format 1; an empty file is in this build's
/// format.
pub(crate) fn session_format_version(records: &[Record]) -> u32 {
    match session_meta(records) {
        Some(meta) => meta.format_version,
        None if records.is_empty() => SESSION_FORMAT_VERSION,
        None => SESSION_FORMAT_WITHOUT_VERSION,
    }
}

/// The directory a session was started in, if it recorded one.
///
/// A file written before the session recorded its working directory records
/// none: there is nothing to compare it against, so it is ignored.
pub(crate) fn session_working_dir(records: &[Record]) -> Option<&str> {
    session_meta(records)?.working_dir.as_deref()
}

/// What a session says when it is resumed in another directory.
///
/// The paths a conversation names mean something else in another directory,
/// so the user is told which one the session was started in.
pub(crate) fn working_dir_notice(records: &[Record], current: &Path) -> Option<String> {
    let recorded = session_working_dir(records)?;
    let current = canonical_root(current);
    (recorded != current).then(|| {
        format!(
            "session was started in {}, resumed in {}",
            oven_host::display_path(recorded),
            oven_host::display_path(current)
        )
    })
}

fn validate_images(records: &[Record]) -> Result<(), SessionError> {
    use oven_llm::{ContentBlock, ImageSource};
    fn valid(blocks: &[ContentBlock]) -> bool {
        blocks.iter().all(|b| match b {
            ContentBlock::Image { source } => matches!(source, ImageSource::Asset(_)),
            ContentBlock::ToolResult { content, .. } => valid(content),
            _ => true,
        })
    }
    for record in records {
        if let Record::Message { message, .. } = record
            && !valid(&message.content)
        {
            return Err(SessionError::InlineImage);
        }
    }
    Ok(())
}

fn encode_records(records: &[Record]) -> String {
    let mut out = String::new();
    for record in records {
        let line = serde_json::to_string(record).expect("record serialization cannot fail");
        out.push_str(&line);
        out.push('\n');
    }
    out
}

fn validate_id(id: &str) -> Result<(), SessionError> {
    if !crate::platform::id::is_safe_id(id) {
        return Err(SessionError::BadId(id.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_llm::{ContentBlock, Message};
    use oven_proto::{SESSION_FORMAT_WITHOUT_VERSION, SessionMeta};

    #[tokio::test]
    async fn delete_requires_writer_and_only_removes_matching_session() {
        let tmp = tmp();
        let dir = tmp.path();
        let first = Session::open(dir, "first")
            .await
            .unwrap()
            .lock_writer()
            .await
            .unwrap();
        let second = Session::open(dir, "second").await.unwrap();
        fs::write(first.path(), b"one").await.unwrap();
        fs::write(second.path(), b"two").await.unwrap();
        let root = dir.join("root");
        let other = dir.join("other");
        record_recent(dir, &root, "first").await.unwrap();
        record_recent(dir, &other, "second").await.unwrap();
        assert!(matches!(
            delete(dir, "first").await,
            Err(SessionError::Busy(_))
        ));
        assert_eq!(
            recent_session_id(dir, &root).await.unwrap().as_deref(),
            Some("first")
        );
        assert!(first.path().is_file());
        drop(first);
        delete(dir, "first").await.unwrap();
        assert!(!dir.join("first.jsonl").exists());
        assert_eq!(recent_session_id(dir, &root).await.unwrap(), None);
        assert_eq!(
            recent_session_id(dir, &other).await.unwrap().as_deref(),
            Some("second")
        );
        assert_eq!(fs::read(second.path()).await.unwrap(), b"two");
        delete(dir, "first").await.unwrap();
    }

    #[tokio::test]
    async fn failed_delete_keeps_recent_session() {
        let tmp = tmp();
        let dir = tmp.path();
        fs::create_dir(dir.join("blocked.jsonl")).await.unwrap();
        record_recent(dir, dir, "blocked").await.unwrap();
        assert!(delete(dir, "blocked").await.is_err());
        assert_eq!(
            recent_session_id(dir, dir).await.unwrap().as_deref(),
            Some("blocked")
        );
    }

    #[tokio::test]
    async fn only_one_session_writer_until_last_clone_drops() {
        let dir = tmp();
        let session = Session::open(dir.path(), "shared").await.unwrap();
        let writer = session.clone().lock_writer().await.unwrap();
        let other = writer.clone();
        // A child between fork and exec still holds a duplicate descriptor.
        #[cfg(unix)]
        let _inherited = writer.writer.as_ref().unwrap().0.try_clone().unwrap();
        drop(writer);
        assert!(matches!(
            session.clone().lock_writer().await,
            Err(SessionError::Busy(_))
        ));
        assert!(session.load_records().await.unwrap().is_empty());
        drop(other);
        session.lock_writer().await.unwrap();
    }

    fn tmp() -> tempdir::TempDir {
        tempdir::TempDir::new("oven-session").unwrap()
    }

    #[test]
    fn current_or_session_span_reuses_open_session_span() {
        let _guard =
            tracing::subscriber::set_default(tracing_subscriber::fmt().with_test_writer().finish());
        let outer = session_span(Some("0193c2a1-b4d5-7e8f-9a0b-1c2d3e4f5678"));
        let inner = outer.in_scope(|| current_or_session_span(Some("other-id")));
        assert_eq!(outer.id(), inner.id());
    }

    fn message_record(timestamp: u64, message: Message) -> Record {
        Record::Message {
            timestamp,
            message,
            model: None,
        }
    }

    fn usage_record(timestamp: u64, usage: Usage) -> Record {
        Record::TokenUsage {
            timestamp,
            usage,
            breakdown: None,
        }
    }

    #[tokio::test]
    async fn load_missing_returns_empty() {
        let tmp = tmp();
        let session = Session::open(tmp.path(), "missing").await.unwrap();
        assert!(session.load_records().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn overwrite_truncates() {
        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        session
            .append_records(&[
                message_record(1, Message::user_text("a")),
                message_record(2, Message::user_text("b")),
                message_record(3, Message::user_text("c")),
            ])
            .await
            .unwrap();
        session
            .overwrite(&[message_record(1, Message::user_text("only"))])
            .await
            .unwrap();
        assert_eq!(session.load_records().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn records_roundtrip_preserves_usage_and_timestamps() {
        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        let usage = Usage {
            input_tokens: 123,
            output_tokens: 45,
            cache_read_tokens: Some(6),
            reasoning_tokens: 7,
        };
        session
            .append_records(&[
                message_record(11, Message::user_text("hello")),
                message_record(22, Message::assistant(vec![ContentBlock::text("hi")])),
                usage_record(22, usage),
            ])
            .await
            .unwrap();

        let loaded = session.load_records().await.unwrap();
        assert_eq!(loaded.len(), 3);
        match (&loaded[0], &loaded[1], &loaded[2]) {
            (
                Record::Message {
                    timestamp: t1,
                    model: None,
                    message,
                },
                Record::Message {
                    timestamp: t2,
                    model: None,
                    message: assistant,
                },
                Record::TokenUsage {
                    timestamp: t3,
                    usage: u,
                    breakdown: None,
                },
            ) => {
                assert_eq!(*t1, 11);
                assert_eq!(message.role, oven_llm::Role::User);
                assert_eq!(*t2, 22);
                assert_eq!(assistant.role, oven_llm::Role::Assistant);
                assert_eq!(*t3, 22);
                assert_eq!(*u, usage);
            }
            _ => panic!("unexpected record kinds"),
        }
    }

    #[tokio::test]
    async fn load_accepts_legacy_bare_message_lines() {
        use std::io::Write;

        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        let mut file = std::fs::File::create(session.path()).unwrap();
        writeln!(
            file,
            "{}",
            serde_json::to_string(&Message::user_text("old")).unwrap()
        )
        .unwrap();
        file.flush().unwrap();

        let loaded = session.load_records().await.unwrap();
        assert_eq!(loaded.len(), 1);
        assert!(
            matches!(&loaded[0], Record::Message { timestamp: 0, message, model: None } if message.role == oven_llm::Role::User)
        );
    }

    #[tokio::test]
    async fn load_accepts_legacy_envelope_lines() {
        use std::io::Write;

        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        let mut file = std::fs::File::create(session.path()).unwrap();
        // Non-zero usage: expands into a message plus a token-usage record.
        writeln!(
            file,
            r#"{{"message":{},"usage":{{"input_tokens":12,"output_tokens":3}}}}"#,
            serde_json::to_string(&Message::assistant(vec![ContentBlock::text("hi")])).unwrap()
        )
        .unwrap();
        // Zero usage: just the message.
        writeln!(
            file,
            r#"{{"message":{},"usage":{{"input_tokens":0,"output_tokens":0}}}}"#,
            serde_json::to_string(&Message::user_text("plain")).unwrap()
        )
        .unwrap();
        file.flush().unwrap();

        let loaded = session.load_records().await.unwrap();
        assert_eq!(loaded.len(), 3);
        match (&loaded[0], &loaded[1]) {
            (
                Record::Message {
                    timestamp: 0,
                    model: None,
                    message,
                },
                Record::TokenUsage {
                    timestamp: 0,
                    usage,
                    breakdown: None,
                },
            ) => {
                assert_eq!(message.role, oven_llm::Role::Assistant);
                assert_eq!(usage.input_tokens, 12);
                assert_eq!(usage.output_tokens, 3);
            }
            _ => panic!("expected envelope expansion"),
        }
        assert!(
            matches!(&loaded[2], Record::Message { timestamp: 0, message, model: None } if message.role == oven_llm::Role::User)
        );
    }

    #[test]
    fn session_path_lookup_validates_ids_without_creating_storage() {
        let tmp = tmp();
        let dir = tmp.path().join("missing");
        assert_eq!(
            Session::file_path(&dir, "chat").unwrap(),
            dir.join("chat.jsonl")
        );
        assert!(Session::file_path(&dir, "../escape").is_err());
        assert!(!dir.exists());
    }

    #[tokio::test]
    async fn bad_id_rejected() {
        let tmp = tmp();
        assert!(Session::open(tmp.path(), "../escape").await.is_err());
        assert!(Session::open(tmp.path(), "a/b").await.is_err());
        assert!(Session::open(tmp.path(), "").await.is_err());
    }

    #[tokio::test]
    async fn project_deletion_checks_all_headers_before_removing_anything() {
        let tmp = tmp();
        let dir = tmp.path();
        let root = canonical_root(dir);
        let session = Session::open(dir, "valid").await.unwrap();
        session
            .overwrite(&[
                Record::SessionMeta(SessionMeta {
                    archive: None,
                    title: None,
                    root: root.clone(),
                    working_dir: Some(root.clone()),
                    created_at: 1,
                    format_version: SESSION_FORMAT_VERSION,
                }),
                Record::Message {
                    timestamp: 1,
                    model: None,
                    message: Message::user_text("hello"),
                },
            ])
            .await
            .unwrap();
        let assets = session.path().with_extension("assets");
        fs::create_dir(&assets).await.unwrap();
        record_recent(dir, dir, "valid").await.unwrap();
        let other = dir.join("other.jsonl");
        for data in [
            "invalid json",
            r#"{"type":"session_meta","format_version":9999}"#,
            r#"{"type":"session_meta","root":42}"#,
            "",
        ] {
            fs::write(&other, data).await.unwrap();
            assert!(check_project_deletion(dir, dir).await.is_err());
            let error = delete_project(dir, dir).await.unwrap_err();
            assert!(error.to_string().contains("other.jsonl"), "{error}");
            assert!(session.path().exists() && assets.exists());
            assert_eq!(
                recent_session_id(dir, dir).await.unwrap().as_deref(),
                Some("valid")
            );
            assert_eq!(
                summaries(dir, &[PathBuf::from(&root)]).await.unwrap().len(),
                1
            );
        }
        let legacy = Record::SessionMeta(SessionMeta {
            archive: None,
            title: None,
            root,
            working_dir: None,
            created_at: 1,
            format_version: SESSION_FORMAT_WITHOUT_VERSION,
        });
        fs::write(&other, serde_json::to_vec(&legacy).unwrap())
            .await
            .unwrap();
        let mut removed = delete_project(dir, dir).await.unwrap();
        removed.sort();
        assert_eq!(removed, ["other", "valid"]);
        assert!(!session.path().exists() && !assets.exists());
    }

    #[tokio::test]
    async fn summaries_decode_legacy_messages_and_stop_after_first_user() {
        let tmp = tmp();
        let session = Session::open(tmp.path(), "preview").await.unwrap();
        let meta = Record::SessionMeta(SessionMeta {
            archive: None,
            title: None,
            root: "/ws".into(),
            created_at: 1,
            format_version: SESSION_FORMAT_WITHOUT_VERSION,
            working_dir: Some("/ws".into()),
        });
        let user = Message::user_text("你好");
        let data = format!(
            "{}\n{}\ninvalid tail\n",
            serde_json::to_string(&meta).unwrap(),
            serde_json::to_string(&user).unwrap()
        );
        fs::write(session.path(), data).await.unwrap();
        let summaries_here = summaries(tmp.path(), &[PathBuf::from("/ws")])
            .await
            .unwrap();
        assert_eq!(summaries_here.len(), 1);
        assert_eq!(summaries_here[0].first_user_text, "你好");
        assert_eq!(summaries_here[0].id, "preview");
        assert!(
            summaries(tmp.path(), &[PathBuf::from("/other")])
                .await
                .unwrap()
                .is_empty()
        );
        assert!(session.load_records().await.is_err());
    }

    #[tokio::test]
    async fn session_meta_record_roundtrips() {
        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        let meta = SessionMeta {
            archive: None,
            title: None,
            root: "/ws".into(),
            created_at: 123,
            format_version: SESSION_FORMAT_VERSION,
            working_dir: Some("/ws".into()),
        };
        session
            .append_records(&[
                Record::SessionMeta(meta.clone()),
                message_record(1, Message::user_text("hello")),
            ])
            .await
            .unwrap();

        let loaded = session.load_records().await.unwrap();
        assert!(
            matches!(&loaded[0], Record::SessionMeta(m) if m == &meta),
            "meta must parse from the first line"
        );
    }

    #[tokio::test]
    async fn a_file_without_a_format_version_reads_as_the_format_that_introduced_it() {
        use std::io::Write;

        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        let mut file = std::fs::File::create(session.path()).unwrap();
        writeln!(
            file,
            r#"{{"type":"session_meta","root":"/ws","created_at":1}}"#
        )
        .unwrap();
        file.flush().unwrap();

        let loaded = session.load_records().await.unwrap();
        assert!(
            matches!(&loaded[0], Record::SessionMeta(meta) if meta.format_version == SESSION_FORMAT_WITHOUT_VERSION),
            "a file without a version is in the format that introduced it"
        );
    }

    #[tokio::test]
    async fn newer_format_is_refused_even_before_an_unreadable_record() {
        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        let meta = r#"{"type":"session_meta","root":"/ws","created_at":1,"format_version":99}"#;
        for tail in ["", r#"{"type":"todo_list","items":[]}"#] {
            std::fs::write(session.path(), format!("{meta}\n{tail}\n")).unwrap();
            let error = session.load_records().await.unwrap_err();
            assert!(refused_as(&error, "99"), "tail {tail:?}: {error}");
        }
    }

    #[tokio::test]
    async fn a_file_in_a_format_below_the_first_is_refused() {
        use std::io::Write;

        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        let mut file = std::fs::File::create(session.path()).unwrap();
        writeln!(
            file,
            r#"{{"type":"session_meta","root":"/ws","created_at":1,"format_version":0}}"#
        )
        .unwrap();
        writeln!(
            file,
            r#"{{"type":"thinking","timestamp":1,"duration_ms":2}}"#
        )
        .unwrap();
        file.flush().unwrap();

        let error = session.load_records().await.unwrap_err();
        assert!(
            refused_as(&error, "0"),
            "no oven wrote format 0, so a file that names it is refused: {error}"
        );
    }

    #[tokio::test]
    async fn a_newer_meta_in_a_shape_this_build_does_not_know_is_refused_as_a_format() {
        use std::io::Write;

        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        let mut file = std::fs::File::create(session.path()).unwrap();
        // No `root`: this build could not deserialize it.
        writeln!(
            file,
            r#"{{"type":"session_meta","workspace":"/ws","created_at":1,"format_version":99}}"#
        )
        .unwrap();
        file.flush().unwrap();

        let error = session.load_records().await.unwrap_err();
        assert!(
            refused_as(&error, "99"),
            "the version is read before the meta is: {error}"
        );
    }

    #[test]
    fn a_line_reads_the_same_in_every_format_this_build_reads() {
        let line = r#"{"type":"thinking","timestamp":1,"duration_ms":2}"#;
        let expected =
            serde_json::to_value(parse_line(line, SESSION_FORMAT_VERSION).unwrap()).unwrap();
        for version in SESSION_FORMAT_WITHOUT_VERSION..SESSION_FORMAT_VERSION {
            let read = serde_json::to_value(parse_line(line, version).unwrap()).unwrap();
            assert_eq!(read, expected, "v{version}");
        }
    }

    fn refused_as(error: &SessionError, version: &str) -> bool {
        matches!(error, SessionError::UnsupportedFormat(_, named, _) if named == version)
    }

    async fn session_with_lines(tmp: &tempdir::TempDir, lines: &[&str]) -> Session {
        let session = Session::open(tmp.path(), "s").await.unwrap();
        std::fs::write(session.path(), lines.join("\n") + "\n").unwrap();
        session
    }

    #[tokio::test]
    async fn a_file_in_a_negative_format_is_refused_as_that_format() {
        let tmp = tmp();
        let session = session_with_lines(
            &tmp,
            &[r#"{"type":"session_meta","root":"/ws","created_at":1,"format_version":-1}"#],
        )
        .await;

        let error = session.load_records().await.unwrap_err();
        assert!(refused_as(&error, "-1"), "{error}");
    }

    #[tokio::test]
    async fn a_meta_further_down_that_names_a_newer_format_refuses_the_file() {
        let tmp = tmp();
        let session = session_with_lines(
            &tmp,
            &[
                r#"{"type":"session_meta","root":"/ws","created_at":1,"format_version":2}"#,
                r#"{"type":"thinking","timestamp":1,"duration_ms":2}"#,
                r#"{"type":"session_meta","root":"/ws","created_at":1,"format_version":99}"#,
            ],
        )
        .await;

        let error = session.load_records().await.unwrap_err();
        assert!(refused_as(&error, "99"), "{error}");
    }

    #[tokio::test]
    async fn a_meta_behind_a_skipped_line_names_the_files_format() {
        let tmp = tmp();
        let session = session_with_lines(
            &tmp,
            &[
                r#"{"type":"from_a_newer_oven"}"#,
                r#"{"type":"session_meta","root":"/ws","created_at":1,"format_version":2}"#,
            ],
        )
        .await;

        // The skipped line yields no record, so the meta is first.
        let loaded = session.load_records().await.unwrap();
        assert_eq!(session_format_version(&loaded), 2);
    }

    #[test]
    fn a_legacy_line_reads_as_the_typed_lines_of_format_1() {
        let message = r#"{"role":"user","content":[{"type":"text","text":"hi"}]}"#;
        let usage = r#"{"input_tokens":3,"output_tokens":4}"#;

        let legacy = parse_line(
            &format!(r#"{{"message":{message},"usage":{usage}}}"#),
            SESSION_FORMAT_VERSION,
        )
        .unwrap();
        let mut typed = parse_line(
            &message.replacen('{', r#"{"type":"message","timestamp":0,"#, 1),
            SESSION_FORMAT_WITHOUT_VERSION,
        )
        .unwrap();
        typed.extend(
            parse_line(
                &usage.replacen('{', r#"{"type":"token_usage","timestamp":0,"#, 1),
                SESSION_FORMAT_WITHOUT_VERSION,
            )
            .unwrap(),
        );
        assert_eq!(
            serde_json::to_value(&legacy).unwrap(),
            serde_json::to_value(&typed).unwrap()
        );

        let bare = parse_line(message, SESSION_FORMAT_VERSION).unwrap();
        assert_eq!(
            serde_json::to_value(&bare).unwrap(),
            serde_json::to_value(&typed[..1]).unwrap()
        );
    }

    #[test]
    fn a_legacy_line_that_is_not_an_object_is_an_error() {
        assert!(parse_line("42", SESSION_FORMAT_VERSION).is_err());
        assert!(parse_line(r#"{"message":42}"#, SESSION_FORMAT_VERSION).is_err());
    }

    #[test]
    fn a_meta_names_its_format_from_the_raw_line() {
        let named = serde_json::json!({"type": "session_meta", "format_version": 2});
        assert_eq!(meta_format_version(&named), Some(Ok(2)));

        let unnamed = serde_json::json!({"type": "session_meta", "root": "/ws"});
        assert_eq!(
            meta_format_version(&unnamed),
            Some(Ok(SESSION_FORMAT_WITHOUT_VERSION))
        );

        for (version, written) in [
            (serde_json::json!(7), "7"),
            (serde_json::json!(0), "0"),
            (serde_json::json!(-1), "-1"),
            (serde_json::json!(u64::MAX), "18446744073709551615"),
        ] {
            let meta = serde_json::json!({"type": "session_meta", "format_version": version});
            assert_eq!(
                meta_format_version(&meta),
                Some(Err(written.to_string())),
                "{written}"
            );
        }

        // Not an integer: left to deserialization to reject.
        for version in [serde_json::json!(1.5), serde_json::json!("2")] {
            let meta = serde_json::json!({"type": "session_meta", "format_version": version});
            assert_eq!(meta_format_version(&meta), None, "{version}");
        }

        let other = serde_json::json!({"type": "thinking", "format_version": 7});
        assert_eq!(meta_format_version(&other), None);
    }

    #[test]
    fn a_meta_further_down_does_not_name_the_files_format() {
        let records = vec![
            message_record(1, Message::user_text("old")),
            Record::SessionMeta(SessionMeta {
                archive: None,
                title: None,
                root: "/ws".into(),
                created_at: 1,
                format_version: SESSION_FORMAT_VERSION,
                working_dir: Some("/elsewhere".into()),
            }),
        ];
        assert_eq!(
            session_format_version(&records),
            SESSION_FORMAT_WITHOUT_VERSION
        );
        assert!(session_working_dir(&records).is_none());
    }

    #[test]
    fn a_session_resumed_in_another_directory_says_so() {
        let records = vec![Record::SessionMeta(SessionMeta {
            archive: None,
            title: None,
            root: "/ws".into(),
            created_at: 1,
            format_version: SESSION_FORMAT_VERSION,
            working_dir: Some("/elsewhere".into()),
        })];

        let notice = working_dir_notice(&records, Path::new("/ws")).unwrap();
        assert!(
            notice.contains("/elsewhere") && notice.contains("/ws"),
            "{notice}"
        );
    }

    #[test]
    fn a_session_resumed_in_the_same_directory_says_nothing() {
        let records = vec![Record::SessionMeta(SessionMeta {
            archive: None,
            title: None,
            root: "/ws".into(),
            created_at: 1,
            format_version: SESSION_FORMAT_VERSION,
            working_dir: Some("/ws".into()),
        })];

        assert!(working_dir_notice(&records, Path::new("/ws")).is_none());
    }

    #[test]
    fn a_file_without_a_working_dir_is_ignored() {
        let records = vec![Record::SessionMeta(SessionMeta {
            archive: None,
            title: None,
            root: "/ws".into(),
            created_at: 1,
            format_version: SESSION_FORMAT_WITHOUT_VERSION,
            working_dir: None,
        })];

        assert!(session_working_dir(&records).is_none());
        assert!(working_dir_notice(&records, Path::new("/elsewhere")).is_none());
    }

    #[test]
    fn the_format_of_a_file_is_the_one_its_meta_records() {
        let records = vec![Record::SessionMeta(SessionMeta {
            archive: None,
            title: None,
            root: "/ws".into(),
            created_at: 1,
            format_version: SESSION_FORMAT_WITHOUT_VERSION,
            working_dir: None,
        })];
        assert_eq!(
            session_format_version(&records),
            SESSION_FORMAT_WITHOUT_VERSION
        );
    }

    #[test]
    fn a_file_without_a_meta_is_in_the_format_that_introduced_the_version() {
        let records = vec![message_record(1, Message::user_text("old"))];
        assert_eq!(
            session_format_version(&records),
            SESSION_FORMAT_WITHOUT_VERSION
        );
    }

    #[test]
    fn an_empty_file_is_in_the_format_this_build_writes() {
        assert_eq!(session_format_version(&[]), SESSION_FORMAT_VERSION);
    }

    #[tokio::test]
    async fn a_session_file_is_written_in_the_format_it_is_in() {
        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        let store = SessionStore::new(
            session,
            Path::new("/ws"),
            false,
            SESSION_FORMAT_WITHOUT_VERSION,
        );
        store
            .append_records(vec![Record::SessionMeta(SessionMeta {
                archive: None,
                title: None,
                root: "/ws".into(),
                created_at: 1,
                format_version: SESSION_FORMAT_VERSION,
                working_dir: Some("/ws".into()),
            })])
            .await
            .unwrap();

        let text = tokio::fs::read_to_string(store.current().path())
            .await
            .unwrap();
        assert!(
            text.contains(&format!(
                r#""format_version":{SESSION_FORMAT_WITHOUT_VERSION}"#
            )),
            "{text}"
        );
        assert!(!text.contains("working_dir"), "{text}");
    }

    #[tokio::test]
    async fn a_new_session_file_is_written_in_the_format_this_build_writes() {
        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        let store = SessionStore::new(session, Path::new("/ws"), false, SESSION_FORMAT_VERSION);
        store
            .append_records(vec![Record::SessionMeta(SessionMeta {
                archive: None,
                title: None,
                root: "/ws".into(),
                created_at: 1,
                format_version: SESSION_FORMAT_VERSION,
                working_dir: Some("/ws".into()),
            })])
            .await
            .unwrap();

        let text = tokio::fs::read_to_string(store.current().path())
            .await
            .unwrap();
        assert!(
            text.contains(&format!(r#""format_version":{SESSION_FORMAT_VERSION}"#)),
            "{text}"
        );
        assert!(text.contains(r#""working_dir":"/ws""#), "{text}");
    }

    #[tokio::test]
    async fn session_io_failures_identify_the_blocked_path() {
        let dir = tmp();
        let session = Session::open(dir.path(), "blocked").await.unwrap();
        let path = session.path().to_owned();
        let lock = path.with_extension("lock");
        std::fs::create_dir(&lock).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(
            matches!(session.clone().lock_writer().await, Err(SessionError::Io(p, _)) if p == lock)
        );
        let records = [Record::Thinking {
            timestamp: 1,
            duration_ms: 2,
        }];
        for result in [
            session.append_records(&records).await,
            session.overwrite(&records).await,
        ] {
            assert!(matches!(result, Err(SessionError::Io(p, _)) if p == path));
        }
        let invalid = Session::open(dir.path(), "invalid").await.unwrap();
        std::fs::write(invalid.path(), [0xff]).unwrap();
        assert!(
            matches!(invalid.load_records().await, Err(SessionError::Io(p, e))
            if p == invalid.path() && e.kind() == std::io::ErrorKind::InvalidData)
        );
        let file = dir.path().join("regular");
        std::fs::write(&file, "keep").unwrap();
        assert!(
            matches!(Session::open(&file, "s").await, Err(SessionError::Io(p, _)) if p == file)
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"keep");
    }

    #[tokio::test]
    async fn recent_index_reports_corruption_and_preserves_the_original_on_write_failure() {
        let dir = tmp();
        let root = dir.path();
        let path = root.join("cwd_latest.json");
        std::fs::write(&path, "{bad").unwrap();
        assert!(matches!(load_recent(root).await, Err(SessionError::Parse(p, 1, _)) if p == path));
        assert!(record_recent(root, root, "second").await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{bad");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(
            matches!(record_recent(root, root, "second").await, Err(SessionError::Io(p, _)) if p == path)
        );
        assert!(path.is_dir());
    }

    #[tokio::test]
    async fn recent_index_records_latest_session_per_root() {
        let tmp = tmp();
        let root = PathBuf::from("/ws");
        assert_eq!(recent_session_id(tmp.path(), &root).await.unwrap(), None);

        record_recent(tmp.path(), &root, "s1").await.unwrap();
        assert_eq!(
            recent_session_id(tmp.path(), &root)
                .await
                .unwrap()
                .as_deref(),
            Some("s1")
        );

        record_recent(tmp.path(), &root, "s2").await.unwrap();
        assert_eq!(
            recent_session_id(tmp.path(), &root)
                .await
                .unwrap()
                .as_deref(),
            Some("s2"),
            "latest recording wins"
        );

        assert_eq!(
            recent_session_id(tmp.path(), Path::new("/other"))
                .await
                .unwrap(),
            None
        );

        assert!(tmp.path().join("state.db").exists());
        assert!(!tmp.path().join("cwd_latest.json").exists());
        assert!(!tmp.path().join("cwd_latest.json.tmp").exists());
    }

    #[tokio::test]
    async fn thinking_records_roundtrip() {
        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        session
            .append_records(&[
                message_record(1, Message::user_text("q")),
                message_record(40, Message::assistant(vec![ContentBlock::text("a")])),
                Record::Thinking {
                    timestamp: 12,
                    duration_ms: 1_500,
                },
            ])
            .await
            .unwrap();

        let loaded = session.load_records().await.unwrap();
        assert_eq!(loaded.len(), 3);
        assert!(matches!(
            &loaded[2],
            Record::Thinking {
                timestamp: 12,
                duration_ms: 1_500
            }
        ));
    }

    #[tokio::test]
    async fn unknown_type_is_skipped_and_messages_still_load() {
        use std::io::Write;

        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        let mut file = std::fs::File::create(session.path()).unwrap();
        writeln!(file, r#"{{"type":"future_widget","payload":1}}"#).unwrap();
        writeln!(
            file,
            "{}",
            serde_json::to_string(&Record::Message {
                timestamp: 1,
                model: None,
                message: Message::user_text("kept"),
            })
            .unwrap()
        )
        .unwrap();
        file.flush().unwrap();

        let loaded = session.load_records().await.unwrap();
        assert_eq!(loaded.len(), 1);
        assert!(
            matches!(&loaded[0], Record::Message { message, .. } if message.role == oven_llm::Role::User)
        );
    }

    #[tokio::test]
    async fn legacy_envelope_still_loads_after_type_skip() {
        use std::io::Write;

        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        let mut file = std::fs::File::create(session.path()).unwrap();
        writeln!(file, r#"{{"type":"future_widget","payload":1}}"#).unwrap();
        writeln!(
            file,
            r#"{{"message":{},"usage":{{"input_tokens":4,"output_tokens":1}}}}"#,
            serde_json::to_string(&Message::user_text("old")).unwrap()
        )
        .unwrap();
        file.flush().unwrap();

        let loaded = session.load_records().await.unwrap();
        assert_eq!(loaded.len(), 2);
        assert!(
            matches!(&loaded[0], Record::Message { timestamp: 0, message, model: None } if message.role == oven_llm::Role::User)
        );
        assert!(matches!(
            &loaded[1],
            Record::TokenUsage { usage, .. } if usage.input_tokens == 4
        ));
    }

    #[tokio::test]
    async fn todo_list_records_roundtrip() {
        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        session
            .append_records(&[
                message_record(1, Message::user_text("hello")),
                Record::TodoList {
                    timestamp: 2,
                    items: vec![],
                },
                message_record(3, Message::assistant(vec![ContentBlock::text("hi")])),
            ])
            .await
            .unwrap();

        let loaded = session.load_records().await.unwrap();
        assert_eq!(loaded.len(), 3);
        assert!(matches!(&loaded[1], Record::TodoList { items, .. } if items.is_empty()));
    }

    #[tokio::test]
    async fn appended_records_are_one_line_each() {
        let tmp = tmp();
        let session = Session::open(tmp.path(), "s").await.unwrap();
        session
            .append_records(&[
                message_record(1, Message::user_text("a")),
                message_record(2, Message::user_text("b")),
                usage_record(
                    2,
                    Usage {
                        input_tokens: 1,
                        output_tokens: 2,
                        cache_read_tokens: None,
                        reasoning_tokens: 0,
                    },
                ),
            ])
            .await
            .unwrap();

        let text = tokio::fs::read_to_string(session.path()).await.unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        for line in lines {
            assert!(parse_line(line, SESSION_FORMAT_VERSION).is_ok(), "{line}");
        }
    }

    #[test]
    fn known_type_malformed_is_error() {
        let err = parse_line(r#"{"type":"todo_list"}"#, SESSION_FORMAT_VERSION).unwrap_err();
        assert!(!err.to_string().is_empty());
    }
}
