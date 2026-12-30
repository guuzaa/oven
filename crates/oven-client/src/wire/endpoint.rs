use super::{Stream, directory, runtime_directory};
use anyhow::Result;
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

fn denied() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "Unsafe Oven runtime entry")
}

fn optional(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

pub(super) fn check_schedules(dir: &Path) -> io::Result<()> {
    for name in [
        "state.db",
        "state.db-wal",
        "state.db-shm",
        "state.db-journal",
        "schedules.json",
    ] {
        optional(check_file(&dir.join(name)))?;
    }
    Ok(())
}

/// Only replace an absent entry or the expected kind of stale server record.
pub fn checked_entry(name: &str) -> Result<PathBuf> {
    let path = runtime_directory(false)?.join(name);
    let check = match name {
        "pid" => check_file(&path),
        #[cfg(unix)]
        "sessions" | "desktop" => socket_id(&path).map(|_| ()),
        #[cfg(windows)]
        "sessions" | "desktop" => check_file(&path),
        _ => return Err(denied().into()),
    };
    optional(check)?;
    Ok(path)
}

/// A replacement at the same pathname must survive the original owner's exit.
#[derive(PartialEq)]
pub struct PublishedEntry {
    name: &'static str,
    path: PathBuf,
    id: Identity,
}

#[derive(PartialEq)]
enum Identity {
    #[cfg(unix)]
    Socket((u64, u64)),
    Record {
        file: String,
        created: Option<std::time::SystemTime>,
        contents: Vec<u8>,
    },
}

impl PublishedEntry {
    pub fn capture(name: &'static str) -> Result<Self> {
        use std::io::Read;
        let path = checked_entry(name)?;
        let id = match name {
            #[cfg(unix)]
            "sessions" | "desktop" => Identity::Socket(socket_id(&path)?),
            _ => {
                let file = open_file(&path, false)?;
                let created = file.metadata()?.created().ok();
                let id = oven_host::file_id(&file)?;
                let mut contents = Vec::new();
                file.take(128).read_to_end(&mut contents)?;
                Identity::Record {
                    file: id,
                    created,
                    contents,
                }
            }
        };
        Ok(Self { name, path, id })
    }

    pub fn remove_if_unchanged(self) {
        if Self::capture(self.name).is_ok_and(|current| current == self) {
            let _ = std::fs::remove_file(self.path);
        }
    }
}

pub fn lock(name: &str) -> Result<File> {
    if !matches!(name, "launch.lock" | "server.lock" | "desktop.lock") {
        return Err(denied().into());
    }
    let file = open_file(&directory()?.join(name), true)?;
    file.try_lock().map_err(io::Error::from)?;
    Ok(file)
}

pub async fn connect_endpoint(name: &str) -> Result<Stream> {
    if !matches!(name, "sessions" | "desktop") {
        return Err(denied().into());
    }
    // Status and stop requests must leave a fresh profile untouched.
    let path = runtime_directory(false)?.join(name);
    #[cfg(unix)]
    {
        let id = socket_id(&path)?;
        let stream = Stream::connect(&path).await?;
        if socket_id(&path)? != id {
            return Err(denied().into());
        }
        Ok(stream)
    }
    #[cfg(windows)]
    {
        use std::io::Read;
        let mut name = String::new();
        open_file(&path, false)?
            .take(128)
            .read_to_string(&mut name)?;
        if !valid_pipe(&name, PIPE_PREFIX) {
            return Err(denied().into());
        }
        Ok(connect_pipe(&name).await?)
    }
}

#[cfg(windows)]
async fn connect_pipe(name: &str) -> io::Result<Stream> {
    use std::time::Duration;
    use tokio::net::windows::named_pipe::ClientOptions;
    use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;

    // The listener creates the next pipe instance after accepting a client.
    // Retry only this brief admission gap, before sending a single frame.
    let options = ClientOptions::new();
    for delay in [5, 10, 20, 40, 80] {
        match options.open(name) {
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            result => return result,
        }
    }
    options.open(name)
}

#[cfg(unix)]
fn validate(meta: &std::fs::Metadata) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid has no preconditions.
    if meta.nlink() != 1 || meta.uid() != unsafe { libc::geteuid() } {
        return Err(denied());
    }
    Ok(())
}

#[cfg(unix)]
fn socket_id(path: &Path) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let meta = path.symlink_metadata()?;
    if !meta.file_type().is_socket() {
        return Err(denied());
    }
    validate(&meta)?;
    Ok((meta.dev(), meta.ino()))
}

#[cfg(unix)]
fn check_file(path: &Path) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() {
        return Err(denied());
    }
    validate(&meta)
}

#[cfg(unix)]
fn open_file(path: &Path, create: bool) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    optional(check_file(path))?;
    let file = File::options()
        .read(true)
        .write(create)
        .create(create)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .mode(0o600)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(denied());
    }
    validate(&meta)?;
    Ok(file)
}

#[cfg(windows)]
fn open_file(path: &Path, create: bool) -> io::Result<File> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
        GetFileInformationByHandle,
    };
    let file = File::options()
        .read(true)
        .write(create)
        .create(create)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file keeps the handle alive and info is a writable buffer.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if !file.metadata()?.is_file()
        || info.nNumberOfLinks != 1
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err(denied());
    }
    Ok(file)
}

#[cfg(windows)]
fn check_file(path: &Path) -> io::Result<()> {
    open_file(path, false).map(drop)
}

#[cfg(windows)]
pub const PIPE_PREFIX: &str = if super::DEVELOPMENT {
    r"\\.\pipe\oven-dev-"
} else {
    r"\\.\pipe\oven-"
};

#[cfg(any(windows, test))]
fn valid_pipe(name: &str, prefix: &str) -> bool {
    // The installed prefix is itself a prefix of the development one.
    name.strip_prefix(prefix).is_some_and(|id| {
        id.len() == 36
            && id.bytes().enumerate().all(|(index, byte)| match index {
                8 | 13 | 18 | 23 => byte == b'-',
                _ => byte.is_ascii_hexdigit(),
            })
    })
}

#[cfg(test)]
mod tests {
    use super::valid_pipe;

    #[test]
    fn pipe_records_require_the_exact_channel_and_uuid() {
        let installed = r"\\.\pipe\oven-";
        let development = r"\\.\pipe\oven-dev-";
        for (prefix, other) in [(installed, development), (development, installed)] {
            let name = format!("{prefix}3bb38db8-be81-44fa-875a-0a437102a20e");
            assert!(valid_pipe(&name, prefix));
            assert!(!valid_pipe(&name, other));
            assert!(!valid_pipe(&name.replace("-be81", "/be81"), prefix));
            assert!(!valid_pipe(&name.replace("be81", "g123"), prefix));
            assert!(!valid_pipe(&format!("{name}\0"), prefix));
            assert!(!valid_pipe(&name.replace('.', "remote"), prefix));
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn busy_pipe_waits_for_the_next_listener() {
        use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

        let name = format!(r"\\.\pipe\oven-test-busy-{}", std::process::id());
        let mut options = ServerOptions::new();
        options.reject_remote_clients(true);
        let first = options.first_pipe_instance(true).create(&name).unwrap();
        let _client = ClientOptions::new().open(&name).unwrap();
        first.connect().await.unwrap();

        let pending = super::connect_pipe(&name);
        tokio::pin!(pending);
        tokio::select! {
            biased;
            _ = &mut pending => panic!("busy listener must leave the second dial pending"),
            () = std::future::ready(()) => {}
        }
        let _next = options.first_pipe_instance(false).create(&name).unwrap();
        pending.await.unwrap();
    }
}
