use super::*;
use runtime::preferences::{Appearance, General};
use runtime::settings::{self, Values};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    General,
    Models,
    Config,
    Plugins,
    Mcp,
    Skills,
    Memory,
    About,
}

pub(super) const ABOUT_LINKS: [&str; 2] = [
    "https://oven.paulden.site",
    "https://github.com/guuzaa/oven",
];

impl Section {
    const ALL: [Self; 8] = [
        Self::General,
        Self::Models,
        Self::Config,
        Self::Plugins,
        Self::Mcp,
        Self::Skills,
        Self::Memory,
        Self::About,
    ];

    pub fn available(has_project: bool) -> impl Iterator<Item = Self> {
        Self::ALL
            .into_iter()
            .filter(move |s| has_project || *s != Self::Memory)
    }

    pub fn title(self) -> Key {
        match self {
            Self::About => Key::About,
            Self::General => Key::General,
            Self::Models => Key::Settings,
            Self::Config => Key::UserConfig,
            Self::Mcp => Key::Mcp,
            Self::Skills => Key::Skills,
            Self::Memory => Key::Memory,
            Self::Plugins => Key::Plugins,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Dropdown {
    Mode,
    Language,
}

// Shared by the settings buttons and keyboard navigation, in visual order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum GeneralControl {
    Menu(Dropdown),
    Theme(Appearance),
    Size(i8),
    Steps(bool),
    Replies(bool),
}

impl GeneralControl {
    pub const ALL: [Self; 11] = [
        Self::Menu(Dropdown::Mode),
        Self::Menu(Dropdown::Language),
        Self::Theme(Appearance::Light),
        Self::Theme(Appearance::Dark),
        Self::Theme(Appearance::System),
        Self::Size(-1),
        Self::Size(1),
        Self::Steps(false),
        Self::Steps(true),
        Self::Replies(false),
        Self::Replies(true),
    ];

    pub fn enabled(self, g: General) -> bool {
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
    pub fields: [Entity<Field>; 3],
    initial: Values,
}

#[derive(Default)]
pub(super) struct Preferences {
    pub extension: Option<super::extensions::Extensions>,
    pub section: Option<Section>,
    pub cursor: Option<usize>,
    pub dropdown: Option<Dropdown>,
    pub open: bool,
    pub expanded_provider: Option<String>,
    pub config: Option<ConfigForm>,
    pub status: Option<Key>,
    pub busy: bool,
}
impl Desktop {
    pub(super) fn activate_general(&mut self, control: GeneralControl, cx: &mut Context<Self>) {
        let mut g = *cx.global::<General>();
        if !control.enabled(g) {
            return;
        }
        match control {
            GeneralControl::Menu(menu) => return self.open_dropdown(menu, cx),
            GeneralControl::Theme(appearance) => g.appearance = appearance,
            GeneralControl::Size(delta) => g.font_size = g.font_size.saturating_add_signed(delta),
            GeneralControl::Steps(expand) => g.expand_steps = expand,
            GeneralControl::Replies(all) => g.all_replies = all,
        }
        self.apply_general(g, cx);
    }

    pub(super) fn open_dropdown(&mut self, dropdown: Dropdown, cx: &mut Context<Self>) {
        self.show_section(Section::General, cx);
        self.preferences.dropdown = Some(dropdown);
        self.preferences.cursor = match dropdown {
            Dropdown::Mode => MODES.iter().position(|&m| m == cx.global::<General>().mode),
            Dropdown::Language => Locale::ALL.iter().position(|&l| l == self.lang),
        };
        cx.notify();
    }

    pub(super) fn close_dropdown(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.preferences.dropdown.take() {
            self.preferences.cursor = GeneralControl::ALL
                .iter()
                .position(|&item| item == GeneralControl::Menu(menu));
            cx.notify();
        }
    }

    pub(super) fn choose_option(&mut self, index: usize, cx: &mut Context<Self>) {
        let menu = self.preferences.dropdown;
        self.close_dropdown(cx);
        match menu {
            Some(Dropdown::Language) => self.switch_language(Locale::ALL[index], cx),
            Some(Dropdown::Mode) => {
                let mut g = *cx.global::<General>();
                g.mode = MODES[index];
                self.apply_general(g, cx);
            }
            None => {}
        }
    }

    pub(super) fn apply_general(&mut self, general: General, cx: &mut Context<Self>) {
        let previous = *cx.global::<General>();
        if previous == general {
            return;
        }
        cx.set_global(general);
        for chat in self.chats.values_mut() {
            chat.activity
                .display(&general, &chat.frame.history.rows, &chat.list);
            if previous.font_size != general.font_size {
                chat.list.remeasure();
            }
        }
        self.persist(runtime::Preference::General(general), Key::SaveFailed, cx);
        cx.refresh_windows();
        cx.notify();
    }

    pub(super) fn in_settings(&self) -> bool {
        self.preferences.open || self.active.is_some_and(|i| self.chats[&i].in_settings())
    }

    pub(super) fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        let chat = self.chats.get_mut(&i).unwrap();
        if panel == Panel::Providers {
            chat.provider_filter
                .update(cx, |f, cx| f.set(String::new(), cx));
            chat.provider_cursor = None;
            chat.provider_scroll.set_offset(Default::default());
        }
        chat.open_panel(panel, self.preferences.open);
        self.close_dropdown(cx);
        self.preferences.extension = None;
        self.preferences.open = false;
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn memory_chat(&self) -> Option<ChatId> {
        self.active
            .filter(|_| self.preferences.open && self.preferences.section == Some(Section::Memory))
    }

    pub(super) fn leave_memory(&mut self) {
        if let Some(id) = self.memory_chat() {
            self.chats.get_mut(&id).unwrap().notes.release_list();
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
        self.preferences.section = Some(section);
        match section {
            Section::Mcp | Section::Skills => self.load_extensions(section, cx),
            Section::Memory => self.reload_notes(cx),
            Section::Config if self.preferences.config.is_none() => self.config_task(false, cx),
            _ => {}
        }
        self.preferences.cursor = None;
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn navigate_back(&mut self, cx: &mut Context<Self>) {
        if self.preferences.open {
            if let Some(id) = self.memory_chat()
                && self.chats.get_mut(&id).unwrap().notes.back(cx)
            {
                self.refocus = true;
                cx.notify();
                return;
            }
            self.leave_memory();
            if let Some(section) = self.preferences.section.take() {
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
            self.preferences.open = self.chats.get_mut(&i).unwrap().back(cx);
            self.refocus = true;
            cx.notify();
        }
    }

    pub(super) fn show_settings(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.navigation.cancel();
        self.clear_search(cx);
        if self.preferences.open {
            return;
        }
        if let Some(i) = self.active
            && self.chats[&i].in_settings()
        {
            self.chats.get_mut(&i).unwrap().leave_settings(cx);
            self.preferences.open = true;
            self.refocus = true;
            cx.notify();
            return;
        }
        self.preferences.open = true;
        self.preferences.section = None;
        self.preferences.cursor = None;
        self.preferences.expanded_provider = None;
        self.refocus = true;
        if let Some(i) = self.active {
            self.chats.get_mut(&i).unwrap().close_pickers()
        }
        // A new dialog reads fresh values on first use. Section changes
        // within this dialog keep the same fields and any unsaved edits.
        if !self.preferences.busy {
            self.preferences.config = None;
            self.preferences.status = None;
        }
        cx.notify()
    }
    pub(super) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.leave_memory();
        if let Some(i) = self.active {
            self.chats.get_mut(&i).unwrap().leave_settings(cx);
        }
        self.close_dropdown(cx);
        self.preferences.extension = None;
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
            let Ok(new) = settings::validate(inputs) else {
                prefs.status = Some(Key::BadNumbers);
                cx.notify();
                return;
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
                    let form = p.config.get_or_insert_with(|| ConfigForm {
                        fields: settings::LABELS.map(|name| Field::new(name, false, cx)),
                        initial: values,
                    });
                    form.initial = values;
                    for (field, value) in form.fields.iter().zip(values) {
                        field.update(cx, |f, cx| f.set(value.to_string(), cx))
                    }
                    p.status = save.then_some(Key::ConfigSaved);
                }
                Err(key) => p.status = Some(key),
            }
        });
    }
    pub(super) fn open_config(&self, reveal: bool, cx: &mut Context<Self>) {
        let job = self.workers.background(settings::ensure());
        Self::on_config(job, cx, move |s, result, cx| match result {
            Ok(path) if reveal => cx.reveal_path(&path),
            Ok(path) => cx.open_with_system(&path),
            Err(key) => {
                s.preferences.status = Some(key);
            }
        });
    }
}
