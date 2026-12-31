use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use thiserror::Error;
use tokio::sync::mpsc;

const WALK_CHANNEL_CAPACITY: usize = 64;

#[derive(Debug)]
pub struct WalkEntry {
    path: PathBuf,
    is_file: bool,
    is_dir: bool,
}

impl WalkEntry {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_file(&self) -> bool {
        self.is_file
    }

    pub fn is_dir(&self) -> bool {
        self.is_dir
    }
}

#[derive(Debug, Error)]
#[error("{message}")]
pub struct WalkError {
    message: String,
}

pub fn walk_dir(root: impl AsRef<Path>) -> impl Iterator<Item = Result<WalkEntry, WalkError>> {
    walk_all(root).filter(|entry| entry.as_ref().is_ok_and(WalkEntry::is_file))
}

pub fn walk_dir_stream(root: impl Into<PathBuf>) -> mpsc::Receiver<Result<WalkEntry, WalkError>> {
    let root = root.into();
    stream_walk(move || walk_dir(root))
}

pub fn walk_all_stream(root: impl Into<PathBuf>) -> mpsc::Receiver<Result<WalkEntry, WalkError>> {
    let root = root.into();
    stream_walk(move || walk_all(root))
}

fn stream_walk<F, I>(walk: F) -> mpsc::Receiver<Result<WalkEntry, WalkError>>
where
    F: FnOnce() -> I + Send + 'static,
    I: Iterator<Item = Result<WalkEntry, WalkError>>,
{
    let (tx, rx) = mpsc::channel(WALK_CHANNEL_CAPACITY);
    tokio::task::spawn_blocking(move || {
        for entry in walk() {
            if tx.blocking_send(entry).is_err() {
                break;
            }
        }
    });
    rx
}

pub fn walk_all(root: impl AsRef<Path>) -> impl Iterator<Item = Result<WalkEntry, WalkError>> {
    let root = root.as_ref();
    let skip_dot_dirs = !root.join(".gitignore").is_file();
    WalkBuilder::new(root)
        .require_git(false)
        .hidden(false)
        .filter_entry(move |entry| {
            if entry.depth() == 0 {
                return true;
            }
            if entry.file_name() == ".git" {
                return false;
            }
            if skip_dot_dirs
                && entry
                    .file_type()
                    .is_some_and(|file_type| file_type.is_dir())
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with('.'))
            {
                return false;
            }
            true
        })
        .build()
        .map(|entry| {
            entry
                .map(|entry| {
                    let kind = entry.file_type();
                    WalkEntry {
                        is_file: kind.is_some_and(|ty| ty.is_file()),
                        is_dir: kind.is_some_and(|ty| ty.is_dir()),
                        path: entry.into_path(),
                    }
                })
                .map_err(|error| WalkError {
                    message: error.to_string(),
                })
        })
}

#[cfg(test)]
mod tests {
    use super::{WalkEntry, WalkError, walk_all, walk_all_stream, walk_dir, walk_dir_stream};
    use std::fs;
    use std::path::Path;
    use tokio::sync::mpsc;

    fn tmp_dir(files: &[&str]) -> tempdir::TempDir {
        let dir = tempdir::TempDir::new("oven-walk").unwrap();
        for file in files {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        dir
    }

    fn files(root: &Path) -> Vec<String> {
        rel_paths(walk_dir(root), root)
    }

    fn rel_paths(
        entries: impl Iterator<Item = Result<WalkEntry, WalkError>>,
        root: &Path,
    ) -> Vec<String> {
        let mut paths: Vec<_> = entries
            .map(Result::unwrap)
            .map(|entry| entry.path().strip_prefix(root).unwrap().to_owned())
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .collect();
        paths.sort();
        paths
    }

    fn dirs(root: &Path) -> Vec<String> {
        let subdirs = walk_all(root).filter(|entry| {
            entry
                .as_ref()
                .is_ok_and(|entry| entry.is_dir() && entry.path() != root)
        });
        rel_paths(subdirs, root)
    }

    #[test]
    fn respects_gitignore_and_dot_file_policy() {
        let tmp = tmp_dir(&[
            "keep.txt",
            "skip.txt",
            ".secret",
            ".github/keep.txt",
            ".git/config",
        ]);
        fs::write(tmp.path().join(".gitignore"), "skip.txt\n").unwrap();
        assert_eq!(
            files(tmp.path()),
            [".github/keep.txt", ".gitignore", ".secret", "keep.txt"]
        );
    }

    #[test]
    fn skips_dot_directories_without_gitignore() {
        let tmp = tmp_dir(&["keep.txt", ".hidden/x.txt"]);
        assert_eq!(files(tmp.path()), ["keep.txt"]);
    }

    #[test]
    fn walk_all_includes_directories_and_root() {
        let tmp = tmp_dir(&["keep.txt", "src/nested/deep.rs"]);
        let root = tmp.path();
        assert_eq!(
            rel_paths(walk_all(root), root),
            ["", "keep.txt", "src", "src/nested", "src/nested/deep.rs"]
        );
        assert_eq!(dirs(root), ["src", "src/nested"]);
    }

    #[test]
    fn walk_all_skips_dot_directories_without_gitignore() {
        let tmp = tmp_dir(&["keep.txt", ".hidden/x.txt"]);
        let root = tmp.path();
        assert_eq!(rel_paths(walk_all(root), root), ["", "keep.txt"]);
    }

    async fn stream_rel_paths(
        mut entries: mpsc::Receiver<Result<WalkEntry, WalkError>>,
        root: &Path,
    ) -> Vec<String> {
        let mut collected = Vec::new();
        while let Some(entry) = entries.recv().await {
            collected.push(entry);
        }
        rel_paths(collected.into_iter(), root)
    }

    #[tokio::test]
    async fn stream_yields_the_same_entries_as_walk_dir() {
        let tmp = tmp_dir(&["keep.txt", "src/nested/deep.rs", ".hidden/x.txt"]);
        let root = tmp.path();
        assert_eq!(
            stream_rel_paths(walk_dir_stream(root), root).await,
            files(root)
        );
        assert_eq!(
            stream_rel_paths(walk_all_stream(root), root).await,
            rel_paths(walk_all(root), root)
        );
    }

    #[tokio::test]
    async fn stream_ends_after_the_last_entry() {
        let tmp = tmp_dir(&["keep.txt"]);
        let mut entries = walk_dir_stream(tmp.path());
        assert!(entries.recv().await.is_some());
        assert!(entries.recv().await.is_none());
        assert!(entries.recv().await.is_none());
    }
}
