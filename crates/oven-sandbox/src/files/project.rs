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

/// Serializes a project preference change through its verification read.
#[must_use = "keep the lock until the project preference update is complete"]
pub struct ProjectWriteLock(File);

impl Drop for ProjectWriteLock {
    fn drop(&mut self) {
        // A concurrent fork can keep the same open file description alive
        // until exec. Closing our descriptor alone would leave it locked.
        let _ = self.0.unlock();
    }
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
    pub fn write_lock(&self) -> io::Result<ProjectWriteLock> {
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
        Ok(ProjectWriteLock(lock))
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

#[cfg(all(unix, test))]
#[test]
fn project_lock_ends_with_the_writer_even_if_a_child_inherits_the_descriptor() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let record = Root::new(workspace.path())
        .unwrap()
        .project_record(home.path(), true)
        .unwrap();
    let writer = record.write_lock().unwrap();
    // dup and fork both share the underlying open file description.
    let inherited = writer.0.try_clone().unwrap();
    let assert_busy = || {
        assert!(matches!(record.write_lock(), Err(e) if e.kind() == ErrorKind::WouldBlock));
    };
    assert_busy();
    assert_busy(); // A failed attempt must not unlock the current writer.
    drop(writer);
    let next = record.write_lock().unwrap();
    drop(inherited);
    assert_busy();
    drop(next);
    assert!(record.write_lock().is_ok());
}
