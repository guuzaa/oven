use super::*;
use std::os::windows::{
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle,
};

pub(super) fn identity(file: &File) -> io::Result<(String, u64)> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the borrowed handle remains open and info is a writable buffer.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        format!(
            "{}:{}:{}",
            info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
        ),
        info.nNumberOfLinks.into(),
    ))
}

// Holding each ancestor without FILE_SHARE_DELETE prevents path replacement.
pub(super) struct Directory {
    pub file: File,
    path: PathBuf,
    parents: Vec<File>,
}
fn open(path: &Path, dir: bool) -> io::Result<File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(if dir {
            FILE_SHARE_READ | FILE_SHARE_WRITE
        } else {
            7
        })
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let meta = file.metadata()?;
    if meta.is_dir() != dir || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(denied());
    }
    Ok(file)
}
impl Directory {
    pub fn root(path: &Path) -> io::Result<Self> {
        Ok(Self {
            file: open(path, true)?,
            path: path.into(),
            parents: vec![],
        })
    }
    pub fn child(&self, name: &OsStr, create: bool) -> io::Result<Self> {
        let path = self.path.join(name);
        if create && !path.try_exists()? {
            fs::create_dir(&path)?;
        }
        let mut child = Self::root(&path)?;
        child.parents = self
            .parents
            .iter()
            .map(File::try_clone)
            .collect::<io::Result<_>>()?;
        child.parents.push(self.file.try_clone()?);
        Ok(child)
    }
    pub fn open_file(&self, name: &OsStr, _shared_asset: bool) -> io::Result<File> {
        open(&self.path.join(name), false)
    }
    pub fn exists(&self, name: &str) -> bool {
        self.path.join(name).symlink_metadata().is_ok()
    }
    pub fn names(&self) -> io::Result<Vec<(OsString, bool)>> {
        fs::read_dir(&self.path)?
            .map(|e| {
                let e = e?;
                Ok((e.file_name(), e.file_type()?.is_dir()))
            })
            .collect()
    }
    pub fn publish(
        &self,
        name: &OsStr,
        replace: bool,
        _: bool,
        write: impl FnOnce(&File) -> io::Result<()>,
    ) -> io::Result<()> {
        let tmp = tempfile::NamedTempFile::new_in(&self.path)?;
        write(tmp.as_file())?;
        let path = self.path.join(name);
        if replace {
            tmp.persist(path)
        } else {
            tmp.persist_noclobber(path)
        }
        .map_err(|e| e.error)?;
        Ok(())
    }
}
