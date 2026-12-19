//! User preferences in the shared config.toml. Session pins are separate state.
use crate::i18n::Locale;
use std::path::PathBuf;

fn system() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        Some(
            objc2_foundation::NSLocale::currentLocale()
                .localeIdentifier()
                .to_string(),
        )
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
    #[cfg(not(target_os = "macos"))]
    std::env::var("LANG").ok()
}
fn state_path(name: &str) -> std::io::Result<PathBuf> {
    oven_app::dirs::config_home()
        .map(|dir| dir.join(name))
        .ok_or(std::io::ErrorKind::NotFound.into())
}

pub fn pins() -> std::collections::BTreeSet<String> {
    load_state("desktop-pins.json")
}

fn load_state<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
    state_path(name)
        .ok()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub async fn save_pins(ids: &std::collections::BTreeSet<String>) -> std::io::Result<()> {
    save_state("desktop-pins.json", ids).await
}

pub type Titles = std::collections::BTreeMap<String, String>;

pub fn titles() -> Titles {
    load_state("desktop-titles.json")
}

pub async fn save_titles(titles: &Titles) -> std::io::Result<()> {
    save_state("desktop-titles.json", titles).await
}

async fn save_state(name: &str, value: &impl serde::Serialize) -> std::io::Result<()> {
    let path = state_path(name)?;
    let parent = path.parent().unwrap();
    tokio::fs::create_dir_all(parent).await?;
    let temp = tempfile::NamedTempFile::new_in(parent)?;
    tokio::fs::write(temp.path(), serde_json::to_vec(value)?).await?;
    temp.persist(path)?;
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    #[serde(alias = "System")]
    System,
    #[serde(alias = "Light")]
    Light,
    #[serde(alias = "Dark")]
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct General {
    pub mode: Option<oven_app::AgentMode>,
    pub appearance: Appearance,
    pub font_size: u8,
    pub expand_steps: bool,
    pub all_replies: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            mode: None,
            appearance: Appearance::System,
            font_size: crate::ui::BODY as u8,
            expand_steps: false,
            all_replies: false,
        }
    }
}

impl gpui::Global for General {}

impl General {
    pub const SIZES: std::ops::RangeInclusive<u8> = 12..=22;
}

pub fn load() -> (Locale, General) {
    let (language, mut general) = load_user().unwrap_or_default();
    general.font_size = general
        .font_size
        .clamp(*General::SIZES.start(), *General::SIZES.end());
    let language = language
        .or_else(|| system().and_then(|s| Locale::parse(&s)))
        .unwrap_or(Locale::En);
    (language, general)
}

fn load_user() -> Option<(Option<Locale>, General)> {
    let path = super::settings::path().ok()?;
    match std::fs::read_to_string(&path) {
        Ok(source) => {
            let mut config = source.parse::<toml::Table>().ok()?;
            if let Some(section) = config.remove("desktop") {
                let language = section
                    .get("language")
                    .and_then(toml::Value::as_str)
                    .and_then(Locale::parse);
                return Some((language, section.try_into().unwrap_or_default()));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }

    // Only import legacy files if the user has no [desktop] section yet.
    let dir = path.parent()?;
    let language = std::fs::read_to_string(dir.join("desktop-language"))
        .ok()
        .and_then(|tag| Locale::parse(&tag));
    let general = std::fs::read(dir.join("desktop-settings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<General>(&bytes).ok());
    if (language.is_some() || general.is_some()) && write(language, general).is_err() {
        eprintln!("Could not migrate desktop preferences to config.toml");
    }
    Some((language, general.unwrap_or_default()))
}

fn write(language: Option<Locale>, general: Option<General>) -> std::io::Result<()> {
    use toml_edit::{Item, Value};
    super::settings::edit_desktop(|table| {
        let mut set = |key: &str, mut value: Value| {
            if let Some(existing) = table.get_mut(key).and_then(Item::as_value_mut) {
                *value.decor_mut() = existing.decor().clone();
                *existing = value;
            } else {
                table.insert(key, Item::Value(value));
            }
        };
        if let Some(lang) = language {
            set("language", lang.code().into());
        }
        if let Some(g) = general {
            let appearance = match g.appearance {
                Appearance::System => "system",
                Appearance::Light => "light",
                Appearance::Dark => "dark",
            };
            set("appearance", appearance.into());
            set("font_size", i64::from(g.font_size).into());
            set("expand_steps", g.expand_steps.into());
            set("all_replies", g.all_replies.into());
            if let Some(mode) = g.mode {
                set("mode", mode.label().into());
            } else {
                table.remove("mode");
            }
        }
    })
    .map_err(|key| std::io::Error::other(format!("{key:?}")))
}

pub async fn save(language: Option<Locale>, general: Option<General>) -> std::io::Result<()> {
    tokio::task::spawn_blocking(move || write(language, general)).await?
}
