use crate::files::{Expected, Root, digest, file_id};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;

const LIMIT: u64 = 256 * 1024 * 1024;
type Versions = BTreeMap<PathBuf, (String, String)>;

pub(crate) struct Stage {
    _private: tempfile::TempDir,
    pub work: Root,
    pub home: PathBuf,
    pub tmp: PathBuf,
    before: Versions,
}

fn executable(file: &fs::File) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        false
    }
}

fn read(file: &fs::File, remaining: &mut u64) -> io::Result<Vec<u8>> {
    let mut bytes = vec![];
    file.take(*remaining + 1).read_to_end(&mut bytes)?;
    *remaining = remaining
        .checked_sub(bytes.len() as u64)
        .ok_or_else(|| io::Error::other("MXC workspace exceeds 256 MiB"))?;
    Ok(bytes)
}

impl Stage {
    pub fn empty() -> io::Result<Self> {
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let private = builder.prefix("oven-mxc-").tempdir()?;
        let base = private.path().canonicalize()?;
        let make = |name: &str| -> io::Result<PathBuf> {
            let path = base.join(name);
            fs::create_dir(&path)?;
            Ok(path)
        };
        Ok(Self {
            work: Root::new(&make("workspace")?)?,
            home: make("home")?,
            tmp: make("tmp")?,
            before: Versions::new(),
            _private: private,
        })
    }

    pub fn prepare(source: &Root, cancel: &CancellationToken) -> io::Result<Self> {
        let mut stage = Self::empty()?;
        if stage.work.path().starts_with(source.path()) {
            return Err(io::Error::other("private staging area overlaps workspace"));
        }
        let mut remaining = LIMIT;
        for item in source.list(Path::new(""), true, cancel)?.entries {
            if cancel.is_cancelled() {
                return Err(io::Error::other("cancelled"));
            }
            let path = stage.work.path().join(&item.relative);
            if item.directory {
                fs::create_dir(&path)?;
            } else {
                let input = source.open(&item.relative)?;
                let data = read(&input, &mut remaining)?;
                let mut output = fs::File::create_new(path)?;
                output.write_all(&data)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = 0o600 | (u32::from(executable(&input)) << 6);
                    output.set_permissions(fs::Permissions::from_mode(mode))?;
                }
                stage
                    .before
                    .insert(item.relative, (digest(&data), file_id(&input)?));
            }
        }
        Ok(stage)
    }

    // Read from untrusted output only after MXC reaps the process tree.
    // Preflight the complete set, then revalidate every destination on write.
    pub fn publish(mut self, dest: &Root, cancel: &CancellationToken) -> io::Result<()> {
        let mut remaining = LIMIT;
        let mut changes = vec![];
        let listing = self.work.list(Path::new(""), true, cancel)?;
        if listing.unsafe_entries != 0 {
            return Err(io::Error::other(
                "MXC output includes protected or unsafe paths; no changes published",
            ));
        }
        let mut check_budget = LIMIT;
        for item in listing.entries.into_iter().filter(|e| !e.directory) {
            if cancel.is_cancelled() {
                return Err(io::Error::other("cancelled"));
            }
            let path = item.relative;
            let file = self.work.open(&path)?;
            let data = read(&file, &mut remaining)?;
            let before = self.before.remove(&path);
            if let Some((version, id)) = &before {
                if digest(&data) == *version {
                    continue;
                }
                let original = dest.open(&path)?;
                if file_id(&original)? != *id
                    || digest(&read(&original, &mut check_budget)?) != *version
                {
                    return Err(io::Error::other(format!(
                        "MXC publication conflict: {}",
                        path.display()
                    )));
                }
            } else {
                match dest.metadata(&path) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    _ => {
                        return Err(io::Error::other(format!(
                            "MXC unsafe or existing destination: {}",
                            path.display()
                        )));
                    }
                }
            }
            changes.push((path, before, data, executable(&file)));
        }
        if !self.before.is_empty() {
            return Err(io::Error::other(
                "MXC preview does not publish deletions, renames or replaced links; no changes published",
            ));
        }
        for (index, (path, before, data, executable)) in changes.iter().enumerate() {
            dest.write(
                path,
                data,
                Expected {
                    version: before.as_ref().map(|(v, _)| v.as_str()),
                    identity: before.as_ref().map(|(_, i)| i.as_str()),
                    create: before.is_none(),
                    executable: *executable,
                },
                cancel,
            )
            .map_err(|e| {
                io::Error::other(format!(
                    "MXC published {index}/{} files; stopped at {}: {e}",
                    changes.len(),
                    path.display()
                ))
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_trace_is_excluded_before_staging_even_with_a_live_lock() {
        let dir = tempfile::tempdir().unwrap();
        let root = Root::new(dir.path()).unwrap();
        let token = CancellationToken::new();
        let traces = dir.path().join("traces/runs");
        fs::create_dir_all(&traces).unwrap();
        let marker = fs::File::create(traces.join("012345abcdef.lock")).unwrap();
        marker.lock().unwrap();
        fs::write(traces.join("012345abcdef.jsonl"), "private").unwrap();
        fs::write(dir.path().join("Cargo.lock"), "ordinary").unwrap();
        let stage = Stage::prepare(&root, &token).unwrap();
        let work = stage.work.path();
        assert_eq!(fs::read(work.join("Cargo.lock")).unwrap(), b"ordinary");
        assert!(
            !work
                .join("traces/runs/012345abcdef.lock")
                .try_exists()
                .unwrap()
        );
        assert!(
            !work
                .join("traces/runs/012345abcdef.jsonl")
                .try_exists()
                .unwrap()
        );
        fs::write(work.join("proof"), "ok").unwrap();
        stage.publish(&root, &token).unwrap();
        assert_eq!(fs::read(dir.path().join("proof")).unwrap(), b"ok");
    }

    #[test]
    fn concurrent_changes_and_deletions_fail_before_publication() {
        let dir = tempfile::tempdir().unwrap();
        let root = Root::new(dir.path()).unwrap();
        let token = CancellationToken::new();
        for remove in [false, true] {
            fs::write(dir.path().join("z"), "old").unwrap();
            let stage = Stage::prepare(&root, &token).unwrap();
            fs::write(stage.work.path().join("a"), "new").unwrap();
            let path = stage.work.path().join("z");
            if remove {
                fs::remove_file(path).unwrap();
            } else {
                fs::write(path, "change").unwrap();
                fs::write(dir.path().join("z"), "concurrent").unwrap();
            }
            assert!(stage.publish(&root, &token).is_err());
            assert!(!dir.path().join("a").exists());
            let expected = if remove { "old" } else { "concurrent" };
            assert_eq!(fs::read_to_string(dir.path().join("z")).unwrap(), expected);
        }
    }
}
