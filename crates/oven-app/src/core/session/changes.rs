//! Immutable per-turn files. Only a small reference travels with conversation history.
mod undo;
pub use undo::{Edits, applied_edits, edit_batch, reverse_edits, undo_fingerprint};

use super::{
    Session,
    archive::{check_dir, check_file, ensure_dir, link_or_copy},
};
use oven_proto::{ChangeKind, ChangedFile, Record, TurnChanges};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

const MAX_ASSET: u64 = 16 * 1024 * 1024;

pub(crate) fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\0')
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != ".." && !s.eq_ignore_ascii_case(".git"))
        && Path::new(path)
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
}

/// Use the same workspace-relative key for snapshot evidence and tool undo batches.
pub fn tool_path(root: &Path, path: &str) -> Option<String> {
    let path = Path::new(path);
    let path = path
        .strip_prefix(root)
        .unwrap_or(path)
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect::<PathBuf>();
    let key = path.to_str()?.replace(std::path::MAIN_SEPARATOR, "/");
    valid_path(&key).then_some(key)
}

fn asset(dir: &Path, id: &str) -> io::Result<PathBuf> {
    let uuid = Uuid::parse_str(id).map_err(|_| io::ErrorKind::InvalidInput)?;
    Ok(dir.join("changes").join(uuid.to_string()))
}

pub(crate) fn save(session: &Path, id: &str, files: &[ChangedFile]) -> io::Result<()> {
    let base = session.with_extension("assets");
    ensure_dir(&base)?;
    let folder = base.join("changes");
    ensure_dir(&folder)?;
    let mut temp = tempfile::NamedTempFile::new_in(&folder)?;
    let data = serde_json::to_vec(files)?;
    if data.len() as u64 > MAX_ASSET {
        return Err(io::ErrorKind::InvalidData.into());
    }
    temp.write_all(&data)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(asset(&base, id)?)?;
    Ok(())
}

/// Local capability for the active session or an immutable archive segment.
#[derive(Clone, PartialEq, Eq)]
pub struct Source {
    base: Arc<Path>,
    archive: bool,
}

#[derive(serde::Deserialize)]
pub struct FileInfo {
    pub path: String,
    pub kind: ChangeKind,
    pub lines: Option<(usize, usize)>,
    #[serde(default)]
    pub undo_fingerprint: Option<[u8; 32]>,
}

impl From<&ChangedFile> for FileInfo {
    fn from(file: &ChangedFile) -> Self {
        Self {
            path: file.path.clone(),
            kind: file.kind,
            lines: file.lines,
            undo_fingerprint: file.undo_fingerprint,
        }
    }
}

impl Source {
    pub fn session(dir: &Path, session: &str) -> Option<Self> {
        let base = Session::file_path(dir, session)
            .ok()?
            .with_extension("assets");
        Some(Self {
            base: base.into(),
            archive: false,
        })
    }

    pub(super) fn archive(base: PathBuf) -> Self {
        Self {
            base: base.into(),
            archive: true,
        }
    }

    fn bytes(&self, summary: &TurnChanges) -> Option<Vec<u8>> {
        if self.archive {
            let contexts = self.base.parent()?;
            check_dir(contexts.parent()?).ok()?;
            check_dir(contexts).ok()?;
        }
        check_dir(&self.base).ok()?;
        check_dir(&self.base.join("changes")).ok()?;
        let path = asset(&self.base, &summary.id).ok()?;
        check_file(&path).ok()?;
        let mut bytes = Vec::new();
        File::open(path)
            .ok()?
            .take(MAX_ASSET + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() as u64 <= MAX_ASSET).then_some(bytes)
    }

    /// Skip preview strings when only the transcript's list is requested.
    pub fn manifest(&self, summary: &TurnChanges) -> Option<Vec<FileInfo>> {
        let files: Vec<FileInfo> = serde_json::from_slice(&self.bytes(summary)?).ok()?;
        validate(summary, files.iter().map(|f| f.path.as_str()))?;
        Some(files)
    }

    pub fn load(&self, summary: &TurnChanges) -> Option<Arc<[ChangedFile]>> {
        if summary.files == 0 {
            return Some(Arc::default());
        }
        let files: Vec<ChangedFile> = serde_json::from_slice(&self.bytes(summary)?).ok()?;
        validate(summary, files.iter().map(|f| f.path.as_str()))?;
        Some(files.into())
    }
}

fn validate<'a>(
    summary: &TurnChanges,
    mut names: impl ExactSizeIterator<Item = &'a str>,
) -> Option<()> {
    let mut paths = std::collections::HashSet::new();
    (names.len() == summary.files && names.all(|p| valid_path(p) && paths.insert(p))).then_some(())
}

pub fn load(dir: &Path, session: &str, summary: &TurnChanges) -> Option<Arc<[ChangedFile]>> {
    Source::session(dir, session)?.load(summary)
}

pub(super) fn copy(src: &Path, dst: &Path, id: &str) -> io::Result<()> {
    check_dir(src)?;
    check_dir(&src.join("changes"))?;
    ensure_dir(dst)?;
    ensure_dir(&dst.join("changes"))?;
    link_or_copy(&asset(src, id)?, &asset(dst, id)?)
}

pub(super) async fn collect(base: &Path, records: &[Record]) {
    let dir = base.join("changes");
    if !tokio::fs::symlink_metadata(&dir)
        .await
        .is_ok_and(|m| m.is_dir())
    {
        return;
    }
    let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
        return;
    };
    let keep = records
        .iter()
        .filter_map(|r| match r {
            Record::TurnChanges(summary) => Uuid::parse_str(&summary.id).ok(),
            _ => None,
        })
        .collect::<std::collections::HashSet<_>>();
    while let Ok(Some(entry)) = entries.next_entry().await {
        if let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            && !keep.contains(&id)
            && entry.file_type().await.is_ok_and(|k| k.is_file())
        {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}
