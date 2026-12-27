use super::super::snapshot::{Content, Files};
use super::{invalid, run};
use oven_proto::Incomplete;
use std::{io, ops::Bound, path::Path};

// Keep ignored names in a single NUL-delimited buffer, bounded by Git's
// output limit. They do not consume slots in the set of files to read.
#[derive(Default)]
pub(super) struct Ignored {
    names: String,
    overflow: bool,
    root_ignored: bool,
}

async fn status(root: &Path, ignored: &str, limit: usize) -> io::Result<Vec<u8>> {
    run(
        root,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--no-ahead-behind",
            "-z",
            "--no-renames",
            "-uall",
            ignored,
            "--ignore-submodules=all",
            "--",
            ".",
        ],
        &[],
        limit,
    )
    .await
}

impl Ignored {
    pub async fn scan(root: &Path, baseline: bool, limit: usize) -> io::Result<(Vec<u8>, Self)> {
        let mut ignored = Self::default();
        if baseline {
            match status(root, "--ignored=matching", limit).await {
                Ok(records) => return Ok((records, ignored)),
                Err(e) if e.kind() == io::ErrorKind::FileTooLarge => ignored.overflow = true,
                Err(e) => return Err(e),
            }
        }
        Ok((status(root, "--ignored=no", limit).await?, ignored))
    }

    pub fn push(&mut self, raw: &[u8], prefix: &str) -> io::Result<()> {
        if let Ok(name) = std::str::from_utf8(raw) {
            let name = name.strip_prefix(prefix).ok_or_else(invalid)?;
            if name.is_empty() {
                self.root_ignored = true;
                return Ok(());
            }
            self.names.push_str(name);
            self.names.push('\0');
        }
        Ok(())
    }

    pub fn mask_additions(&self, originals: &mut Files) {
        if !originals.values().any(|v| matches!(v, Content::Missing)) {
            return;
        }
        if self.overflow || self.root_ignored {
            let reason = if self.overflow {
                Incomplete::Limit
            } else {
                Incomplete::Unsupported
            };
            for value in originals.values_mut() {
                if matches!(value, Content::Missing) {
                    *value = Content::Unknown(reason);
                }
            }
            return;
        }
        for name in self.names.split_terminator('\0') {
            if name.ends_with('/') {
                let range = (Bound::Included(name), Bound::Unbounded);
                for (_, value) in originals
                    .range_mut::<str, _>(range)
                    .take_while(|(p, _)| p.starts_with(name))
                {
                    mask(value);
                }
            } else if let Some(value) = originals.get_mut(name) {
                mask(value);
            }
        }
    }
}

fn mask(value: &mut Content) {
    if matches!(value, Content::Missing) {
        *value = Content::Unknown(Incomplete::Unsupported);
    }
}

#[cfg(test)]
mod tests {
    use super::{Content, Files, Ignored, Incomplete};
    use crate::runtime::turn_diff::snapshot::Budget;
    use std::{fs, process::Command};

    #[tokio::test]
    async fn status_overflow_retries_without_ignored_and_keeps_known_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(
            Command::new("git")
                .current_dir(root)
                .args(["init", "-q"])
                .status()
                .unwrap()
                .success()
        );
        fs::write(root.join(".gitignore"), "*.log\n").unwrap();
        fs::write(root.join("visible"), "local").unwrap();
        for i in 0..30 {
            fs::write(root.join(format!("ignored-{i}.log")), "").unwrap();
        }
        let (records, ignored) = Ignored::scan(root, true, 256).await.unwrap();
        assert!(ignored.overflow);
        assert!(records.split(|&b| b == 0).any(|row| row == b"? visible"));
        let mut originals = Files::from([
            ("existing".into(), Budget::default().blob(b"old")),
            ("new".into(), Content::Missing),
        ]);
        ignored.mask_additions(&mut originals);
        assert!(matches!(originals["existing"], Content::Known { .. }));
        assert!(matches!(
            originals["new"],
            Content::Unknown(Incomplete::Limit)
        ));
    }
}
