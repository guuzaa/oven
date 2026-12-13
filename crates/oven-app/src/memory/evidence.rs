//! Code references for a fact collected during compaction.
use super::*;
use std::{path::Component, time::Duration};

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

async fn git(root: &Path, args: &[&str], paths: &[String]) -> Option<std::process::Output> {
    let mut cmd = tokio::process::Command::new("git");
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.current_dir(root)
        .kill_on_drop(true)
        .arg("--literal-pathspecs")
        .args(args);
    if !paths.is_empty() {
        cmd.arg("--").args(paths);
    }
    tokio::time::timeout(Duration::from_secs(2), cmd.output())
        .await
        .ok()?
        .ok()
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
        if paths.is_empty() {
            return;
        }
        let Some(output) = git(root, &["rev-parse", "--verify", "HEAD"], &[])
            .await
            .filter(|o| o.status.success())
        else {
            return;
        };
        let commit = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let Some(tracked) = git(root, &["ls-tree", "-z", &commit], &paths)
            .await
            .filter(|o| o.status.success())
        else {
            return;
        };
        paths.retain(|p| {
            tracked.stdout.split(|b| *b == 0).any(|s| {
                s.starts_with(b"100") && s.splitn(2, |b| *b == b'\t').nth(1) == Some(p.as_bytes())
            })
        });
        if paths.is_empty() {
            return;
        }
        if let Ok(value) = serde_yaml::to_value(Self {
            commit,
            files: paths,
        }) {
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
        let result = git(
            root,
            &[
                "diff",
                "--quiet",
                "--no-ext-diff",
                "--no-textconv",
                &self.commit,
            ],
            &self.files,
        )
        .await?;
        match result.status.code()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn tracks_only_project_files_and_detects_code_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let run = |args: &[&str]| {
            assert!(
                std::process::Command::new("git")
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
        std::fs::write(root.join("示例 文件"), "v1").unwrap();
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
        std::fs::write(root.join("示例 文件"), "v2").unwrap();
        assert_eq!(e.changed(root).await, Some(true));
        run(&["commit", "-qam", "new"]);
        assert_eq!(e.changed(root).await, Some(true));
    }
}
