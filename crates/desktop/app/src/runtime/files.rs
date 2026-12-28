use crate::i18n::{Key, error::Localized};
use anyhow::{Result, ensure};
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
};

pub const TEXT_LIMIT: usize = 256 * 1024;

pub fn check_text(bytes: &[u8]) -> Result<()> {
    ensure!(bytes.len() <= TEXT_LIMIT, Localized(Key::FileTooLarge));
    ensure!(!bytes.contains(&0), Localized(Key::TextFilesOnly));
    Ok(())
}

pub(super) fn plain(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT also covers directory junctions.
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

pub fn read(path: &Path) -> Result<String> {
    ensure!(path.metadata()?.is_file(), Localized(Key::RegularFileOnly));
    read_handle(File::open(path)?)
}

pub fn read_handle(file: File) -> Result<String> {
    let mut bytes = Vec::new();
    file.take((TEXT_LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    check_text(&bytes)?;
    Ok(String::from_utf8(bytes).map_err(|_| Localized(Key::TextFilesOnly))?)
}
