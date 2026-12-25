use super::{Projects, Session, SessionSummary, validate_id};
use oven_store::{index, store_root};
use std::{
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

pub(super) fn invalidate(path: &Path) {
    if let (Some(dir), Some(id)) = (path.parent(), path.file_stem().and_then(|s| s.to_str()))
        && let Err(error) = index::invalidate(store_root(dir, "sessions"), "session", id)
    {
        tracing::warn!(%error,"session index invalidation failed");
    }
}

pub(super) fn summaries(dir: &Path, roots: &[PathBuf]) -> oven_store::Result<Vec<SessionSummary>> {
    index::query(store_root(dir, "sessions"), |tx| {
        index::refresh(tx, dir, "session", |source, id, path, meta| {
            if validate_id(id).is_err() {
                return Ok(());
            }
            let session = Session {
                id: id.into(),
                path: path.into(),
                writer: None,
            };
            let Some((root, title, preview)) = session
                .preview(Projects::All, false)
                .map_err(std::io::Error::other)?
            else {
                return Ok(());
            };
            let modified = meta
                .modified()?
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as i64;
            tx.execute(
                "INSERT INTO sessions VALUES(?1,?2,?3,?4,?5)",
                (
                    source,
                    root.to_string_lossy().as_ref(),
                    title,
                    preview,
                    modified,
                ),
            )?;
            Ok(())
        })?;
        let mut query = tx.prepare(
            "SELECT name,title,preview,modified_ns FROM sessions
             JOIN sources ON sources.id=sessions.source
             WHERE root=?1 ORDER BY modified_ns DESC,name",
        )?;
        let mut rows = Vec::new();
        for root in roots {
            let mut result = query.query([root.to_string_lossy().as_ref()])?;
            while let Some(row) = result.next()? {
                rows.push(SessionSummary {
                    root: root.clone(),
                    id: row.get(0)?,
                    title: row.get(1)?,
                    first_user_text: row.get(2)?,
                    modified: UNIX_EPOCH + Duration::from_nanos(row.get::<_, i64>(3)? as u64),
                });
            }
        }
        Ok(rows)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn fixture(dir: &Path, id: &str, title: &str) {
        let header = serde_json::json!({"type":"session_meta","format_version":2,"root":dir,"working_dir":dir,"created_at":1,"title":title});
        let body = r#"{"type":"message","role":"user","timestamp":2,"content":[{"type":"text","text":"question"}]}"#;
        fs::write(
            dir.join(format!("{id}.jsonl")),
            format!("{header}\n{body}\n"),
        )
        .unwrap();
    }

    #[tokio::test]
    async fn same_size_rename_deletion_and_cache_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let roots = [dir.to_owned()];
        fixture(dir, "a", "old");
        let original = summaries(dir, &roots).unwrap().pop().unwrap();
        super::super::rename(dir, "a", Some("new".into()))
            .await
            .unwrap();
        let updated = summaries(dir, &roots).unwrap().pop().unwrap();
        assert_eq!(updated.title.as_deref(), Some("new"));
        assert_eq!(original.modified, updated.modified);
        fs::remove_file(dir.join("a.jsonl")).unwrap();
        assert!(summaries(dir, &roots).unwrap().is_empty());
        fixture(dir, "b", "rebuild");
        fs::write(dir.join("index.db"), "bad").unwrap();
        assert_eq!(
            super::super::summaries(dir, &roots).await.unwrap()[0].id,
            "b"
        );
        fs::remove_file(dir.join("index.db")).unwrap();
        assert_eq!(summaries(dir, &roots).unwrap()[0].id, "b");
    }

    fn measure(query: impl Fn() -> Vec<SessionSummary>, n: usize) -> Duration {
        let mut samples = Vec::new();
        for _ in 0..11 {
            let start = std::time::Instant::now();
            let rows = query();
            assert_eq!(rows.len(), n);
            samples.push(start.elapsed());
        }
        samples.sort();
        samples[5]
    }

    #[test]
    #[ignore = "manual session index benchmark"]
    fn compare_scans() {
        for n in [1000, 10000] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path();
            let roots = [dir.to_owned()];
            for i in 0..n {
                fixture(dir, &i.to_string(), "summary");
            }
            let start = std::time::Instant::now();
            assert_eq!(summaries(dir, &roots).unwrap().len(), n);
            let build = start.elapsed();
            println!(
                "{n} sessions: build {build:?}, scan {:?}, indexed {:?}",
                measure(|| super::super::scan_files(dir, &roots, false).unwrap(), n),
                measure(|| summaries(dir, &roots).unwrap(), n)
            );
        }
    }
}
