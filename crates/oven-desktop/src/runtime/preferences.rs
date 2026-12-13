//! Desktop preferences live outside the shared model configuration.
use crate::i18n::Locale;
use std::{env, path::PathBuf};

fn path() -> Option<PathBuf> {
    oven_app::dirs::config_home().map(|p| p.join("desktop-language"))
}

fn system() -> Option<String> {
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleLocale"])
        .output()
        && out.status.success()
    {
        return String::from_utf8(out.stdout).ok();
    }
    #[cfg(windows)]
    {
        let mut buf = [0u16; 85];
        // SAFETY: buffer length is supplied in UTF-16 code units including the terminator.
        let len = unsafe {
            windows_sys::Win32::Globalization::GetUserDefaultLocaleName(
                buf.as_mut_ptr(),
                buf.len() as i32,
            )
        };
        if len > 1 {
            return String::from_utf16(&buf[..len as usize - 1]).ok();
        }
    }
    env::var("LANG").ok()
}
pub fn load() -> Locale {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| Locale::parse(&s))
        .or_else(|| system().and_then(|s| Locale::parse(&s)))
        .unwrap_or(Locale::En)
}
pub async fn save(lang: Locale) -> std::io::Result<()> {
    let path = path().ok_or(std::io::ErrorKind::NotFound)?;
    tokio::fs::create_dir_all(path.parent().unwrap()).await?;
    tokio::fs::write(path, lang.code()).await
}

fn pins_path() -> std::io::Result<PathBuf> {
    oven_app::dirs::config_home()
        .map(|dir| dir.join("desktop-pins.json"))
        .ok_or(std::io::ErrorKind::NotFound.into())
}

pub fn pins() -> std::collections::BTreeSet<String> {
    pins_path()
        .ok()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub async fn save_pins(ids: &std::collections::BTreeSet<String>) -> std::io::Result<()> {
    let path = pins_path()?;
    let parent = path.parent().unwrap();
    tokio::fs::create_dir_all(parent).await?;
    let temp = tempfile::NamedTempFile::new_in(parent)?;
    tokio::fs::write(temp.path(), serde_json::to_vec(ids)?).await?;
    temp.persist(path)?;
    Ok(())
}
