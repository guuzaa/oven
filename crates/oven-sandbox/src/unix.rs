use super::*;
use rustix::fs::{self as at, AtFlags, Dir, FileType, Mode, OFlags};
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

pub(super) fn identity(file: &File) -> io::Result<(String, u64)> {
    let meta = file.metadata()?;
    Ok((format!("{}:{}", meta.dev(), meta.ino()), meta.nlink()))
}
pub(super) struct Directory {
    pub file: File,
}
impl Directory {
    pub fn root(path: &Path) -> io::Result<Self> {
        Ok(Self {
            file: at::open(path, DIRECTORY, Mode::empty())?.into(),
        })
    }
    pub fn child(&self, name: &OsStr, create: bool) -> io::Result<Self> {
        let open = || at::openat(&self.file, name, DIRECTORY, Mode::empty());
        let fd = match open() {
            Err(rustix::io::Errno::NOENT) if create => {
                at::mkdirat(&self.file, name, Mode::from_raw_mode(0o755))?;
                open()?
            }
            result => result?,
        };
        let file = File::from(fd);
        if file.metadata()?.dev() != self.file.metadata()?.dev() {
            return Err(denied());
        }
        Ok(Self { file })
    }
    pub fn open_file(&self, name: &OsStr, shared_asset: bool) -> io::Result<File> {
        let stat = at::statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
            || (!shared_asset && stat.st_nlink != 1)
        {
            return Err(denied());
        }
        Ok(at::openat(
            &self.file,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into())
    }
    pub fn exists(&self, name: &str) -> bool {
        at::statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW).is_ok()
    }
    pub fn names(&self) -> io::Result<Vec<(OsString, bool)>> {
        let mut names = Vec::new();
        for entry in Dir::read_from(&self.file)? {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if !matches!(name, b"." | b"..") {
                names.push((
                    OsStr::from_bytes(name).to_owned(),
                    entry.file_type() == FileType::Directory,
                ));
            }
            if names.len() > 100_000 {
                return Err(io::Error::other("workspace entry limit exceeded"));
            }
        }
        Ok(names)
    }
    pub fn publish(
        &self,
        name: &OsStr,
        replace: bool,
        executable: bool,
        write: impl FnOnce(&File) -> io::Result<()>,
    ) -> io::Result<()> {
        let dir = &self.file;
        let tmp = format!(".oven-publish-{:032x}", rand::random::<u128>());
        let mode = if executable { 0o700 } else { 0o600 };
        let f = File::from(at::openat(
            dir,
            tmp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(mode),
        )?);
        let result = write(&f).and_then(|_| {
            if replace {
                at::renameat(dir, tmp.as_str(), dir, name)?;
            } else {
                at::linkat(dir, tmp.as_str(), dir, name, AtFlags::empty())?;
            }
            Ok(())
        });
        if !replace || result.is_err() {
            let _ = at::unlinkat(dir, tmp.as_str(), AtFlags::empty());
        }
        result
    }
}
