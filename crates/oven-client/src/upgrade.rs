//! Windows setup calls the CLI extracted from the new package. Desktop uses
//! the same owner and idle checks after an explicit quit-and-stop request.
use crate::{stop, wire};
use std::{
    ffi::OsString,
    fs::File,
    io::{self, ErrorKind},
    os::windows::{
        ffi::OsStringExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::{Instant, sleep};
use windows_sys::Win32::{
    Foundation::{ERROR_PIPE_BUSY, ERROR_SHARING_VIOLATION, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Storage::FileSystem::{DELETE, FILE_GENERIC_WRITE},
    System::{
        Pipes::GetNamedPipeServerProcessId,
        Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            QueryFullProcessImageNameW, WaitForSingleObject,
        },
    },
};

const DRAIN: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_millis(100);
const MAX_PATH_UNITS: usize = 32_768;

/// Exit codes consumed by package/windows.iss. Never continue on an unknown code.
#[derive(Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Blocked {
    Busy = 10,
    Incompatible = 11,
    Timeout = 12,
    Access = 13,
    InUse = 14,
    Unverified = 15,
}

#[derive(PartialEq)]
enum Purpose {
    Install,
    Quit,
}

fn owner(pipe: &wire::Stream) -> io::Result<(OwnedHandle, PathBuf)> {
    let mut pid = 0;
    // SAFETY: the connected pipe remains open and pid is writable.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    // SAFETY: no inherited handles and no permission to terminate the process.
    let handle = unsafe { OpenProcess(access, 0, pid) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: OpenProcess transferred a fresh, non-null handle.
    let process = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut buffer = vec![0; MAX_PATH_UNITS];
    let mut len = buffer.len() as u32;
    // SAFETY: len is in UTF-16 code units and process owns the handle.
    if unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let image = PathBuf::from(OsString::from_wide(&buffer[..len as usize]));
    Ok((process, image.canonicalize()?))
}

async fn stop_if_installed(targets: &[PathBuf], purpose: &Purpose) -> Result<(), Blocked> {
    let pipe = match wire::connect().await {
        Ok(pipe) => pipe,
        Err(error) => {
            let Some(e) = error.downcast_ref::<io::Error>() else {
                return Err(Blocked::Unverified);
            };
            return match e.kind() {
                ErrorKind::NotFound => Ok(()),
                ErrorKind::PermissionDenied => Err(Blocked::Access),
                _ if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => Err(Blocked::Busy),
                _ => Err(Blocked::Unverified),
            };
        }
    };
    let (process, image) = owner(&pipe).map_err(|e| match e.kind() {
        ErrorKind::PermissionDenied => Blocked::Access,
        _ => Blocked::Unverified,
    })?;
    if !targets.contains(&image) {
        return match purpose {
            Purpose::Install => Ok(()),
            Purpose::Quit => Err(Blocked::Unverified),
        };
    }
    // An idle server can still own future schedules. Don't stop it for an
    // upgrade we already know will fail on the other executable.
    if *purpose == Purpose::Install {
        targets
            .iter()
            .filter(|path| **path != image)
            .try_for_each(|path| replaceable(path))?;
    }
    let peer = match purpose {
        Purpose::Install => stop::Peer::VerifiedInstall,
        Purpose::Quit => stop::Peer::Current,
    };
    let reply = stop::request(pipe, peer).await.map_err(|error| {
        if error.is::<tokio::time::error::Elapsed>() {
            Blocked::Timeout
        } else {
            Blocked::Unverified
        }
    })?;
    match reply {
        stop::Reply::Incompatible => return Err(Blocked::Incompatible),
        stop::Reply::Busy(_) => return Err(Blocked::Busy),
        stop::Reply::Stopped => {}
    }
    // The server acknowledges before it removes endpoints and unmaps the image.
    // SAFETY: this single-purpose CLI owns the process handle for the whole wait.
    match unsafe { WaitForSingleObject(process.as_raw_handle(), DRAIN.as_millis() as u32) } {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_TIMEOUT => Err(Blocked::Timeout),
        _ => Err(Blocked::Unverified),
    }
}

fn replaceable(path: &Path) -> Result<(), Blocked> {
    match File::options()
        .access_mode(FILE_GENERIC_WRITE | DELETE)
        .share_mode(0)
        .open(path)
    {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => Err(Blocked::InUse),
        Err(_) => Err(Blocked::Access),
    }
}

pub async fn prepare(directory: &Path) -> Result<(), Blocked> {
    let directory = directory.canonicalize().map_err(|_| Blocked::Access)?;
    let targets = [
        directory.join("Oven.exe"),
        directory.join("bin").join("oven.exe"),
    ];
    if targets
        .iter()
        .any(|path| path.metadata().is_ok_and(|m| m.permissions().readonly()))
    {
        return Err(Blocked::Access);
    }
    coordinate(targets, Purpose::Install).await
}

pub async fn stop_after_quit() -> Result<(), Blocked> {
    let exe = std::env::current_exe()
        .and_then(|path| path.canonicalize())
        .map_err(|_| Blocked::Unverified)?;
    let cli = exe.with_file_name("bin").join("oven.exe");
    coordinate([exe, cli], Purpose::Quit).await
}

async fn coordinate(targets: [PathBuf; 2], purpose: Purpose) -> Result<(), Blocked> {
    let deadline = Instant::now() + DRAIN;
    loop {
        let result = stop_if_installed(&targets, &purpose)
            .await
            .and_then(|()| match purpose {
                Purpose::Install => targets.iter().try_for_each(|path| replaceable(path)),
                Purpose::Quit => Ok(()),
            });
        // The updater starts Setup before releasing Desktop's connections. Only
        // retry explicit refusals or sharing violations, never a lost reply.
        if matches!(result, Err(Blocked::Busy | Blocked::InUse)) && Instant::now() < deadline {
            sleep(RETRY).await;
        } else {
            return result;
        }
    }
}
