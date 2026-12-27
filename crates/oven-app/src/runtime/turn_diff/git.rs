//! Read-only discovery. Git paths are repository-relative even in a nested project.
mod ignored;
mod index;
mod originals;
use super::MAX_PATHS;
use ignored::Ignored;
use index::{Attributes, Index};
use oven_proto::Incomplete;
use std::{
    collections::{BTreeSet, HashMap},
    io,
    path::Path,
    process::Stdio,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

const MAX_OUTPUT: usize = 4 * 1024 * 1024;
const MAX_BLOBS: usize = 32 * 1024 * 1024;

#[derive(PartialEq)]
struct Repository {
    prefix: String,
    directory: String,
    created: Option<std::time::SystemTime>,
}

pub(super) struct Status {
    repo: Repository,
    head: Option<String>,
    pub paths: BTreeSet<String>,
    ignored: Ignored,
    attributes: HashMap<String, Attributes>,
    autocrlf: bool,
    pub precompose: bool,
    pub incomplete: Option<Incomplete>,
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

async fn bool_config(root: &Path, key: &str) -> io::Result<bool> {
    let value = run(
        root,
        &["config", "--bool", "--default=false", "--get", key],
        &[],
        MAX_OUTPUT,
    )
    .await?;
    Ok(value.trim_ascii() == b"true")
}

async fn run(root: &Path, args: &[&str], input: &[u8], limit: usize) -> io::Result<Vec<u8>> {
    let mut git = Command::new("git");
    #[cfg(windows)]
    git.creation_flags(0x08000000);
    let mut child = git
        .current_dir(root)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(args)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap().take(limit as u64 + 1);
    let mut bytes = Vec::new();
    tokio::try_join!(
        async move {
            stdin.write_all(input).await?;
            stdin.shutdown().await
        },
        async {
            stdout.read_to_end(&mut bytes).await?;
            if bytes.len() > limit {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            Ok(())
        }
    )?;
    if !child.wait().await?.success() {
        return Err(invalid());
    }
    Ok(bytes)
}

impl Status {
    pub fn exclude(&mut self, dirs: &[std::path::PathBuf]) {
        self.paths
            .retain(|p| !dirs.iter().any(|dir| Path::new(p).starts_with(dir)));
    }

    pub async fn scan(root: &Path, baseline: bool) -> io::Result<Self> {
        let deadline = std::time::Instant::now() + super::TIME_LIMIT;
        let (location, (records, ignored), mut index, check_names, sparse, precompose, mut crlf) =
            tokio::try_join!(
                run(
                    root,
                    &["rev-parse", "--show-prefix", "--absolute-git-dir"],
                    &[],
                    MAX_OUTPUT
                ),
                Ignored::scan(root, baseline, MAX_OUTPUT),
                Index::scan(root, baseline),
                async {
                    // These platforms can resolve both spellings even when the
                    // repository overrides Git's case detection.
                    if cfg!(any(windows, target_os = "macos")) {
                        Ok(true)
                    } else {
                        bool_config(root, "core.ignorecase").await
                    }
                },
                bool_config(root, "core.sparseCheckout"),
                async {
                    if cfg!(target_os = "macos") {
                        bool_config(root, "core.precomposeunicode").await
                    } else {
                        Ok(false)
                    }
                },
                async {
                    if baseline {
                        run(
                            root,
                            &["config", "--default=false", "--get", "core.autocrlf"],
                            &[],
                            MAX_OUTPUT,
                        )
                        .await
                    } else {
                        Ok(Vec::new())
                    }
                }
            )?;
        let location = std::str::from_utf8(&location).map_err(|_| invalid())?;
        let (prefix, dir) = location
            .strip_suffix('\n')
            .and_then(|s| s.split_once('\n'))
            .ok_or_else(invalid)?;
        let directory = Path::new(dir);
        let metadata = tokio::fs::metadata(directory).await?;
        if sparse {
            return Err(io::ErrorKind::Unsupported.into());
        }
        crlf.make_ascii_lowercase();
        let mut status = Self {
            repo: Repository {
                prefix: prefix.into(),
                directory: dir.into(),
                created: metadata.created().ok(),
            },
            head: None,
            paths: BTreeSet::new(),
            ignored,
            precompose,
            attributes: std::mem::take(&mut index.attributes),
            autocrlf: matches!(
                crlf.trim_ascii(),
                b"true" | b"yes" | b"on" | b"1" | b"input"
            ),
            incomplete: None,
        };
        index.include_extra(&mut status);
        status.parse_records(&records)?;
        if check_names && !index.tracked.is_empty() {
            let root = root.to_owned();
            let (aliases, incomplete) = tokio::task::spawn_blocking(move || {
                super::snapshot::tracked_aliases(&root, &index.tracked, precompose, deadline)
            })
            .await?;
            status.incomplete = status.incomplete.or(incomplete);
            for path in aliases {
                status.add_relative(path.as_bytes());
            }
        }
        Ok(status)
    }

    fn parse_records(&mut self, records: &[u8]) -> io::Result<()> {
        let mut oid = false;
        for row in records.split(|&b| b == 0) {
            if let Some(id) = row.strip_prefix(b"# branch.oid ") {
                oid = true;
                if id == b"(initial)" {
                    continue;
                }
                if !matches!(id.len(), 40 | 64) || !id.iter().all(u8::is_ascii_hexdigit) {
                    return Err(invalid());
                }
                self.head = Some(String::from_utf8(id.to_vec()).map_err(|_| invalid())?);
                continue;
            }
            let path = match row.first() {
                None | Some(b'#') => continue,
                Some(b'!') => {
                    self.ignored
                        .push(row.get(2..).ok_or_else(invalid)?, &self.repo.prefix)?;
                    continue;
                }
                Some(b'?') => row.get(2..),
                Some(b'1') => row.splitn(9, |&b| b == b' ').nth(8),
                Some(b'u') => row.splitn(11, |&b| b == b' ').nth(10),
                _ => return Err(invalid()),
            };
            self.add(path.ok_or_else(invalid)?)?;
        }
        oid.then_some(()).ok_or_else(invalid)
    }

    fn add(&mut self, path: &[u8]) -> io::Result<()> {
        let relative = path
            .strip_prefix(self.repo.prefix.as_bytes())
            .ok_or_else(invalid)?;
        self.add_relative(relative);
        Ok(())
    }

    fn add_relative(&mut self, path: &[u8]) {
        let Ok(path) = std::str::from_utf8(path) else {
            self.incomplete.get_or_insert(Incomplete::Unsupported);
            return;
        };
        if !crate::session::changes::valid_path(path) {
            self.incomplete.get_or_insert(Incomplete::Unsupported);
        } else if self.paths.len() < MAX_PATHS {
            self.paths.insert(path.into());
        } else if !self.paths.contains(path) {
            self.incomplete = Some(Incomplete::Limit);
        }
    }

    pub async fn include_committed(&mut self, root: &Path, start: &Self) -> io::Result<()> {
        if start.repo != self.repo {
            return Err(invalid());
        }
        let paths = match (&start.head, &self.head) {
            (a, b) if a == b => return Ok(()),
            (Some(a), Some(b)) => {
                run(
                    root,
                    &[
                        "diff-tree",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--no-renames",
                        "--no-commit-id",
                        "--name-only",
                        "--ignore-submodules=all",
                        "-r",
                        "-z",
                        a,
                        b,
                        "--",
                        ".",
                    ],
                    &[],
                    MAX_OUTPUT,
                )
                .await?
            }
            (Some(tree), None) | (None, Some(tree)) => {
                run(
                    root,
                    &[
                        "ls-tree",
                        "-r",
                        "--full-name",
                        "--name-only",
                        "-z",
                        tree,
                        "--",
                        ".",
                    ],
                    &[],
                    MAX_OUTPUT,
                )
                .await?
            }
            _ => return Ok(()),
        };
        for path in paths.split(|&b| b == 0).filter(|p| !p.is_empty()) {
            self.add(path)?;
        }
        Ok(())
    }
}
