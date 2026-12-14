//! Code references for a fact collected during compaction.
use crate::platform::git;
use oven_mem::Memory;
use std::path::{Component, Path};

const KEY: &str = "x-oven-evidence";
const MAX_FILES: usize = 8;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Evidence {
    pub commit: String,
    pub files: Vec<String>,
}

fn valid_file(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 512
        && !path.contains(['\0', '\\', '\n', '\r'])
        && Path::new(path)
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
}

impl Evidence {
    pub(super) async fn attach(root: &Path, memory: &mut Memory, files: Vec<String>) {
        let mut paths: Vec<_> = files
            .into_iter()
            .filter(|p| valid_file(p))
            .take(MAX_FILES)
            .collect();
        paths.sort();
        paths.dedup();
        let Some((commit, files)) = git::tracked_files(root, paths).await else {
            return;
        };
        if let Ok(value) = serde_yaml::to_value(Self { commit, files }) {
            memory.metadata.extra.insert(KEY.into(), value);
        }
    }

    pub fn from_note(note: &Memory) -> Option<Self> {
        let value = note.metadata.extra.get(KEY)?;
        let e: Self = serde_yaml::from_value(value.clone()).ok()?;
        (matches!(e.commit.len(), 40 | 64)
            && e.commit.bytes().all(|b| b.is_ascii_hexdigit())
            && (1..=MAX_FILES).contains(&e.files.len())
            && e.files.iter().all(|p| valid_file(p)))
        .then_some(e)
    }

    /// None means Git could not compare the reference, not that the code is unchanged.
    pub async fn changed(&self, root: &Path) -> Option<bool> {
        git::changed(root, &self.commit, &self.files).await
    }
}

#[cfg(test)]
mod tests {
    use super::Evidence;
    use oven_mem::{MemoryId, MemoryScope};
    use std::{fs, process::Command};

    #[tokio::test]
    async fn tracks_only_project_files_and_detects_code_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let run = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .current_dir(root)
                    .args([
                        "-c",
                        "user.name=Test",
                        "-c",
                        "user.email=test@example.org",
                        "-c",
                        "commit.gpgsign=false",
                        "-c",
                        "core.hooksPath=none"
                    ])
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            )
        };
        run(&["init", "-q"]);
        fs::write(root.join("示例 文件"), "v1").unwrap();
        run(&["add", "."]);
        run(&["commit", "-qm", "base"]);
        let mut note = oven_mem::parse(
            MemoryId::new("decision").unwrap(),
            MemoryScope::Workspace,
            "---\ntype: fact\ndescription: test\n---\nbody",
        )
        .unwrap();
        Evidence::attach(
            root,
            &mut note,
            vec![
                "示例 文件".into(),
                "../outside".into(),
                "missing".into(),
                "*".into(),
            ],
        )
        .await;
        let raw = oven_mem::render(&note).unwrap();
        let saved = oven_mem::parse(note.id, note.scope, &raw).unwrap();
        let e = Evidence::from_note(&saved).unwrap();
        assert_eq!(e.files, ["示例 文件"]);
        assert_eq!(e.changed(root).await, Some(false));
        fs::write(root.join("示例 文件"), "v2").unwrap();
        assert_eq!(e.changed(root).await, Some(true));
        run(&["commit", "-qam", "new"]);
        assert_eq!(e.changed(root).await, Some(true));
    }
}
