//! Immutable transcript pages. Only the active JSONL is ever restored into an agent.
use super::{Session, SessionError, SessionStore, encode_records, validate_images};
use oven_agent::History;
use oven_llm::{ImageRef, Role};
use oven_proto::{ContextArchive, HistoryEntry, Record, SESSION_FORMAT_VERSION};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{Arc, PoisonError},
};
use tempfile::NamedTempFile;

const PAGE_BYTES: usize = 2 * 1024 * 1024;
const PAGE_MESSAGES: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArchiveCursor {
    segment: u32,
    page: Option<u32>,
}

impl ArchiveCursor {
    pub fn latest(archive: &ContextArchive) -> Self {
        Self {
            segment: archive.segments,
            page: None,
        }
    }
}

pub struct ArchivedPage {
    pub turn_changes: oven_proto::ChangeIndex,
    pub change_source: Option<super::changes::Source>,
    pub messages: Arc<[HistoryEntry]>,
    pub earlier: Option<ArchiveCursor>,
    pub starts_with_summary: bool,
}

impl Session {
    fn contexts(&self) -> PathBuf {
        self.path.with_extension("assets").join("contexts")
    }

    fn archive_directory(dir: &Path, id: &str, segment: u32) -> Result<PathBuf, SessionError> {
        let assets = Self::file_path(dir, id)?.with_extension("assets");
        let contexts = assets.join("contexts");
        let directory = contexts.join(segment.to_string());
        for path in [&assets, &contexts, &directory] {
            check_dir(path).map_err(|e| SessionError::Io(path.clone(), e))?;
        }
        Ok(directory)
    }

    /// Walk a published segment in message order without loading all its pages at once.
    pub fn archive_cursors(
        dir: &Path,
        id: &str,
        segment: u32,
    ) -> Result<impl Iterator<Item = ArchiveCursor> + use<>, SessionError> {
        let directory = Self::archive_directory(dir, id, segment)?;
        let last = last_page(&directory).map_err(|e| SessionError::Io(directory, e))?;
        Ok((0..=last).map(move |page| ArchiveCursor {
            segment,
            page: Some(page),
        }))
    }

    /// Read one page without opening a writer or changing the recent session.
    pub fn archive_page(
        dir: &Path,
        id: &str,
        cursor: ArchiveCursor,
    ) -> Result<ArchivedPage, SessionError> {
        let directory = Self::archive_directory(dir, id, cursor.segment)?;
        let io_error = |e| SessionError::Io(directory.clone(), e);
        let page = match cursor.page {
            Some(page) => page,
            None => last_page(&directory).map_err(io_error)?,
        };
        let source = Self {
            path: directory.join(page.to_string()),
            id: id.to_owned(),
            writer: None,
        };
        check_file(&source.path).map_err(io_error)?;
        let images = directory.join("images");
        let mut records = Vec::new();
        source.read_until(false, |mut record| {
            if let Record::Message { message, .. } = &mut record {
                crate::images::bind(&images, &mut message.content);
            }
            records.push(record);
            false
        })?;
        if records.is_empty() {
            return Err(io_error(io::ErrorKind::UnexpectedEof.into()));
        }
        let mut history = History::new();
        history.set_messages_with_records(records);
        let earlier = if page > 0 {
            Some(ArchiveCursor {
                segment: cursor.segment,
                page: Some(page - 1),
            })
        } else if cursor.segment > 1 {
            Some(ArchiveCursor {
                segment: cursor.segment - 1,
                page: None,
            })
        } else {
            None
        };
        Ok(ArchivedPage {
            messages: history.snapshot(),
            turn_changes: history.turn_changes(),
            change_source: Some(super::changes::Source::archive(directory)),
            earlier,
            starts_with_summary: page == 0 && cursor.segment > 1,
        })
    }

    fn rotate(&self, segment: u32, data: &str, images: &[ImageRef]) -> io::Result<()> {
        let contexts = self.contexts();
        let assets = self.path.with_extension("assets");
        ensure_dir(&assets)?;
        ensure_dir(&contexts)?;
        let staging = tempfile::tempdir_in(&contexts)?;
        split_pages(&self.path, staging.path(), segment)?;
        let archived = staging.path().join("images.assets");
        if !images.is_empty() {
            ensure_dir(&archived)?;
            for image in images {
                if !crate::images::valid_digest(&image.id) {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let ext = match image.media_type.as_str() {
                    "image/png" => "png",
                    "image/jpeg" => "jpg",
                    _ => return Err(io::ErrorKind::InvalidData.into()),
                };
                let name = format!("{}.{ext}", image.id);
                let target = archived.join(&name);
                if !target.try_exists()? {
                    link_or_copy(&assets.join(name), &target)?;
                }
            }
        }
        let mut next = NamedTempFile::new_in(self.path.parent().unwrap())?;
        next.write_all(data.as_bytes())?;
        next.as_file().sync_all()?;
        let destination = contexts.join(segment.to_string());
        // A crash after publishing the directory can leave an uncommitted
        // segment. split_pages verified the active header still precedes it.
        if destination.try_exists()? {
            check_dir(&destination)?;
            let orphan = contexts.join(format!(".unpublished-{}", uuid::Uuid::now_v7()));
            fs::rename(&destination, orphan)?;
        }
        fs::rename(staging.path(), &destination)?;
        #[cfg(unix)]
        File::open(&contexts)?.sync_all()?;
        if let Err(error) = next.persist(&self.path) {
            let _ = fs::remove_dir_all(destination);
            return Err(error.error);
        }
        Ok(())
    }
}

pub(super) fn check_dir(path: &Path) -> io::Result<()> {
    if path.symlink_metadata()?.is_dir() {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

pub(super) fn check_file(path: &Path) -> io::Result<()> {
    if path.symlink_metadata()?.is_file() {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

pub(super) fn ensure_dir(path: &Path) -> io::Result<()> {
    let builder = &mut fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(builder, 0o700);
    match builder.create(path) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => check_dir(path),
        result => result,
    }
}

// Immutable assets and pages survive independent GC/deletion of each branch.
pub(super) fn link_or_copy(source: &Path, target: &Path) -> io::Result<()> {
    check_file(source)?;
    if fs::hard_link(source, target).is_err() {
        fs::copy(source, target)?;
    }
    Ok(())
}

fn last_page(dir: &Path) -> io::Result<u32> {
    let path = dir.join("last");
    check_file(&path)?;
    let mut last = [0; 4];
    io::Read::read_exact(&mut File::open(path)?, &mut last)?;
    Ok(u32::from_le_bytes(last))
}

fn branch_segment(src: &Path, dst: &Path) -> io::Result<()> {
    check_dir(src)?;
    ensure_dir(dst)?;
    for page in 0..=last_page(src)? {
        let name = page.to_string();
        link_or_copy(&src.join(&name), &dst.join(&name))?;
    }
    link_or_copy(&src.join("last"), &dst.join("last"))?;
    let changes = src.join("changes");
    if check_dir(&changes).is_ok() {
        for entry in fs::read_dir(changes)? {
            if let Some(id) = entry?.file_name().to_str() {
                let _ = super::changes::copy(src, dst, id);
            }
        }
    }
    let images = src.join("images.assets");
    if images.try_exists()? {
        check_dir(&images)?;
        let to = dst.join("images.assets");
        ensure_dir(&to)?;
        for image in fs::read_dir(images)? {
            let image = image?;
            link_or_copy(&image.path(), &to.join(image.file_name()))?;
        }
    }
    Ok(())
}

impl Session {
    pub(super) async fn branch_archive(
        &self,
        branch: &Session,
        count: u32,
    ) -> Result<(), SessionError> {
        let source = self.contexts();
        let target = branch.contexts();
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            check_dir(source.parent().unwrap())?;
            check_dir(&source)?;
            ensure_dir(target.parent().unwrap())?;
            ensure_dir(&target)?;
            for segment in 1..=count {
                let src = source.join(segment.to_string());
                let dst = target.join(segment.to_string());
                branch_segment(&src, &dst)?;
            }
            Ok::<_, io::Error>(())
        })
        .await
        .map_err(|e| SessionError::Io(path.clone(), e.into()))?
        .map_err(|e| SessionError::Io(path, e))
    }
}

// Copy records verbatim, retaining usage, thinking spans and unknown records.
// A turn stays together even when a single response exceeds the page budget.
fn split_pages(source: &Path, destination: &Path, segment: u32) -> io::Result<()> {
    #[derive(serde::Deserialize)]
    struct LegacyMessage {
        role: Option<Role>,
    }
    #[derive(serde::Deserialize)]
    struct Header {
        #[serde(rename = "type")]
        kind: Option<String>,
        #[serde(default)]
        id: serde_json::Value,
        role: Option<Role>,
        message: Option<LegacyMessage>,
        archive: Option<ContextArchive>,
    }
    let mut input = BufReader::new(File::open(source)?);
    let mut line = Vec::new();
    let mut first = true;
    let mut page: u32 = 0;
    let create = |n: u32| File::create_new(destination.join(n.to_string())).map(BufWriter::new);
    let mut output = create(page)?;
    let (mut messages, mut bytes) = (0usize, 0usize);
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if !line.iter().all(u8::is_ascii_whitespace) {
            let header: Header = serde_json::from_slice(&line)?;
            if first && header.archive.map_or(0, |a| a.segments).checked_add(1) != Some(segment) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            first = false;
            if header.kind.as_deref() == Some("turn_changes")
                && let Some(id) = header.id.as_str()
            {
                let _ = super::changes::copy(&source.with_extension("assets"), destination, id);
            }
            let role = header.role.or_else(|| header.message.and_then(|m| m.role));
            if role == Some(Role::User)
                && messages > 0
                && (bytes >= PAGE_BYTES || messages >= PAGE_MESSAGES)
            {
                output.flush()?;
                output.get_ref().sync_all()?;
                page += 1;
                output = create(page)?;
                bytes = 0;
                messages = 0;
            }
            messages += usize::from(role.is_some());
        }
        bytes += line.len();
        output.write_all(&line)?;
    }
    if messages == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    output.flush()?;
    output.get_ref().sync_all()?;
    let mut last = File::create_new(destination.join("last"))?;
    last.write_all(&page.to_le_bytes())?;
    last.sync_all()
}

impl SessionStore {
    pub(crate) async fn rotate(
        &self,
        mut records: Vec<Record>,
        images: Vec<ImageRef>,
    ) -> Result<(), SessionError> {
        let guard = self.writes.clone().lock_owned().await;
        let session = self.current();
        let path = session.path.clone();
        let Some(Record::SessionMeta(meta)) = records.first_mut() else {
            return Err(SessionError::MissingMeta);
        };
        let segment = meta
            .archive
            .as_ref()
            .ok_or(SessionError::MissingMeta)?
            .segments;
        meta.title = self.title();
        validate_images(&records)?;
        let shared = self.shared.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            session.rotate(segment, &encode_records(&records), &images)?;
            let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
            state.format_version = SESSION_FORMAT_VERSION;
            state.has_content = true;
            Ok::<_, io::Error>(())
        })
        .await
        .map_err(|e| SessionError::Io(path.clone(), e.into()))?
        .map_err(|e| SessionError::Io(path, e))
    }
}

#[cfg(test)]
mod tests {
    use super::{ArchiveCursor, ContextArchive, Record, Session};
    use oven_llm::{ContentBlock, ImageSource, Message};
    use oven_proto::{SESSION_FORMAT_VERSION, SessionMeta};

    fn message(message: Message) -> Record {
        Record::Message {
            timestamp: 1,
            message,
            model: None,
        }
    }

    #[tokio::test]
    async fn archive_paginates_by_turn_and_keeps_images_after_resume_and_gc() {
        let dir = tempfile::tempdir().unwrap();
        let session = Session::open(dir.path(), "pages")
            .await
            .unwrap()
            .lock_writer()
            .await
            .unwrap();
        let mut images = [crate::images::from_rgba(1, 1, vec![255; 4]).unwrap()];
        crate::images::save(session.path(), &mut images).unwrap();
        let meta = SessionMeta {
            archive: None,
            title: None,
            root: "test".into(),
            working_dir: None,
            format_version: SESSION_FORMAT_VERSION,
            created_at: 1,
        };
        let mut records = vec![
            Record::SessionMeta(meta.clone()),
            message(Message::user(vec![ContentBlock::Image {
                source: ImageSource::Asset(images[0].clone()),
            }])),
            message(Message::assistant_text("image")),
        ];
        let summary = oven_proto::TurnChanges {
            id: uuid::Uuid::now_v7().to_string(),
            files: 1,
            added: 1,
            ..Default::default()
        };
        crate::session::changes::save(
            session.path(),
            &summary.id,
            &[oven_proto::ChangedFile {
                undo_fingerprint: None,
                path: "note".into(),
                kind: oven_proto::ChangeKind::Added,
                lines: Some((1, 0)),
                preview: None,
            }],
        )
        .unwrap();
        records.push(Record::TurnChanges(std::sync::Arc::new(summary)));
        for i in 1..130 {
            records.push(message(Message::user_text(format!("user {i}"))));
            records.push(message(Message::assistant_text(format!("reply {i}"))));
        }
        session.overwrite(&records).await.unwrap();
        let archive = ContextArchive {
            segments: 1,
            first_prompt: String::new(),
        };
        let current = [
            Record::SessionMeta(SessionMeta {
                archive: Some(archive.clone()),
                ..meta
            }),
            message(Message::user_text("summary")),
        ];
        session
            .rotate(1, &super::encode_records(&current), &images)
            .unwrap();
        session
            .collect_unused_images(&session.load_records().await.unwrap())
            .await;
        assert!(images[0].read().is_err());
        let mut cursor = Some(ArchiveCursor::latest(&archive));
        for (first, length) in [(128, 4), (64, 128), (0, 128)] {
            let page = Session::archive_page(dir.path(), "pages", cursor.unwrap()).unwrap();
            assert_eq!(page.messages.len(), length);
            if first == 0 {
                let summary = &page.turn_changes[&1];
                assert!(summary.inline.is_none());
                let source = page.change_source.as_ref().unwrap();
                assert_eq!(source.manifest(summary).unwrap()[0].path, "note");
                assert_eq!(source.load(summary).unwrap()[0].path, "note");
                assert!(
                    page.messages[0]
                        .message
                        .image_refs()
                        .next()
                        .unwrap()
                        .read()
                        .is_ok()
                );
            } else {
                assert_eq!(page.messages[0].message.text(), format!("user {first}"));
            }
            cursor = page.earlier;
        }
        assert!(cursor.is_none());
    }

    #[test]
    #[ignore = "writes 96 MiB of synthetic session history"]
    fn archive_large_session_reads_one_page_at_a_time() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large.jsonl");
        let mut file = std::fs::File::create(&path).unwrap();
        let row = super::encode_records(&[
            message(Message::user_text("x".repeat(512 * 1024))),
            message(Message::assistant_text("reply")),
        ]);
        for _ in 0..192 {
            file.write_all(row.as_bytes()).unwrap();
        }
        drop(file);
        let session = Session {
            path,
            id: "large".into(),
            writer: None,
        };
        let archive = ContextArchive {
            segments: 1,
            first_prompt: "x".into(),
        };
        let meta = SessionMeta {
            archive: Some(archive.clone()),
            title: None,
            root: "test".into(),
            working_dir: None,
            format_version: SESSION_FORMAT_VERSION,
            created_at: 1,
        };
        let current = [
            Record::SessionMeta(meta),
            message(Message::user_text("summary")),
        ];
        session
            .rotate(1, &super::encode_records(&current), &[])
            .unwrap();
        assert!(session.path.metadata().unwrap().len() < 1024);
        let mut cursor = Some(ArchiveCursor::latest(&archive));
        let mut pages = 0;
        while let Some(next) = cursor {
            let page = Session::archive_page(dir.path(), "large", next).unwrap();
            assert_eq!(page.messages.len(), 8);
            assert_eq!(page.messages[0].message.text().len(), 512 * 1024);
            cursor = page.earlier;
            pages += 1;
        }
        assert_eq!(pages, 48);
    }
}
