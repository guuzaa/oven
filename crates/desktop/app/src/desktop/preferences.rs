pub(super) mod extensions;
mod items;
pub(super) use items::{Setting, browser_values};
pub(super) mod mcp;
pub(super) mod memory;
pub(super) mod provider;
pub(super) mod reasoning;
pub(super) mod shortcuts;
pub(super) mod storage;

use super::{Desktop, Field, Key, LocalSessionId, Locale, Panel, runtime};
use gpui::{Context, Entity, Window};
use runtime::preferences::{Appearance, General};
use runtime::settings::{self, Values};
use runtime::update::Update;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    General,
    Keybindings,
    Models,
    Config,
    Plugins,
    Browser,
    Mcp,
    Skills,
    Memory,
    Storage,
    About,
}

pub(super) const BROWSER_OPTIONS: [(Key, Key); 4] = [
    (Key::BrowserUse, Key::BrowserUseHint),
    (Key::BrowserScreenshots, Key::BrowserScreenshotsHint),
    (Key::BrowserFiles, Key::BrowserFilesHint),
    (Key::BrowserDiagnostics, Key::BrowserDiagnosticsHint),
];

pub(super) const ABOUT_LINKS: [&str; 2] = [runtime::update::SITE, "https://github.com/guuzaa/oven"];

impl Section {
    const ALL: [Self; 11] = [
        Self::General,
        Self::Keybindings,
        Self::Config,
        Self::Models,
        Self::Skills,
        Self::Memory,
        Self::Plugins,
        Self::Browser,
        Self::Mcp,
        Self::Storage,
        Self::About,
    ];

    pub fn available(has_workspace: bool) -> impl Iterator<Item = Self> {
        Self::ALL
            .into_iter()
            .filter(move |s| has_workspace || *s != Self::Memory)
            .filter(|s| cfg!(any(target_os = "macos", windows)) || *s != Self::Browser)
    }

    pub fn title(self) -> Key {
        match self {
            Self::Storage => Key::DiskUsage,
            Self::About => Key::About,
            Self::General => Key::General,
            Self::Keybindings => Key::Shortcuts,
            Self::Models => Key::Settings,
            Self::Config => Key::UserConfig,
            Self::Mcp => Key::Mcp,
            Self::Skills => Key::Skills,
            Self::Memory => Key::Memory,
            Self::Plugins => Key::Plugins,
            Self::Browser => Key::Browser,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Dropdown {
    Mode,
    Language,
    Font,
    Preset,
    Steps,
    Replies,
}

impl Dropdown {
    pub fn selected(self, lang: Locale, g: &General, fonts: &[String]) -> usize {
        match self {
            Self::Mode => MODES.iter().position(|&m| m == g.mode).unwrap_or_default(),
            Self::Language => Locale::ALL.iter().position(|&l| l == lang).unwrap(),
            Self::Font => g
                .font_family
                .as_ref()
                .and_then(|name| fonts.iter().position(|f| f == name))
                .map_or(0, |i| i + 1),
            Self::Preset => g.preset as usize,
            Self::Steps => usize::from(g.expand_steps),
            Self::Replies => usize::from(g.all_replies),
        }
    }
}

// Shared by the settings buttons and keyboard navigation, in visual order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum GeneralControl {
    Menu(Dropdown),
    Theme(Appearance),
    Size(i8),
    RestoreWindow,
}

impl GeneralControl {
    pub const ALL: [Self; 12] = [
        Self::Menu(Dropdown::Mode),
        Self::RestoreWindow,
        Self::Menu(Dropdown::Language),
        Self::Theme(Appearance::System),
        Self::Theme(Appearance::Light),
        Self::Theme(Appearance::Dark),
        Self::Menu(Dropdown::Preset),
        Self::Menu(Dropdown::Font),
        Self::Size(-1),
        Self::Size(1),
        Self::Menu(Dropdown::Steps),
        Self::Menu(Dropdown::Replies),
    ];

    pub fn enabled(self, g: &General) -> bool {
        match self {
            Self::Size(delta) => General::SIZES.contains(&g.font_size.saturating_add_signed(delta)),
            _ => true,
        }
    }
}

pub(super) const MODES: [Option<oven_app::AgentMode>; 4] = [
    None,
    Some(oven_app::AgentMode::Ask),
    Some(oven_app::AgentMode::Plan),
    Some(oven_app::AgentMode::Agent),
];

pub(super) struct ConfigForm {
    pub fields: [Entity<Field>; settings::LABELS.len()],
    initial: Values,
    pub defaults: [String; settings::LABELS.len()],
}

impl ConfigForm {
    pub(super) fn new(initial: Values, cx: &mut Context<Desktop>) -> Self {
        let fields = settings::LABELS.map(|name| {
            let field = Field::new(name, false, cx);
            cx.observe(&field, |s, _, cx| {
                if s.preferences.status == Some(Key::ConfigSaved)
                    && s.preferences
                        .config
                        .as_ref()
                        .is_some_and(|form| form.dirty(cx))
                {
                    s.preferences.status = None;
                }
                cx.notify();
            })
            .detach();
            field
        });
        Self {
            fields,
            defaults: Values::defaults().inputs(),
            initial,
        }
    }
}

#[derive(Default)]
pub(super) struct Preferences {
    pub search: Option<Entity<Field>>,
    pub search_cursor: Option<usize>,
    pub navigation_scroll: gpui::ScrollHandle,
    pub general_scroll: gpui::ScrollHandle,
    pub default_language: Option<Locale>,
    pub shortcuts: Option<shortcuts::Editor>,
    pub update: Update,
    pub storage: storage::Storage,
    pub extension: Option<extensions::Extensions>,
    pub section: Option<Section>,
    pub cursor: Option<usize>,
    pub dropdown: Option<Dropdown>,
    pub fonts: Vec<String>,
    pub font_search: Option<Entity<Field>>,
    pub font_scroll: gpui::ScrollHandle,
    pub open: bool,
    pub expanded_provider: Option<String>,
    pub config: Option<ConfigForm>,
    pub status: Option<Key>,
    pub busy: bool,
}
impl Desktop {
    pub(super) fn check_updates(&mut self, cx: &mut Context<Self>) {
        if self.preferences.update.busy() {
            return;
        }
        let previous = std::mem::replace(&mut self.preferences.update, Update::Checking);
        cx.notify();
        Self::on_result(
            self.workers.read(runtime::update::check()),
            cx,
            move |s, result, _| {
                s.preferences.update = match (result, previous) {
                    (Err(_), ready @ Update::Ready(_)) => ready,
                    (result, _) => result.unwrap_or(Update::Failed),
                };
            },
        );
    }

    pub(super) fn activate_update(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let package = match &self.preferences.update {
            Update::Available(package) => package.clone(),
            Update::Ready(_) => return self.prompt_update(w, cx),
            _ => return self.check_updates(cx),
        };
        self.preferences.update = Update::Downloading(0);
        cx.notify();
        let (tx, rx) = tokio::sync::watch::channel(0);
        Self::watch(rx, cx, |s, percent, cx| {
            if let Update::Downloading(value) = &mut s.preferences.update {
                *value = percent;
                cx.notify();
            }
        });
        let download = self.workers.read(package.download(tx));
        cx.spawn_in(w, async move |view, cx| {
            let result = download.await;
            let _ = view.update_in(cx, |s, w, cx| {
                match result {
                    Ok(Ok(ready)) => {
                        s.preferences.update = Update::Ready(ready);
                        s.prompt_update(w, cx);
                    }
                    _ => s.preferences.update = Update::DownloadFailed,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn prompt_update(&self, w: &mut Window, cx: &mut Context<Self>) {
        let Update::Ready(ready) = &self.preferences.update else {
            return;
        };
        if w.has_active_prompt() {
            return;
        }
        if !self.unsaved_paths(cx).is_empty() {
            drop(w.prompt(
                gpui::PromptLevel::Info,
                self.lang.get(Key::UpdateReady),
                Some(self.lang.get(Key::SaveBeforeUpdate)),
                &[gpui::PromptButton::new(self.lang.get(Key::CancelDelete))],
                cx,
            ));
            return;
        }
        self.confirm_warning(
            Key::UpdateReady,
            &format!(
                "Oven v{}\n{}",
                ready.package.version,
                self.lang.get(Key::RestartDetail)
            ),
            Key::RestartUpdate,
            w,
            cx,
            |s, _, cx| {
                if !s.unsaved_paths(cx).is_empty()
                    || !matches!(s.preferences.update, Update::Ready(_))
                {
                    return;
                }
                let Update::Ready(ready) =
                    std::mem::replace(&mut s.preferences.update, Update::Installing)
                else {
                    return;
                };
                cx.notify();
                let job = s.workers.read(ready.prepare());
                Self::on_result(job, cx, |s, result, cx| {
                    // Preparation can take several seconds. Don't quit over new edits.
                    if s.unsaved_paths(cx).is_empty() && result.and_then(|start| start()).is_ok() {
                        cx.quit();
                    } else {
                        s.preferences.update = Update::InstallFailed;
                    }
                });
            },
        );
    }

    pub(super) fn activate_general(&mut self, control: GeneralControl, cx: &mut Context<Self>) {
        let mut g = cx.global::<General>().clone();
        if !control.enabled(&g) {
            return;
        }
        match control {
            GeneralControl::Menu(menu) => return self.open_dropdown(menu, cx),
            GeneralControl::RestoreWindow => g.restore_window = !g.restore_window,
            GeneralControl::Theme(appearance) => g.appearance = appearance,
            GeneralControl::Size(delta) => g.font_size = g.font_size.saturating_add_signed(delta),
        }
        self.apply_general(g, cx);
    }

    pub(super) fn font_options(&self, cx: &gpui::App) -> Vec<usize> {
        let p = &self.preferences;
        let query = p
            .font_search
            .as_ref()
            .map(|field| field.read(cx).text.trim().to_lowercase())
            .unwrap_or_default();
        std::iter::once(self.lang.get(Key::System))
            .chain(p.fonts.iter().map(String::as_str))
            .enumerate()
            .filter_map(|(i, name)| {
                (query.is_empty() || name.to_lowercase().contains(&query)).then_some(i)
            })
            .collect()
    }

    pub(super) fn open_dropdown(&mut self, dropdown: Dropdown, cx: &mut Context<Self>) {
        self.show_section(Section::General, cx);
        self.preferences.dropdown = Some(dropdown);
        self.refocus = true;
        if dropdown == Dropdown::Font {
            self.preferences.fonts = cx.text_system().all_font_names();
            let field = Field::new(Key::SearchFonts, false, cx);
            let mut previous = String::new();
            cx.observe(&field, move |s, field, cx| {
                if s.preferences.font_search.as_ref() == Some(&field)
                    && previous != field.read(cx).text
                {
                    previous.clone_from(&field.read(cx).text);
                    s.preferences.cursor = (!s.font_options(cx).is_empty()).then_some(0);
                    s.preferences.font_scroll.scroll_to_item(0);
                    cx.notify();
                }
            })
            .detach();
            self.preferences.font_search = Some(field);
        }
        let selected = dropdown.selected(self.lang, cx.global(), &self.preferences.fonts);
        self.preferences.cursor = Some(selected);
        if dropdown == Dropdown::Font {
            self.preferences.font_scroll.scroll_to_item(selected);
        }
        cx.notify();
    }

    pub(super) fn close_dropdown(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.preferences.dropdown.take() {
            self.preferences.font_search = None;
            self.preferences.cursor = GeneralControl::ALL
                .iter()
                .position(|&item| item == GeneralControl::Menu(menu));
            cx.notify();
        }
    }

    pub(super) fn choose_option(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(menu) = self.preferences.dropdown else {
            return;
        };
        let index = if menu == Dropdown::Font {
            let Some(&i) = self.font_options(cx).get(index) else {
                return;
            };
            i
        } else {
            index
        };
        self.close_dropdown(cx);
        self.refocus = true;
        let mut g = cx.global::<General>().clone();
        match menu {
            Dropdown::Language => return self.switch_language(Locale::ALL[index], cx),
            Dropdown::Mode => g.mode = MODES[index],
            Dropdown::Font => {
                g.font_family = index
                    .checked_sub(1)
                    .map(|i| self.preferences.fonts[i].clone())
            }
            Dropdown::Preset => g.preset = oven_ui::Preset::ALL[index],
            Dropdown::Steps => g.expand_steps = index == 1,
            Dropdown::Replies => g.all_replies = index == 1,
        }
        self.apply_general(g, cx);
    }

    pub(super) fn toggle_browser_option(&mut self, index: usize, cx: &mut Context<Self>) {
        let mut g = cx.global::<General>().clone();
        if index != 0 && !g.browser_use {
            return;
        }
        match index {
            0 => g.browser_use = !g.browser_use,
            1 => g.browser_screenshots = !g.browser_screenshots,
            2 => g.browser_files = !g.browser_files,
            3 => g.browser_diagnostics = !g.browser_diagnostics,
            _ => return,
        }
        #[cfg(any(target_os = "macos", windows))]
        for session in self.sessions.values() {
            session.dock.browser.revoke();
        }
        self.apply_general(g, cx);
    }

    pub(super) fn apply_general(&mut self, general: General, cx: &mut Context<Self>) {
        let previous = cx.global::<General>();
        if previous == &general {
            return;
        }
        let remeasure =
            previous.font_size != general.font_size || previous.font_family != general.font_family;
        for session in self.sessions.values_mut() {
            session
                .activity
                .display(&general, &session.frame.history.blocks, &session.list);
            if previous.expand_steps != general.expand_steps {
                session
                    .activity
                    .refresh_live(&session.frame, &session.list, None);
            }
            if remeasure {
                session.list.remeasure();
            }
        }
        cx.set_global(general.clone());
        self.persist(
            runtime::Preference::General(general),
            Key::SaveGeneralFailed,
            cx,
        );
        cx.refresh_windows();
        cx.notify();
    }

    pub(super) fn in_settings(&self) -> bool {
        self.preferences.open || self.active.is_some_and(|i| self.sessions[&i].in_settings())
    }

    pub(super) fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        let preferences_open = self.preferences.open;
        let Some(session) = self.active_session_mut() else {
            return;
        };
        if panel == Panel::Providers {
            session
                .provider_filter
                .update(cx, |f, cx| f.set(String::new(), cx));
            session.provider_cursor = None;
            session.provider_scroll.set_offset(Default::default());
        }
        session.open_panel(panel, preferences_open);
        self.close_dropdown(cx);
        self.preferences.extension = None;
        if let Some(editor) = &mut self.preferences.shortcuts {
            editor.cancel();
        }
        self.preferences.open = false;
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn memory_session(&self) -> Option<LocalSessionId> {
        self.active
            .filter(|_| self.preferences.open && self.preferences.section == Some(Section::Memory))
    }

    pub(super) fn leave_memory(&mut self) {
        if let Some(id) = self.memory_session() {
            self.sessions.get_mut(&id).unwrap().notes.release_list();
        }
    }

    pub(super) fn show_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.preferences.section == Some(section)
            || (section == Section::Memory && self.active.is_none())
        {
            return;
        }
        self.leave_memory();
        self.close_dropdown(cx);
        self.preferences.extension = None;
        if let Some(editor) = &mut self.preferences.shortcuts {
            editor.cancel();
        }
        self.preferences.section = Some(section);
        match section {
            Section::Models => {
                self.preferences.expanded_provider =
                    self.active_session().and_then(|s| s.current_model_group());
            }
            Section::Keybindings => self.open_shortcuts(oven_app::keybindings::Client::Desktop, cx),
            Section::Mcp | Section::Skills => self.load_extensions(section, cx),
            Section::Memory => self.reload_notes(cx),
            Section::Storage => self.load_storage(None, cx),
            Section::Config if self.preferences.config.is_none() => self.config_task(false, cx),
            _ => {}
        }
        self.preferences.cursor = None;
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn navigate_back(&mut self, cx: &mut Context<Self>) {
        if self.preferences.open {
            if let Some(id) = self.memory_session()
                && self.sessions.get_mut(&id).unwrap().notes.back(cx)
            {
                self.refocus = true;
                cx.notify();
                return;
            }
            self.leave_memory();
            if let Some(section) = self.preferences.section.take() {
                if let Some(editor) = &mut self.preferences.shortcuts {
                    editor.cancel();
                }
                self.close_dropdown(cx);
                self.preferences.extension = None;
                self.preferences.cursor =
                    Section::available(self.active.is_some()).position(|item| item == section);
                self.refocus = true;
                cx.notify();
            } else {
                self.close_settings(cx);
            }
            return;
        }
        if let Some(i) = self.active {
            self.preferences.open = self.sessions.get_mut(&i).unwrap().back(cx);
            self.refocus = true;
            cx.notify();
        }
    }

    pub(super) fn show_settings(&mut self, cx: &mut Context<Self>) {
        if self.preferences.search.is_none() {
            let field = Field::new(Key::SearchSettings, false, cx);
            let mut previous = String::new();
            cx.observe(&field, move |s, field, cx| {
                if previous == field.read(cx).text {
                    return;
                }
                previous.clone_from(&field.read(cx).text);
                s.preferences.search_cursor = None;
                s.preferences.navigation_scroll.scroll_to_item(0);
                cx.notify();
            })
            .detach();
            self.preferences.search = Some(field);
            self.preferences.default_language = Some(runtime::preferences::default_language());
        }
        self.menu = None;
        self.navigation.cancel();
        self.clear_search(cx);
        if self.preferences.open {
            return;
        }
        if let Some(i) = self.active
            && self.sessions[&i].in_settings()
        {
            self.sessions.get_mut(&i).unwrap().leave_settings(cx);
            self.preferences.open = true;
            self.refocus = true;
            cx.notify();
            return;
        }
        self.preferences.open = true;
        self.preferences.section = None;
        self.preferences.cursor = None;
        self.clear_settings_search(cx);
        self.preferences
            .general_scroll
            .set_offset(Default::default());
        self.preferences
            .navigation_scroll
            .set_offset(Default::default());
        self.preferences.expanded_provider = None;
        self.refocus = true;
        if let Some(session) = self.active_session_mut() {
            session.close_pickers()
        }
        // A new dialog reads fresh values on first use. Section changes
        // within this dialog keep the same fields and any unsaved edits.
        if !self.preferences.busy {
            self.preferences.config = None;
            self.preferences.status = None;
        }
        cx.notify()
    }
    pub(super) fn dismiss_settings_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.memory_session() {
            let notes = &mut self.sessions.get_mut(&id).unwrap().notes;
            if !notes.busy {
                notes.select(None, cx);
                self.refocus = true;
                cx.notify();
            }
        } else if self.preferences.section == Some(Section::Keybindings) && self.preferences.open {
            self.edit_shortcuts(cx, shortcuts::Editor::cancel);
        } else if self.preferences.section == Some(Section::Mcp) {
            self.edit_extension(false, cx);
        } else {
            self.show_settings(cx);
        }
    }

    pub(super) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.leave_memory();
        if let Some(session) = self.active_session_mut() {
            session.leave_settings(cx);
        }
        self.close_dropdown(cx);
        self.preferences.extension = None;
        if let Some(editor) = &mut self.preferences.shortcuts {
            editor.cancel();
        }
        self.preferences.open = false;
        self.refocus = true;
        cx.notify()
    }
    pub(super) fn config_task(&mut self, save: bool, cx: &mut Context<Self>) {
        let prefs = &mut self.preferences;
        if prefs.busy {
            return;
        }
        let job = if save {
            let Some(form) = &prefs.config else { return };
            let old = form.initial;
            let inputs = form.fields.each_ref().map(|f| f.read(cx).text.as_str());
            let new = match settings::validate(inputs) {
                Ok(values) => values,
                Err(key) => {
                    prefs.status = Some(key);
                    cx.notify();
                    return;
                }
            };
            self.workers.background(async move {
                tokio::task::spawn_blocking(move || settings::save(old, new))
                    .await
                    .unwrap_or(Err(Key::ConfigFailed))
            })
        } else {
            prefs.config = None;
            self.workers.read(async {
                tokio::task::spawn_blocking(settings::load)
                    .await
                    .unwrap_or(Err(Key::ConfigFailed))
            })
        };
        prefs.busy = true;
        prefs.status = None;
        cx.notify();
        Self::on_config(job, cx, move |s, result, cx| {
            let p = &mut s.preferences;
            p.busy = false;
            match result {
                Ok(values) => {
                    let form = p.config.get_or_insert_with(|| ConfigForm::new(values, cx));
                    form.initial = values;
                    for (field, value) in form.fields.iter().zip(values.inputs()) {
                        field.update(cx, |f, cx| f.set(value, cx))
                    }
                    p.status = save.then_some(Key::ConfigSaved);
                    if p.open && p.section == Some(Section::Config) && p.cursor.is_some() {
                        s.refocus = true;
                    }
                }
                Err(key) => p.status = Some(key),
            }
        });
    }
    pub(super) fn open_config(&self, cx: &mut Context<Self>) {
        let job = self.workers.background(settings::ensure());
        Self::on_config(job, cx, |s, result, cx| match result {
            Ok(path) => cx.open_with_system(&path),
            Err(key) => {
                s.preferences.status = Some(key);
            }
        });
    }

    pub(super) fn switch_language(&mut self, lang: Locale, cx: &mut Context<Self>) {
        self.set_language(Some(lang), cx)
    }
    fn set_language(&mut self, preference: Option<Locale>, cx: &mut Context<Self>) {
        let lang = preference.unwrap_or_else(runtime::preferences::default_language);
        if self.lang == lang && preference.is_some() {
            return;
        }
        self.sidebar.invalidate();
        self.lang = lang;
        cx.set_global(self.lang);
        for session in self.sessions.values() {
            session.list.remeasure();
            session.files.state.remeasure();
        }
        self.persist(
            runtime::Preference::Language(preference),
            Key::SaveLanguageFailed,
            cx,
        );
        cx.refresh_windows();
        cx.notify()
    }
    // Only explicit layout changes should become defaults for future sessions.
    pub(super) fn remember_layout(
        &self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut runtime::preferences::Layout),
    ) {
        let previous = *cx.global::<runtime::preferences::Layout>();
        let mut layout = previous;
        change(&mut layout);
        if layout != previous {
            cx.set_global(layout);
            self.persist(
                runtime::Preference::Layout {
                    previous,
                    current: layout,
                },
                Key::SaveLayoutFailed,
                cx,
            );
        }
    }

    pub(super) fn persist(&self, change: runtime::Preference, error: Key, cx: &mut Context<Self>) {
        let save = self.workers.save(change);
        Self::on_result(save, cx, move |s, result, _| {
            if let Err(cause) = result {
                s.error = Some(crate::i18n::error::describe(error, cause));
            }
        });
    }
}
