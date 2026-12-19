use oven_mem::{Memory, MemoryId, MemoryKind, MemoryScope, MemoryStore, PutOutcome};
use std::path::{Path, PathBuf};
pub async fn editor_store(root: &Path) -> std::sync::Arc<MemoryStore> {
    let workspace = oven_app::dirs::memory_roots(root).workspace;
    std::sync::Arc::new(
        MemoryStore::load(oven_mem::MemoryRoots {
            workspace,
            user: None,
        })
        .await,
    )
}

pub async fn load(root: PathBuf) -> anyhow::Result<Vec<Memory>> {
    // Re-scan on open to pick up other sessions' edits and newly added notes.
    let workspace = oven_app::dirs::memory_roots(&root).workspace;
    Ok(MemoryStore::workspace_notes(workspace).await?)
}

pub fn preview(root: &Path, path: &Path, kind: MemoryKind) -> anyhow::Result<Memory> {
    use std::io::Read;
    let metadata = path.metadata()?;
    anyhow::ensure!(metadata.is_file(), "Select a text file");
    let mut text = String::new();
    const LIMIT: u64 = 256 * 1024;
    std::fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_string(&mut text)?;
    anyhow::ensure!(
        text.len() as u64 <= LIMIT && !text.contains('\0'),
        "Select UTF-8 text up to 256 KiB"
    );
    let body = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    anyhow::ensure!(!body.trim().is_empty(), "Empty file");
    let title = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .take(oven_mem::MAX_DESCRIPTION)
        .collect();
    let source = path
        .strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string();
    let category = match kind {
        MemoryKind::Preference => "instruction",
        MemoryKind::Fact => "reference",
    };
    Ok(Memory {
        id: MemoryId::new(&format!(
            "imports/{category}-{}",
            uuid::Uuid::new_v4().simple()
        ))?,
        kind,
        scope: MemoryScope::Workspace,
        description: title,
        body,
        source: Some(source),
        metadata: oven_mem::Metadata {
            tags: Some(vec![category.into()]),
            ..Default::default()
        },
    })
}

pub async fn save(
    store: std::sync::Arc<MemoryStore>,
    mut old: Memory,
    importing: bool,
    title: String,
    body: String,
    expire: bool,
) -> Result<Option<Memory>, oven_mem::MemoryError> {
    if importing {
        old.description = title;
        old.body = body;
        if !matches!(
            store.insert_candidate(old.clone()).await?,
            PutOutcome::Created
        ) {
            return Err(oven_mem::MemoryError::Conflict);
        }
    } else if !store.edit_if_unchanged(&old, title, body, expire).await? {
        return Ok(None);
    }
    store.read(old.scope, &old.id).await.map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn preview_requires_save_and_preserves_source_and_kind() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("项目 规则.md");
        std::fs::write(&path, "构建\r\n测试").unwrap();
        let note = preview(root.path(), &path, MemoryKind::Preference).unwrap();
        assert!(load(root.path().into()).await.unwrap().is_empty());
        assert_eq!(note.body, "构建\n测试");
        let store = MemoryStore::load(oven_mem::MemoryRoots {
            workspace: root.path().join(".oven/memory"),
            user: None,
        })
        .await;
        let store = std::sync::Arc::new(store);
        let imported = save(
            store.clone(),
            note.clone(),
            true,
            note.description.clone(),
            note.body.clone(),
            false,
        )
        .await
        .unwrap()
        .unwrap();
        let saved = load(root.path().into()).await.unwrap().pop().unwrap();
        assert_eq!(saved.source.as_deref(), Some("项目 规则.md"));
        assert_eq!(saved.kind, MemoryKind::Preference);
        assert_eq!(saved, imported);
        assert!(store.insert_candidate(note).await.is_err());
        let edited = save(
            store.clone(),
            saved.clone(),
            false,
            "updated".into(),
            "new content".into(),
            true,
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!edited.metadata.current());
        assert!(
            save(store, saved, false, "stale".into(), "stale".into(), false)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(load(root.path().into()).await.unwrap(), [edited]);
        std::fs::write(&path, [0, 1, 2]).unwrap();
        assert!(preview(root.path(), &path, MemoryKind::Fact).is_err());
    }
}
