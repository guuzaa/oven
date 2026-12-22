use super::{Server, wire};
use anyhow::Result;
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, task::JoinSet, time::sleep};

#[cfg(unix)]
struct Listener(tokio::net::UnixListener);
#[cfg(unix)]
impl Listener {
    fn bind() -> Result<Self> {
        let path = wire::directory()?.join("sessions");
        let _ = std::fs::remove_file(&path);
        Ok(Self(tokio::net::UnixListener::bind(path)?))
    }
    async fn accept(&mut self) -> Result<tokio::net::UnixStream> {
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
    pub(super) struct Listener(String, NamedPipeServer);
    impl Listener {
        pub(super) fn bind() -> Result<Self> {
            let name = format!(r"\\.\pipe\oven-{}", uuid::Uuid::new_v4());
            let first = pipe(&name, true)?;
            std::fs::write(wire::directory()?.join("sessions"), &name)?;
            Ok(Self(name, first))
        }
        pub(super) async fn accept(&mut self) -> Result<NamedPipeServer> {
            self.1.connect().await?;
            let next = pipe(&self.0, false)?;
            Ok(std::mem::replace(&mut self.1, next))
        }
    }
}
#[cfg(windows)]
use windows::Listener;

/// Serve the local endpoint until the last connection and runtime exit.
pub async fn serve() -> Result<()> {
    let _guard = wire::lock("server.lock")?;
    let mut listener = Listener::bind()?;
    let dir = wire::directory()?;
    std::fs::write(dir.join("pid"), std::process::id().to_string())?;
    let _ = std::io::Write::write_all(&mut std::io::stdout(), b"1\n");
    let (loaded, catalog_ready) = watch::channel(false);
    tokio::task::spawn_blocking(move || {
        if let Some(path) = oven_app::dirs::model_cache_path() {
            oven_models::load_cache(&path);
        }
        loaded.send_replace(true);
    });
    let server = Arc::new(Server {
        catalog_ready,
        opening: Default::default(),
        sessions: Default::default(),
        directory: Default::default(),
    });
    let mut changes = server.directory.changes.subscribe();
    let mut clients = JoinSet::new();
    let mut next = 0;
    loop {
        let idle = clients.is_empty() && server.sessions.try_lock().is_ok_and(|s| s.is_empty());
        tokio::select! {
            result=listener.accept()=>{
                let socket=result?;
                next+=1;
                clients.spawn(server.clone().connection(socket,next));
            }
            _=clients.join_next(),if !clients.is_empty()=>{}
            _=changes.recv()=>{}
            _=sleep(if next==0{Duration::from_secs(5)}else{Duration::from_millis(30)}),if idle=>break,
        }
    }
    drop(listener);
    let _ = std::fs::remove_file(dir.join("sessions"));
    let _ = std::fs::remove_file(dir.join("pid"));
    Ok(())
}
