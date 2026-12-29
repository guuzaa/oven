//! One path policy for host operations, staging and import. No link traversal.
use sha2::{Digest, Sha256};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};
use tokio_util::sync::CancellationToken;

#[cfg(unix)]
#[path = "unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
use platform::{Directory, identity};
mod project;
pub use project::{ProjectRecord, ProjectWriteLock};

pub fn protected(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return true;
    };
    let n = name.to_lowercase();
    // Oven can store traces in a custom directory inside the project.
    // Match the writer's run IDs, including the pending file and locked
    // marker, before opening anything. Keep ordinary project lockfiles.
    let trace = n.rsplit_once('.').is_some_and(|(id, ext)| {
        matches!(ext, "jsonl" | "lock" | "pending")
            && id.len() == 12
            && id.bytes().all(|byte| byte.is_ascii_hexdigit())
    });
    trace
        || n == ".prune.lock"
        || n.contains(['\\', ':'])
        || n.ends_with(['.', ' '])
        || n.contains('~')
        || matches!(
            n.as_str(),
            ".git"
                | ".gitmodules"
                | ".gitconfig"
                | ".git-credentials"
                | ".oven"
                | ".oven.toml"
                | ".ssh"
                | ".aws"
                | ".gnupg"
                | ".kube"
                | ".npmrc"
                | ".netrc"
                | ".pypirc"
                | ".docker"
                | ".config"
                | "credentials"
                | "credentials.toml"
                | "auth.json"
                | "id_rsa"
                | "id_dsa"
                | "id_ecdsa"
                | "id_ed25519"
                | "authorized_keys"
                | ".env"
                | ".envrc"
        )
        || n.starts_with(".env.")
        || [".pem", ".key", ".p12", ".pfx", ".jks", ".kdbx"]
            .iter()
            .any(|s| n.ends_with(s))
}

fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "protected or unsafe workspace path",
    )
}
fn check(rel: &Path) -> io::Result<()> {
    for component in rel.components() {
        match component {
            Component::CurDir => (),
            Component::Normal(name) if !protected(name) => (),
            _ => return Err(denied()),
        }
    }
    Ok(())
}
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Clone, Debug)]
pub struct Root {
    path: PathBuf,
    id: String,
}

pub struct Entry {
    pub relative: PathBuf,
    pub directory: bool,
}
#[derive(Default)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub omitted: usize,
    pub unsafe_entries: usize,
}

pub struct Expected<'a> {
    pub version: Option<&'a str>,
    pub identity: Option<&'a str>,
    pub create: bool,
    pub executable: bool,
}

pub fn file_id(file: &File) -> io::Result<String> {
    identity(file).map(|i| i.0)
}

impl Root {
    pub fn new(path: &Path) -> io::Result<Self> {
        let path = path.canonicalize()?;
        if path
            .components()
            .any(|part| matches!(part,Component::Normal(name) if protected(name)))
        {
            return Err(denied());
        }
        Self::from_directory(path)
    }

    fn from_directory(path: PathBuf) -> io::Result<Self> {
        let dir = Directory::root(&path)?;
        Ok(Self {
            path,
            id: project::directory_id(&dir.file)?,
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Compare the original directory identity as well as the canonical
    /// location. Re-resolve the caller's path to catch retargeted aliases.
    pub fn still_at(&self, path: &Path) -> bool {
        Self::new(path).is_ok_and(|other| self.id == other.id && self.path == other.path)
    }

    fn directory(&self, relative: &Path, create: bool) -> io::Result<Directory> {
        check(relative)?;
        let mut dir = Directory::root(&self.path)?;
        if project::directory_id(&dir.file)? != self.id {
            return Err(denied());
        }
        // Also exclude Git metadata directories with a custom name, including
        // worktree common directories mounted inside the workspace.
        dir.reject_git()?;
        for part in relative.components() {
            if let Component::Normal(name) = part {
                dir = dir.child(name, create)?;
                dir.reject_git()?;
            }
        }
        Ok(dir)
    }

    /// The session store shares immutable images between archives via hard
    /// links. Allow that only for a verified content-addressed asset, never
    /// for a workspace read. Do not expose a handle or unverified bytes.
    pub fn session_image(
        store: &Path,
        relative: &Path,
        id: &str,
        size: usize,
    ) -> io::Result<Vec<u8>> {
        check(relative)?;
        let parent = relative.parent().ok_or_else(denied)?;
        let name = relative.file_name().ok_or_else(denied)?;
        if parent.components().count() != 1
            || parent.extension() != Some(OsStr::new("assets"))
            || id.len() != 64
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || relative.file_stem() != Some(OsStr::new(id))
            || size > 10 * 1024 * 1024
            || !matches!(
                relative.extension().and_then(OsStr::to_str),
                Some("png" | "jpg")
            )
        {
            return Err(denied());
        }
        let root = Self::from_directory(store.canonicalize()?)?;
        let dir = root.directory(parent, false)?;
        let file = dir.open_file(name, true)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() != size as u64 {
            return Err(denied());
        }
        let mut bytes = Vec::new();
        file.take(size as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() != size || digest(&bytes) != id {
            return Err(denied());
        }
        Ok(bytes)
    }

    /// Dedicated bootstrap read. Never accepts a tool-supplied path.
    pub fn project_config(&self) -> io::Result<File> {
        self.directory(Path::new(""), false)?
            .regular(OsStr::new(".oven.toml"))
    }

    pub fn open(&self, relative: &Path) -> io::Result<File> {
        check(relative)?;
        let name = relative.file_name().ok_or_else(denied)?;
        let parent = self.directory(relative.parent().ok_or_else(denied)?, false)?;
        parent.regular(name)
    }

    pub fn metadata(&self, relative: &Path) -> io::Result<fs::Metadata> {
        if let Ok(dir) = self.directory(relative, false) {
            return dir.file.metadata();
        }
        self.open(relative)?.metadata()
    }

    pub fn list(
        &self,
        relative: &Path,
        recursive: bool,
        cancel: &CancellationToken,
    ) -> io::Result<Listing> {
        let mut result = Listing::default();
        let mut pending = vec![relative.to_owned()];
        while let Some(base) = pending.pop() {
            let dir = self.directory(&base, false)?;
            for (name, is_dir) in dir.names()? {
                if cancel.is_cancelled() {
                    return Err(io::Error::other("cancelled"));
                }
                if result.entries.len() + result.omitted >= 100_000 {
                    return Err(io::Error::other("workspace entry limit exceeded"));
                }
                let path = base.join(&name);
                if protected(&name) {
                    result.omitted += 1;
                    result.unsafe_entries += 1;
                    continue;
                }
                if recursive
                    && is_dir
                    && matches!(
                        name.to_str(),
                        Some("target" | "node_modules" | "__pycache__" | ".venv")
                    )
                {
                    result.omitted += 1;
                    continue;
                }
                let safe = if is_dir {
                    dir.child(&name, false).and_then(|child| child.reject_git())
                } else {
                    dir.regular(&name).map(drop)
                };
                if safe.is_err() {
                    result.unsafe_entries += 1;
                    result.omitted += 1;
                    continue;
                }
                if recursive && is_dir {
                    pending.push(path.clone());
                }
                result.entries.push(Entry {
                    relative: path,
                    directory: is_dir,
                });
            }
        }
        Ok(result)
    }

    /// Reopen the parent by identity and verify the base version under the
    /// same publication lock as other restricted writers. Never edit in place.
    pub fn write(
        &self,
        relative: &Path,
        bytes: &[u8],
        expected: Expected<'_>,
        cancel: &CancellationToken,
    ) -> io::Result<()> {
        static PUBLISH: Mutex<()> = Mutex::new(());
        let _guard = PUBLISH
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        check(relative)?;
        if cancel.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        let base = relative.parent().ok_or_else(denied)?;
        let name = relative.file_name().ok_or_else(denied)?;
        let dir = self.directory(base, expected.version.is_none())?;
        let current = match dir.regular(name) {
            Ok(file) if !expected.create => Some(file),
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "file already exists",
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound && expected.version.is_none() => None,
            Err(e) => return Err(e),
        };
        if let Some(file) = &current {
            if file.metadata()?.permissions().readonly() {
                return Err(denied());
            }
            if let Some(id) = expected.identity
                && file_id(file)? != id
            {
                return Err(io::Error::other("file identity changed"));
            }
            if let Some(version) = expected.version {
                let mut hash = Sha256::new();
                io::copy(&mut file.take(512 * 1024 * 1024 + 1), &mut hash)?;
                if format!("{:x}", hash.finalize()) != version {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "file changed since read",
                    ));
                }
            }
        }
        dir.publish(name, current.is_some(), expected.executable, |mut tmp| {
            tmp.write_all(bytes)?;
            if let Some(old) = &current {
                let permissions = old.metadata()?.permissions();
                #[cfg(unix)]
                let permissions = {
                    use std::os::unix::fs::PermissionsExt;
                    fs::Permissions::from_mode(permissions.mode() & 0o777)
                };
                tmp.set_permissions(permissions)?;
                if file_id(&dir.regular(name)?)? != file_id(old)? {
                    return Err(denied());
                }
            }
            if cancel.is_cancelled()
                || file_id(&self.directory(base, false)?.file)? != file_id(&dir.file)?
            {
                return Err(io::Error::other("cancelled or parent changed"));
            }
            // MoveFileExW may deny replacement while the destination is
            // open. Hold the directory handles across the rename, and the
            // file handle through the last identity check only.
            #[cfg(windows)]
            drop(current);
            Ok(())
        })
    }
}

impl Directory {
    fn reject_git(&self) -> io::Result<()> {
        if self.exists("HEAD")
            && (self.exists("objects") || self.exists("commondir") || self.exists("refs"))
        {
            return Err(denied());
        }
        Ok(())
    }
    fn regular(&self, name: &OsStr) -> io::Result<File> {
        let file = self.open_file(name, false)?;
        if !file.metadata()?.is_file() || identity(&file)?.1 != 1 {
            return Err(denied());
        }
        Ok(file)
    }
}
