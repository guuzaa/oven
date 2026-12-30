//! Desktop preferences and layout share a TOML file separate from agent settings.
use crate::i18n::Locale;
use gpui::{Pixels, Size, px, size};
use std::path::PathBuf;

const LAYOUT: &str = "desktop-layout.toml";
const WIDTH: &str = "window_width";
const HEIGHT: &str = "window_height";
const MAXIMIZED: &str = "window_maximized";
const DISPLAY: &str = "window_display";
const WORKSPACE: &str = "last_project";
const SESSION: &str = "last_session";
const RELEASE_SAVE: &str = "last_window_save";
const DEV_SAVE: &str = "last_dev_window_save";
const QUIT_CONFIRMED: &str = "windows_quit_confirmed";
const LAST_WINDOW_SAVE: &str = if oven_client::wire::DEVELOPMENT {
    DEV_SAVE
} else {
    RELEASE_SAVE
};

pub fn default_language() -> Locale {
    system()
        .and_then(|s| Locale::parse(&s))
        .unwrap_or(Locale::En)
}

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

#[derive(Default)]
pub struct WindowState {
    pub size: Option<Size<Pixels>>,
    pub display: Option<uuid::Uuid>,
    pub maximized: bool,
    pub session: Option<LastSession>,
}

pub struct LastSession {
    pub root: PathBuf,
    pub id: String,
}

impl WindowState {
    fn from_layout(table: &toml::Table) -> Self {
        let dimension = |key: &str| {
            let value = table.get(key)?;
            let n = value
                .as_float()
                .or_else(|| value.as_integer().map(|i| i as f64))? as f32;
            (n.is_finite() && n > 0.).then(|| px(n))
        };
        let size = dimension(WIDTH)
            .zip(dimension(HEIGHT))
            .map(|(width, height)| size(width, height));
        let text = |key: &str| table.get(key)?.as_str();
        let session = text(WORKSPACE)
            .zip(text(SESSION))
            .map(|(root, id)| LastSession {
                root: root.into(),
                id: id.into(),
            });
        let maximized =
            size.is_some() && table.get(MAXIMIZED).and_then(toml::Value::as_bool) == Some(true);
        Self {
            size,
            display: text(DISPLAY).and_then(|id| id.parse().ok()),
            maximized,
            session,
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        edit_sync(|table| {
            set(table, LAST_WINDOW_SAVE, chrono::Utc::now().timestamp());
            if let Some(display) = self.display {
                set(table, DISPLAY, display.to_string());
            } else {
                table.remove(DISPLAY);
            }
            if self.maximized && self.size.is_some() {
                set(table, MAXIMIZED, true);
            } else {
                table.remove(MAXIMIZED);
            }
            if let Some(size) = self.size {
                set(table, WIDTH, f64::from(size.width));
                set(table, HEIGHT, f64::from(size.height));
            } else {
                table.remove(WIDTH);
                table.remove(HEIGHT);
            }
            if let Some(session) = &self.session
                && let Some(root) = session.root.to_str()
            {
                set(table, WORKSPACE, root);
                set(table, SESSION, session.id.as_str());
            } else {
                table.remove(WORKSPACE);
                table.remove(SESSION);
            }
        })
    }
}

pub async fn missed_schedules() -> anyhow::Result<Vec<(String, bool)>> {
    use oven_client::schedule::Outcome;
    tokio::task::spawn_blocking(|| {
        let path = state_path(LAYOUT)?;
        if !path.try_exists()? {
            return Ok(Vec::new());
        }
        let table = std::fs::read_to_string(path)?.parse::<toml::Table>()?;
        let Some(since) = table
            .get(LAST_WINDOW_SAVE)
            .and_then(toml::Value::as_integer)
        else {
            return Ok(Vec::new());
        };
        let home = oven_client::wire::schedule_home()?;
        Ok(oven_store::desktop::scheduled_results(&home, since)?
            .into_iter()
            .filter_map(
                |(id, outcome)| match serde_json::from_str::<Outcome>(&outcome).ok()? {
                    Outcome::Completed => Some((id, false)),
                    Outcome::Interrupted | Outcome::Failed(_) => Some((id, true)),
                    Outcome::Running | Outcome::Cancelled => None,
                },
            )
            .collect())
    })
    .await?
}

pub fn pins() -> std::collections::BTreeSet<String> {
    oven_app::dirs::config_home()
        .and_then(|home| oven_store::desktop::pins(&home).ok())
        .unwrap_or_default()
}

pub async fn save_pins(ids: &std::collections::BTreeSet<String>) -> std::io::Result<()> {
    let home = oven_app::dirs::config_home().ok_or(std::io::ErrorKind::NotFound)?;
    let ids = ids.clone();
    oven_store::blocking(move || oven_store::desktop::save_pins(&home, &ids))
        .await
        .map_err(std::io::Error::other)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct General {
    pub mode: Option<oven_app::AgentMode>,
    pub appearance: Appearance,
    #[serde(skip)]
    pub preset: oven_ui::Preset,
    pub font_family: Option<String>,
    pub font_size: u8,
    pub expand_steps: bool,
    pub all_replies: bool,
    pub restore_window: bool,
    #[cfg(any(windows, test))]
    pub windows_quit_confirmed: bool,
    pub auto_download_updates: bool,
    pub browser_use: bool,
    pub browser_screenshots: bool,
    pub browser_files: bool,
    pub browser_diagnostics: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            mode: None,
            appearance: Appearance::System,
            preset: oven_ui::Preset::default(),
            font_family: None,
            font_size: crate::ui::BODY as u8,
            expand_steps: false,
            all_replies: false,
            restore_window: true,
            #[cfg(any(windows, test))]
            windows_quit_confirmed: false,
            auto_download_updates: false,
            browser_use: true,
            browser_screenshots: true,
            browser_files: true,
            browser_diagnostics: true,
        }
    }
}

impl gpui::Global for General {}

impl General {
    pub const SIZES: std::ops::RangeInclusive<u8> = 12..=22;
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Layout {
    pub sidebar_open: bool,
    pub sidebar_width: Option<f32>,
    #[serde(rename = "workspace_open")]
    pub workbench_open: bool,
    #[serde(rename = "workspace_width")]
    pub workbench_width: f32,
    #[serde(rename = "chat_width")]
    pub session_width: f32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            sidebar_width: None,
            workbench_open: false,
            workbench_width: 400.,
            session_width: crate::ui::CONTENT,
        }
    }
}

impl gpui::Global for Layout {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Onboarding {
    Welcome,
    Model,
    Workspace,
    Done,
}

impl Onboarding {
    fn from_layout(table: &toml::Table, returning: bool) -> Self {
        match table.get("onboarding").and_then(toml::Value::as_str) {
            Some("welcome") => Self::Welcome,
            Some("model") => Self::Model,
            Some("project") => Self::Workspace,
            None if !returning
                && table.keys().all(|key| {
                    matches!(
                        key.as_str(),
                        WIDTH
                            | HEIGHT
                            | MAXIMIZED
                            | DISPLAY
                            | RELEASE_SAVE
                            | DEV_SAVE
                            | QUIT_CONFIRMED
                    )
                }) =>
            {
                Self::Welcome
            }
            _ => Self::Done,
        }
    }

    pub async fn initial(self) -> Self {
        use oven_app::config::AppConfig;
        if self == Self::Done {
            return self;
        }
        let path = AppConfig::default_user_config_path();
        match AppConfig::load(path.as_deref(), None).await {
            Ok(config) if !config.needs_setup() => Self::Workspace,
            _ if self == Self::Workspace => Self::Model,
            _ => self,
        }
    }
}

pub async fn save_onboarding(step: Onboarding) -> std::io::Result<()> {
    let value = match step {
        Onboarding::Welcome => "welcome",
        Onboarding::Model => "model",
        Onboarding::Workspace => "project",
        Onboarding::Done => "done",
    };
    edit(move |table| set(table, "onboarding", value)).await
}

#[cfg(test)]
pub fn load() -> (Locale, General, Layout) {
    load_desktop().0
}

fn read_layout() -> toml::Table {
    state_path(LAYOUT)
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| text.parse::<toml::Table>().ok())
        .unwrap_or_default()
}

fn language(table: &toml::Table) -> Locale {
    table
        .get("language")
        .and_then(toml::Value::as_str)
        .and_then(Locale::parse)
        .unwrap_or_else(default_language)
}

// A failed registration must not open the project database or start onboarding.
pub fn startup_language() -> Locale {
    language(&read_layout())
}

pub fn load_desktop() -> ((Locale, General, Layout), Onboarding, WindowState) {
    let table = read_layout();
    let returning = state_path("desktop-projects.json").is_ok_and(|path| path.exists())
        || oven_app::dirs::config_home().is_some_and(|home| {
            oven_store::desktop::projects(&home, None).is_ok_and(|roots| !roots.is_empty())
        });
    let onboarding = Onboarding::from_layout(&table, returning);
    let language = language(&table);
    let mut general: General = table.clone().try_into().unwrap_or_default();
    if let Some(id) = table.get("theme").and_then(toml::Value::as_str) {
        general.preset = oven_ui::Preset::ALL
            .into_iter()
            .find(|preset| preset.id() == id)
            .unwrap_or_default();
    }
    let mut window = WindowState::from_layout(&table);
    if !general.restore_window {
        window.session = None;
    }
    let mut layout: Layout = table.try_into().unwrap_or_default();
    general.font_size = general
        .font_size
        .clamp(*General::SIZES.start(), *General::SIZES.end());
    layout.sidebar_width = layout.sidebar_width.filter(|w| w.is_finite() && *w > 0.);
    if !layout.workbench_width.is_finite() || layout.workbench_width <= 0. {
        layout.workbench_width = Layout::default().workbench_width;
    }
    if !layout.session_width.is_finite() || layout.session_width <= 0. {
        layout.session_width = Layout::default().session_width;
    }
    ((language, general, layout), onboarding, window)
}

async fn edit(
    change: impl FnOnce(&mut toml_edit::DocumentMut) + Send + 'static,
) -> std::io::Result<()> {
    tokio::task::spawn_blocking(move || edit_sync(change)).await?
}

fn edit_sync(change: impl FnOnce(&mut toml_edit::DocumentMut)) -> std::io::Result<()> {
    super::settings::edit_layout(&state_path(LAYOUT)?, change)
        .map_err(|key| std::io::Error::other(format!("{key:?}")))
}

fn set(table: &mut toml_edit::DocumentMut, key: &str, value: impl Into<toml_edit::Value>) {
    let mut value = value.into();
    if let Some(existing) = table.get(key).and_then(toml_edit::Item::as_value) {
        *value.decor_mut() = existing.decor().clone();
    }
    table[key] = toml_edit::Item::Value(value);
}

pub async fn save_language(lang: impl Into<Option<Locale>>) -> std::io::Result<()> {
    let lang = lang.into();
    edit(move |table| match lang {
        Some(lang) => set(table, "language", lang.code()),
        None => {
            table.remove("language");
        }
    })
    .await
}

#[cfg(any(windows, test))]
pub fn remember_quit_confirmation() -> std::io::Result<()> {
    edit_sync(|table| set(table, QUIT_CONFIRMED, true))
}

pub async fn save_general(g: General) -> std::io::Result<()> {
    edit(move |table| {
        let appearance = match g.appearance {
            Appearance::System => "system",
            Appearance::Light => "light",
            Appearance::Dark => "dark",
        };
        set(table, "appearance", appearance);
        set(table, "theme", g.preset.id());
        if let Some(family) = g.font_family {
            set(table, "font_family", family);
        } else {
            table.remove("font_family");
        }
        set(table, "font_size", i64::from(g.font_size));
        set(table, "expand_steps", g.expand_steps);
        set(table, "all_replies", g.all_replies);
        set(table, "restore_window", g.restore_window);
        set(table, "auto_download_updates", g.auto_download_updates);
        set(table, "browser_use", g.browser_use);
        set(table, "browser_screenshots", g.browser_screenshots);
        set(table, "browser_files", g.browser_files);
        set(table, "browser_diagnostics", g.browser_diagnostics);
        if let Some(mode) = g.mode {
            set(table, "mode", mode.label());
        } else {
            table.remove("mode");
        }
    })
    .await
}

pub async fn save_layout(previous: Layout, current: Layout) -> std::io::Result<()> {
    // Another window may have changed a different part of the layout.
    edit(move |table| {
        if previous.sidebar_open != current.sidebar_open {
            set(table, "sidebar_open", current.sidebar_open);
        }
        if previous.sidebar_width != current.sidebar_width {
            if let Some(width) = current.sidebar_width {
                set(table, "sidebar_width", f64::from(width));
            } else {
                table.remove("sidebar_width");
            }
        }
        if previous.workbench_open != current.workbench_open {
            set(table, "workspace_open", current.workbench_open);
        }
        if previous.workbench_width != current.workbench_width {
            set(table, "workspace_width", f64::from(current.workbench_width));
        }
        if previous.session_width != current.session_width {
            set(table, "chat_width", f64::from(current.session_width));
        }
    })
    .await
}
