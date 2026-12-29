use std::{
    ffi::OsStr,
    fs::File,
    io::{self, ErrorKind, Write},
    path::Path,
    time::UNIX_EPOCH,
};

use super::{Directory, Root, denied, digest, file_id};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

const STORE: &str = "project-trust-v1";
const LOCK: &str = ".updates";

#[cfg(unix)]
fn check_owner(file: &File) -> io::Result<()> {
    let meta = file.metadata()?;
    if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o022 != 0 {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "project preferences must be owned and writable only by the current user",
        ));
    }
    Ok(())
}

/// File IDs may be recycled after deletion. Also compare birth time on
/// filesystems that expose it, never modification time or directory contents.
pub(super) fn directory_id(file: &File) -> io::Result<String> {
    let mut id = file_id(file)?;
    if let Ok(created) = file.metadata()?.created()
        && let Ok(time) = created.duration_since(UNIX_EPOCH)
    {
        id.push(':');
        id.push_str(&time.as_nanos().to_string());
    }
    Ok(id)
}

/// A single user preference, never a path provided by a workspace tool.
pub struct ProjectRecord {
    directory: Directory,
    name: String,
    binding: String,
}

impl Root {
    pub fn project_record(&self, home: &Path, create: bool) -> io::Result<ProjectRecord> {
        if !home.is_absolute() {
            return Err(denied());
        }
        let home = Directory::root(&home.canonicalize()?)?;
        let oven = home.child(OsStr::new(".oven"), create)?;
        #[cfg(unix)]
        check_owner(&oven.file)?;
        let directory = oven.child(OsStr::new(STORE), create)?;
        #[cfg(unix)]
        check_owner(&directory.file)?;
        let path = self.path.to_str().ok_or_else(denied)?;
        Ok(ProjectRecord {
            directory,
            name: digest(path.as_bytes()),
            binding: digest(format!("{path}\0{}", self.id).as_bytes()),
        })
    }
}

impl ProjectRecord {
    /// The record itself is replaced atomically, so writers serialize on a
    /// separate, stable file. Readers never need to wait for a user edit.
    pub fn write_lock(&self) -> io::Result<File> {
        let name = OsStr::new(LOCK);
        let lock = match self.directory.regular(name) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                if let Err(error) = self.directory.publish(name, false, false, |_| Ok(()))
                    && error.kind() != ErrorKind::AlreadyExists
                {
                    return Err(error);
                }
                self.directory.regular(name)?
            }
            result => result?,
        };
        #[cfg(unix)]
        check_owner(&lock)?;
        lock.try_lock()?;
        Ok(lock)
    }

    pub fn binding(&self) -> &str {
        &self.binding
    }

    pub fn read(&self) -> io::Result<File> {
        let file = self.directory.regular(OsStr::new(&self.name))?;
        #[cfg(unix)]
        check_owner(&file)?;
        Ok(file)
    }

    pub fn replace(&self, bytes: &[u8]) -> io::Result<()> {
        if let Err(error) = self.read()
            && error.kind() != ErrorKind::NotFound
        {
            return Err(error);
        }
        self.directory
            .publish(OsStr::new(&self.name), true, false, |mut file| {
                file.write_all(bytes)?;
                file.sync_all()
            })
    }
}
