use super::*;
use std::io::{self, Write};

pub(crate) fn session_title(records: &[Record]) -> Option<String> {
    session_meta(records)?.title.clone()
}

/// Rename a closed conversation. A live writer must use its own session store.
pub async fn rename(dir: &Path, id: &str, title: Option<String>) -> Result<(), SessionError> {
    lock_for_update(dir, id).await?.rename(title).await
}

impl SharedSession {
    pub(super) fn cancel_title(&mut self) {
        if let Some(cancel) = self.pending_title.take() {
            cancel.cancel();
        }
    }
}

impl SessionStore {
    pub(crate) fn title(&self) -> Option<String> {
        self.shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .title
            .clone()
    }

    pub(crate) fn set_title(&self, title: Option<String>) {
        let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        shared.cancel_title();
        shared.title = title;
    }

    pub(crate) fn begin_title(&self, shutdown: &CancellationToken) -> Option<CancellationToken> {
        let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        if shared.has_content || shared.title.is_some() || shared.session.writer.is_none() {
            return None;
        }
        shared.cancel_title();
        let cancel = shutdown.child_token();
        shared.pending_title = Some(cancel.clone());
        Some(cancel)
    }

    pub(crate) fn cancel_title(&self) {
        self.shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cancel_title();
    }

    pub(crate) fn initial_title(&self, cancel: &CancellationToken, title: String) {
        let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        if !cancel.is_cancelled() && !shared.has_content && shared.title.is_none() {
            shared.title = Some(title);
            shared.pending_title = None;
        }
    }

    pub(crate) async fn rename(&self, id: &str, title: Option<String>) -> Result<(), SessionError> {
        self.write_title(id, title, None).await
    }

    pub(crate) async fn write_title(
        &self,
        id: &str,
        title: Option<String>,
        generation: Option<CancellationToken>,
    ) -> Result<(), SessionError> {
        let guard = self.writes.clone().lock_owned().await;
        let session = {
            let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
            if shared.session.id() != id || shared.session.writer.is_none() {
                return Err(SessionError::ReadOnly);
            }
            if let Some(cancel) = &generation {
                if cancel.is_cancelled() || shared.title.is_some() || !shared.has_content {
                    return Ok(());
                }
            } else {
                shared.cancel_title();
            }
            shared.session.clone()
        };
        let shared = self.shared.clone();
        let path = session.path.clone();
        tokio::task::spawn_blocking(move || {
            // The write must stay serialized even if the caller goes away.
            let _guard = guard;
            if !session.replace_title(title.as_deref(), generation.as_ref())? {
                return Ok(());
            }
            let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
            if shared.session.id() == session.id() {
                shared.title = title;
                shared.pending_title = None;
            }
            Ok(())
        })
        .await
        .map_err(|error| SessionError::Io(path, error.into()))?
    }
}

impl Session {
    async fn rename(self, title: Option<String>) -> Result<(), SessionError> {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || self.replace_title(title.as_deref(), None).map(|_| ()))
            .await
            .map_err(|error| SessionError::Io(path, error.into()))?
    }

    // Copy the body verbatim, including records and fields this build does not know.
    fn replace_title(
        &self,
        title: Option<&str>,
        generation: Option<&CancellationToken>,
    ) -> Result<bool, SessionError> {
        let path = &self.path;
        let io_error = |e| SessionError::Io(path.clone(), e);
        let mut input = BufReader::new(std::fs::File::open(path).map_err(io_error)?);
        let modified = input
            .get_ref()
            .metadata()
            .and_then(|m| m.modified())
            .map_err(io_error)?;
        let mut line = String::new();
        let mut number = 0;
        while line.trim().is_empty() {
            line.clear();
            if input.read_line(&mut line).map_err(io_error)? == 0 {
                return Err(SessionError::MissingMeta);
            }
            number += 1;
        }
        let mut header: serde_json::Value = serde_json::from_str(&line)
            .map_err(|e| SessionError::Parse(path.clone(), number, e))?;
        match meta_format_version(&header) {
            Some(Ok(_)) => {}
            Some(Err(version)) => {
                return Err(SessionError::UnsupportedFormat(
                    path.clone(),
                    version,
                    SESSION_FORMAT_VERSION,
                ));
            }
            None => return Err(SessionError::MissingMeta),
        }
        let fields = header.as_object_mut().ok_or(SessionError::MissingMeta)?;
        let current = fields.get("title").and_then(|v| v.as_str());
        if generation.is_some() && current.is_some() {
            return Ok(false);
        }
        if current == title {
            return Ok(true);
        }
        if let Some(title) = title {
            fields.insert("title".into(), title.into());
        } else {
            fields.remove("title");
        }
        let mut out = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(io_error)?;
        writeln!(out, "{header}").map_err(io_error)?;
        io::copy(&mut input, &mut out).map_err(io_error)?;
        drop(input);
        // Renaming is not a new turn. Keep the original position in recent chats.
        out.as_file().set_modified(modified).map_err(io_error)?;
        out.as_file().sync_all().map_err(io_error)?;
        if generation.is_some_and(CancellationToken::is_cancelled) {
            return Ok(false);
        }
        out.persist(path).map_err(|e| io_error(e.error))?;
        catalog::invalidate(path);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rename_preserves_messages_metadata_and_activity_time() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let session = Session::open(dir, "saved").await.unwrap();
        let header = serde_json::json!({
            "type":"session_meta", "format_version":2, "root":dir,
            "working_dir":dir, "created_at":1, "extra":"preserved"
        });
        let body = r#"{"type":"message", "role":"user","timestamp":2,"content":[{"type":"text","text":"original"}]}"#;
        fs::write(session.path(), format!("{header}\n{body}"))
            .await
            .unwrap();
        let modified = session.path().metadata().unwrap().modified().unwrap();
        for name in [Some("新标题"), Some("再命名"), None] {
            let title = name.map(str::to_owned);
            rename(dir, "saved", title.clone()).await.unwrap();
            let data = fs::read_to_string(session.path()).await.unwrap();
            let (line, rest) = data.split_once('\n').unwrap();
            assert_eq!(body, rest);
            let mut value: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(
                value.as_object_mut().unwrap().remove("title"),
                name.map(Into::into)
            );
            assert_eq!(value, header);
            let entries = summaries(dir, &[dir.to_owned()]).await.unwrap();
            assert_eq!(entries[0].title, title);
            assert_eq!(entries[0].first_user_text, "original");
            assert_eq!(entries[0].modified, modified);
        }
    }

    #[tokio::test]
    async fn writer_serializes_title_edits_with_history_rewrites() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let session = Session::open(dir, "live")
            .await
            .unwrap()
            .lock_writer()
            .await
            .unwrap();
        let original = vec![Record::SessionMeta(SessionMeta {
            archive: None,
            title: None,
            root: canonical_root(dir),
            working_dir: Some(canonical_root(dir)),
            created_at: 1,
            format_version: SESSION_FORMAT_VERSION,
        })];
        session.overwrite(&original).await.unwrap();
        let store = SessionStore::new(session.clone(), dir, true, SESSION_FORMAT_VERSION);
        assert!(matches!(
            rename(dir, "live", Some("other".into())).await,
            Err(SessionError::Busy(_))
        ));
        let name = Some("live title".to_owned());
        let (saved, written) = tokio::join!(
            store.rename("live", name.clone()),
            store.overwrite(original.clone())
        );
        saved.unwrap();
        written.unwrap();
        assert_eq!(session_title(&session.load_records().await.unwrap()), name);
        let stale = session.load_records().await.unwrap();
        store.rename("live", None).await.unwrap();
        store.overwrite(stale).await.unwrap();
        let restored = session.load_records().await.unwrap();
        assert_eq!(session_meta(&restored), session_meta(&original));
    }

    #[tokio::test]
    async fn rename_refuses_unrecognized_headers_without_touching_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.jsonl");
        for content in [
            "",
            "invalid",
            r#"{"type":"message"}"#,
            r#"{"type":"session_meta","format_version":999}"#,
        ] {
            fs::write(&path, content).await.unwrap();
            assert!(
                rename(dir.path(), "chat", Some("title".into()))
                    .await
                    .is_err()
            );
            assert_eq!(fs::read_to_string(&path).await.unwrap(), content);
        }
    }
}
