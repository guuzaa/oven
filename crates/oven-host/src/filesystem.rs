use std::io;
use std::path::{Component, Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use thiserror::Error;
use tokio::fs;

const TEMP_MARKER: &str = ".tmp-";
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Error)]
pub enum PathError {
    #[error("missing path argument")]
    MissingPath,
    #[error("path escapes root: {path}. Use a relative path inside the workspace.")]
    EscapesRoot { path: String },
}

pub fn resolve_within(root: &Path, rel: &str) -> Result<PathBuf, PathError> {
    let rel = rel.trim();
    if rel.is_empty() {
        return Err(PathError::MissingPath);
    }
    for component in Path::new(rel).components() {
        if matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(PathError::EscapesRoot {
                path: crate::display_path(rel),
            });
        }
    }
    Ok(root.join(rel))
}

pub async fn write(path: &Path, content: impl AsRef<[u8]>) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).await?;
    }
    fs::write(path, content).await
}

pub async fn write_atomic(path: &Path, content: impl AsRef<[u8]>) -> io::Result<()> {
    publish(path, content, true).await
}

/// Publish a complete file only if the destination is still absent.
pub async fn create_atomic(path: &Path, content: impl AsRef<[u8]>) -> io::Result<()> {
    publish(path, content, false).await
}

async fn publish(path: &Path, content: impl AsRef<[u8]>, replace: bool) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).await?;
    }
    let temp = atomic_temp_path(path);
    if let Err(err) = fs::write(&temp, content).await {
        let _ = fs::remove_file(&temp).await;
        return Err(err);
    }
    if !replace {
        let result = fs::hard_link(&temp, path).await;
        let _ = fs::remove_file(&temp).await;
        return result;
    }
    if let Err(err) = fs::rename(&temp, path).await {
        let _ = fs::remove_file(&temp).await;
        return Err(err);
    }
    Ok(())
}

fn atomic_temp_path(target: &Path) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let temp_name = format!(".{name}{TEMP_MARKER}{}-{n}", process::id());
    match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(temp_name),
        _ => PathBuf::from(temp_name),
    }
}

/// Lock a stable sidecar inode across the complete read/modify/rename cycle.
/// The data file itself is replaced, so locking it would let writers race.
pub fn lock_update(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    let file = std::fs::File::options()
        .create(true)
        .write(true)
        .read(true)
        .truncate(false)
        .open(lock)?;
    file.lock()?;
    Ok(file)
}

pub async fn update_guard(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || lock_update(&path)).await?
}

#[cfg(test)]
mod tests {
    use super::{PathError, resolve_within, write_atomic};
    use std::path::Path;

    #[tokio::test]
    async fn write_atomic_creates_missing_parents() {
        let tmp = tempdir::TempDir::new("atomic-parents").unwrap();
        let path = tmp.path().join("a").join("b").join("note.md");
        write_atomic(&path, "hello").await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");
    }

    #[tokio::test]
    async fn write_atomic_replaces_existing_content() {
        let tmp = tempdir::TempDir::new("atomic-replace").unwrap();
        let path = tmp.path().join("note.md");
        write_atomic(&path, "old").await.unwrap();
        write_atomic(&path, "new").await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    }

    #[tokio::test]
    async fn write_atomic_leaves_no_temp_file() {
        let tmp = tempdir::TempDir::new("atomic-clean").unwrap();
        let path = tmp.path().join("note.md");
        write_atomic(&path, "body").await.unwrap();
        let names = dir_names(tmp.path());
        assert_eq!(names, vec!["note.md".to_owned()]);
    }

    #[test]
    fn write_atomic_temp_name_is_hidden_and_not_markdown() {
        let target = Path::new("/tmp/memories/note.md");
        let temp = super::atomic_temp_path(target);
        let name = temp.file_name().unwrap().to_str().unwrap();
        assert_eq!(temp.parent(), target.parent());
        assert!(name.starts_with('.'));
        assert!(!name.ends_with(".md"));
    }

    #[tokio::test]
    async fn write_atomic_removes_temp_when_rename_fails() {
        let tmp = tempdir::TempDir::new("atomic-fail").unwrap();
        let path = tmp.path().join("note.md");
        std::fs::create_dir(&path).unwrap();
        assert!(write_atomic(&path, "body").await.is_err());
        let hidden: Vec<_> = dir_names(tmp.path())
            .into_iter()
            .filter(|name| name.starts_with('.'))
            .collect();
        assert!(hidden.is_empty());
    }

    fn dir_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn rejects_missing_and_parent_paths() {
        let root = Path::new("/workspace");
        assert!(matches!(
            resolve_within(root, ""),
            Err(PathError::MissingPath)
        ));
        assert!(matches!(
            resolve_within(root, "../outside"),
            Err(PathError::EscapesRoot { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_absolute_unix_paths() {
        assert!(matches!(
            resolve_within(Path::new("/workspace"), "/etc/passwd"),
            Err(PathError::EscapesRoot { .. })
        ));
    }

    #[cfg(windows)]
    #[test]
    fn rejects_windows_root_and_prefix_paths() {
        let root = Path::new(r"C:\workspace");
        assert!(resolve_within(root, r"\Windows\system32").is_err());
        assert!(resolve_within(root, r"D:\other").is_err());
    }
}
