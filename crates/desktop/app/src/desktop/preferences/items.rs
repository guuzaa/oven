use super::{
    BROWSER_OPTIONS, ConfigForm, Desktop, Dropdown, General, GeneralControl, Key, Locale,
    Preferences, Section, settings,
};
use gpui::{App, Context};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::desktop) enum Setting {
    Menu(Dropdown),
    Appearance,
    Restore,
    Size,
    Browser(usize),
    Config(usize),
}

impl GeneralControl {
    pub fn setting(self) -> Setting {
        match self {
            Self::Menu(menu) => Setting::Menu(menu),
            Self::Theme(_) => Setting::Appearance,
            Self::Size(_) => Setting::Size,
            Self::RestoreWindow => Setting::Restore,
        }
    }
}

impl Setting {
    pub const GENERAL_GROUPS: [(Key, &'static [Self]); 3] = [
        (
            Key::StartupGroup,
            &[Self::Menu(Dropdown::Mode), Self::Restore],
        ),
        (
            Key::InterfaceGroup,
            &[
                Self::Menu(Dropdown::Language),
                Self::Appearance,
                Self::Menu(Dropdown::Preset),
                Self::Menu(Dropdown::Font),
            ],
        ),
        (
            Key::MessageGroup,
            &[
                Self::Size,
                Self::Menu(Dropdown::Steps),
                Self::Menu(Dropdown::Replies),
            ],
        ),
    ];

    pub fn general_items() -> impl Iterator<Item = Self> {
        Self::GENERAL_GROUPS
            .into_iter()
            .flat_map(|(_, items)| items)
            .copied()
    }

    pub fn label(self) -> Key {
        match self {
            Self::Menu(Dropdown::Mode) => Key::DefaultMode,
            Self::Menu(Dropdown::Language) => Key::Language,
            Self::Menu(Dropdown::Font) => Key::FontFamily,
            Self::Menu(Dropdown::Preset) => Key::ColorTheme,
            Self::Menu(Dropdown::Steps) => Key::Steps,
            Self::Menu(Dropdown::Replies) => Key::FoldedReplies,
            Self::Appearance => Key::Brightness,
            Self::Restore => Key::RestoreWindow,
            Self::Size => Key::FontSize,
            Self::Browser(i) => BROWSER_OPTIONS[i].0,
            Self::Config(i) => settings::LABELS[i],
        }
    }

    pub fn hint(self) -> Option<Key> {
        match self.label() {
            Key::DefaultMode => Some(Key::DefaultModeHint),
            Key::FontSize => Some(Key::SessionOnly),
            Key::CompactThreshold => Some(Key::CompactThresholdHint),
            Key::TitleModel => Some(Key::TitleModelHint),
            Key::Iterations => Some(Key::IterationsHint),
            _ => match self {
                Self::Browser(i) => Some(BROWSER_OPTIONS[i].1),
                _ => None,
            },
        }
    }

    fn reset_general(self, g: &mut General) {
        let default = General::default();
        match self {
            Self::Menu(Dropdown::Mode) => g.mode = default.mode,
            Self::Menu(Dropdown::Font) => g.font_family = default.font_family,
            Self::Menu(Dropdown::Preset) => g.preset = default.preset,
            Self::Menu(Dropdown::Steps) => g.expand_steps = default.expand_steps,
            Self::Menu(Dropdown::Replies) => g.all_replies = default.all_replies,
            Self::Restore => g.restore_window = default.restore_window,
            Self::Appearance => g.appearance = default.appearance,
            Self::Size => g.font_size = default.font_size,
            _ => unreachable!("not a general preference"),
        }
    }
}

impl ConfigForm {
    pub fn dirty(&self, cx: &App) -> bool {
        self.permissions != self.initial.permissions
            || self
                .fields
                .iter()
                .zip(self.initial.inputs())
                .any(|(f, value)| f.read(cx).text != value)
    }
}

impl Preferences {
    pub fn query<'a>(&self, cx: &'a App) -> &'a str {
        self.search.as_ref().map_or("", |f| f.read(cx).text.trim())
    }
    pub fn reveal_general(&self, index: usize) {
        let item = GeneralControl::ALL[index].setting();
        if let Some(group) = Setting::GENERAL_GROUPS
            .iter()
            .position(|(_, items)| items.contains(&item))
        {
            self.general_scroll.scroll_to_item(group);
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::desktop) struct SearchResult {
    pub section: Section,
    pub item: Option<Setting>,
}

impl Section {
    pub fn group(self) -> Option<Key> {
        match self {
            Self::General | Self::Config | Self::Keybindings => Some(Key::SettingsApp),
            Self::Models | Self::Skills | Self::Memory => Some(Key::SettingsAgent),
            Self::Plugins | Self::Browser | Self::Mcp => Some(Key::Integrations),
            Self::Storage | Self::About => None,
        }
    }

    fn keywords(self) -> &'static [Key] {
        match self {
            Self::General => &[
                Key::StartupGroup,
                Key::InterfaceGroup,
                Key::MessageGroup,
                Key::Appearance,
                Key::Light,
                Key::Dark,
                Key::System,
                Key::FoldAfter,
                Key::AllReplies,
                Key::FinalOnly,
            ],
            Self::Config => &[
                Key::RequestGroup,
                Key::ExecutionGroup,
                Key::EditConfig,
                Key::ProjectEnvironment,
                Key::PtcIsolation,
                Key::PtcProcess,
                Key::PermissionDefaults,
                Key::PermissionSandbox,
                Key::PermissionFollow,
                Key::PermissionApproval,
                Key::PermissionFull,
                Key::PermissionHost,
            ],
            Self::Keybindings => &[
                Key::ShortcutFind,
                Key::ShortcutModified,
                Key::ShortcutSearch,
            ],
            Self::Browser => &[Key::BrowserAccess],
            Self::Models => &[
                Key::Models,
                Key::Configure,
                Key::Providers,
                Key::AddProvider,
                Key::ProviderSettings,
                Key::ApiCredential,
            ],
            Self::Storage => &[
                Key::StorageCleanup,
                Key::StorageCache,
                Key::StorageLogs,
                Key::StorageRuns,
                Key::StorageDatabase,
            ],
            Self::About => &[
                Key::Version,
                Key::MenuUpdates,
                Key::AutoDownloadUpdates,
                Key::Website,
            ],
            Self::Mcp => &[Key::McpAdd, Key::EditMcp],
            Self::Skills => &[Key::AddSkill, Key::SkillMarket, Key::MarketSearch],
            Self::Memory => &[Key::NoteInstruction, Key::NoteReference],
            Self::Plugins => &[Key::EnablePlugin, Key::DisablePlugin],
        }
    }
}

impl Desktop {
    pub(in crate::desktop) fn settings_results(&self, cx: &App) -> Vec<SearchResult> {
        let query = self.preferences.query(cx).to_lowercase();
        let matches = |key| {
            [self.lang, Locale::En]
                .into_iter()
                .any(|lang| lang.get(key).to_lowercase().contains(&query))
        };
        let mut results = Vec::new();
        for section in Section::available(self.active.is_some()) {
            if query.is_empty() || matches(section.title()) || section.group().is_some_and(matches)
            {
                results.push(SearchResult {
                    section,
                    item: None,
                });
                continue;
            }
            let before = results.len();
            let add = |item: Setting| {
                if matches(item.label()) || item.hint().is_some_and(matches) {
                    results.push(SearchResult {
                        section,
                        item: Some(item),
                    });
                }
            };
            match section {
                Section::General => Setting::general_items().for_each(add),
                Section::Config => (0..settings::LABELS.len())
                    .map(Setting::Config)
                    .for_each(add),
                Section::Browser => (0..BROWSER_OPTIONS.len())
                    .map(Setting::Browser)
                    .for_each(add),
                _ => {}
            }
            if before == results.len() && section.keywords().iter().copied().any(matches) {
                results.push(SearchResult {
                    section,
                    item: None,
                });
            }
        }
        results
    }

    pub(in crate::desktop) fn clear_settings_search(&mut self, cx: &mut Context<Self>) {
        if let Some(field) = &self.preferences.search
            && !field.read(cx).text.is_empty()
        {
            field.update(cx, |f, cx| f.set(String::new(), cx));
        }
        self.preferences.search_cursor = None;
        self.refocus = true;
        cx.notify();
    }

    pub(in crate::desktop) fn select_setting(
        &mut self,
        result: SearchResult,
        cx: &mut Context<Self>,
    ) {
        self.clear_settings_search(cx);
        self.show_section(result.section, cx);
        let p = &mut self.preferences;
        match result.item {
            Some(Setting::Browser(i)) => {
                p.cursor = Some(if cx.global::<General>().browser_use {
                    i
                } else {
                    0
                })
            }
            Some(Setting::Config(i)) => p.cursor = Some(i),
            Some(item) => {
                p.cursor = GeneralControl::ALL
                    .iter()
                    .position(|c| c.setting() == item && c.enabled(cx.global()));
                if let Some(i) = p.cursor {
                    p.reveal_general(i);
                }
            }
            None => {}
        }
    }

    pub(in crate::desktop) fn modified(&self, item: Setting, cx: &App) -> bool {
        let g = cx.global::<General>();
        match item {
            Setting::Menu(Dropdown::Language) => self
                .preferences
                .default_language
                .is_some_and(|lang| lang != self.lang),
            Setting::Browser(i) => browser_values(g)[i] != browser_values(&General::default())[i],
            Setting::Config(i) => self
                .preferences
                .config
                .as_ref()
                .is_some_and(|form| form.fields[i].read(cx).text != form.defaults[i]),
            _ => {
                let mut reset = g.clone();
                item.reset_general(&mut reset);
                reset != *g
            }
        }
    }

    pub(in crate::desktop) fn reset_setting(&mut self, item: Setting, cx: &mut Context<Self>) {
        if !self.modified(item, cx) {
            return;
        }
        match item {
            Setting::Menu(Dropdown::Language) => self.set_language(None, cx),
            Setting::Browser(i) => self.toggle_browser_option(i, cx),
            Setting::Config(i) => {
                if let Some(form) = &self.preferences.config
                    && !self.preferences.busy
                {
                    form.fields[i].update(cx, |f, cx| f.set(form.defaults[i].clone(), cx));
                }
            }
            _ => {
                let mut g = cx.global::<General>().clone();
                item.reset_general(&mut g);
                self.apply_general(g, cx);
            }
        }
    }
}

pub(in crate::desktop) fn browser_values(g: &General) -> [bool; 4] {
    [
        g.browser_use,
        g.browser_screenshots,
        g.browser_files,
        g.browser_diagnostics,
    ]
}
