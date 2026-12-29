//! Only the parent reads user policy. A worker receives no configuration,
//! credentials or environment, and cannot select its own isolation.
use serde::{Deserialize, Serialize};
use std::{fs, io, io::Read, path::PathBuf, time::SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Isolation {
    #[default]
    Auto,
    Required,
    Process,
}

impl Isolation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Required => "required",
            Self::Process => "process",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub isolation: Isolation,
}

#[derive(Deserialize)]
struct UserConfig {
    #[serde(default)]
    ptc: Settings,
}

pub fn user_config() -> io::Result<PathBuf> {
    let home = std::env::home_dir()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("no user configuration directory"))?
        .join(".oven");
    let path = home.join("config.toml");
    for target in [&home, &path] {
        match target.symlink_metadata() {
            Ok(metadata) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    // SAFETY: geteuid takes no arguments.
                    if metadata.mode() & 0o022 != 0 || metadata.uid() != unsafe { libc::geteuid() }
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "PTC settings must be user-owned and protected from other users' writes",
                        ));
                    }
                }
                #[cfg(windows)]
                let linked = {
                    use std::os::windows::fs::MetadataExt;
                    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
                    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                };
                #[cfg(not(windows))]
                let linked = metadata.is_symlink();
                if linked
                    || (target == &path && !metadata.is_file())
                    || (target == &home && !metadata.is_dir())
                {
                    return Err(io::Error::other(
                        "PTC settings require a regular user configuration",
                    ));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(path)
}

fn setting(source: &str) -> io::Result<Isolation> {
    toml::from_str::<UserConfig>(source)
        .map(|cfg| cfg.ptc.isolation)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid PTC configuration"))
}

pub fn configured() -> io::Result<Isolation> {
    match fs::read_to_string(user_config()?) {
        Ok(source) => setting(&source),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Isolation::Auto),
        Err(error) => Err(error),
    }
}

/// A snapshot must not hold config.toml open across an approval wait.
/// Windows can deny atomic replacement while the destination is open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Revision {
    id: String,
    created: Option<SystemTime>,
    modified: SystemTime,
    len: u64,
}

impl Revision {
    pub fn read(file: &fs::File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        Ok(Self {
            id: oven_host::file_id(file)?,
            created: metadata.created().ok(),
            modified: metadata.modified()?,
            len: metadata.len(),
        })
    }
}

pub struct ProcessConsent(Revision);

impl ProcessConsent {
    pub fn read() -> io::Result<Self> {
        let mut file = fs::File::open(user_config()?)?;
        let revision = Revision::read(&file)?;
        let mut source = String::new();
        file.read_to_string(&mut source)?;
        if setting(&source)? != Isolation::Process || revision != Revision::read(&file)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "PTC process compatibility is disabled",
            ));
        }
        Ok(Self(revision))
    }

    pub fn valid(&self) -> bool {
        Self::read().is_ok_and(|next| self.0 == next.0)
    }
}

pub fn available() -> bool {
    super::SUPPORTED || cfg!(windows) && ProcessConsent::read().is_ok()
}

#[cfg(not(windows))]
pub(super) fn start() -> Result<(), String> {
    super::sandbox::restrict()
}

// Versioned initialization, sent separately before any model-controlled frame.
#[cfg(any(windows, test))]
pub(super) const PROCESS_START: &[u8; 6] = b"OPTC\x01\x02";

#[cfg(any(windows, test))]
fn process_start(mut input: impl io::Read) -> Result<(), String> {
    let mut header = [0; PROCESS_START.len()];
    if input.read_exact(&mut header).is_err() || &header != PROCESS_START {
        return Err("PTC worker requires process authorization".into());
    }
    Ok(())
}

#[cfg(windows)]
pub(super) fn start() -> Result<(), String> {
    use io::IsTerminal;
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Err("PTC worker requires a private pipe".into());
    }
    process_start(stdin.lock())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_requires_the_exact_protocol_version_and_isolation_before_model_input() {
        for bad in [
            b"".as_slice(),
            b"OPTC",
            b"OPTC\x02\x02",
            b"OPTC\x01\x00",
            b"\0\0\0\x05[]",
        ] {
            assert!(process_start(bad).is_err());
        }
        let mut bytes = b"OPTC\x01\x02code".as_slice();
        process_start(&mut bytes).unwrap();
        assert_eq!(bytes, b"code");
    }
}
