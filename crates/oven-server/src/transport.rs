use super::wire;
use anyhow::Result;
use std::{fs, io::Write, path::Path};
use uuid::Uuid;

/// Publish complete records without opening an existing destination for writing.
pub(super) fn publish(path: &Path, value: &str) -> Result<()> {
    let temp = path.with_extension(Uuid::new_v4().to_string());
    let mut file = fs::File::create_new(&temp)?;
    let result = file.write_all(value.as_bytes());
    drop(file);
    if let Err(error) = result.and_then(|()| fs::rename(&temp, path)) {
        let _ = fs::remove_file(temp);
        return Err(error.into());
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) struct Listener(tokio::net::UnixListener);
#[cfg(unix)]
impl Listener {
    pub fn bind(endpoint: &str) -> Result<Self> {
        let path = wire::checked_entry(endpoint)?;
        match fs::remove_file(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            result => result?,
        }
        Ok(Self(tokio::net::UnixListener::bind(path)?))
    }
    pub async fn accept(&mut self) -> Result<tokio::net::UnixStream> {
        Ok(self.0.accept().await?.0)
    }
}
#[cfg(windows)]
mod windows {
    use super::*;
    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
    fn pipe(name: &str, first: bool) -> Result<NamedPipeServer> {
        use windows_sys::Win32::{
            Foundation::LocalFree,
            Security::{
                Authorization::{
                    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
                },
                SECURITY_ATTRIBUTES,
            },
        };
        let mut descriptor = std::ptr::null_mut();
        // Protected DACL granting access only to the owner. The descriptor
        // remains allocated until CreateNamedPipeW has copied it.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                windows_sys::w!("D:P(A;;GA;;;OW)"),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let result = unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(name, std::ptr::from_mut(&mut attrs).cast())
        };
        unsafe {
            LocalFree(descriptor);
        }
        Ok(result?)
    }
    pub(crate) struct Listener(String, NamedPipeServer);
    impl Listener {
        pub fn bind(endpoint: &str) -> Result<Self> {
            let path = wire::checked_entry(endpoint)?;
            let name = format!("{}{}", wire::PIPE_PREFIX, Uuid::new_v4());
            let first = pipe(&name, true)?;
            publish(&path, &name)?;
            Ok(Self(name, first))
        }
        pub async fn accept(&mut self) -> Result<NamedPipeServer> {
            self.1.connect().await?;
            let next = pipe(&self.0, false)?;
            Ok(std::mem::replace(&mut self.1, next))
        }
    }
}
#[cfg(windows)]
pub(super) use windows::Listener;
