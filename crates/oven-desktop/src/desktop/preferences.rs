use super::*;
use runtime::settings::{self, Values};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    General,
    Models,
    Config,
    Environment,
    Mcp,
    Skills,
    Memory,
}

impl Section {
    const ALL: [Self; 7] = [
        Self::General,
        Self::Models,
        Self::Config,
        Self::Environment,
        Self::Mcp,
        Self::Skills,
        Self::Memory,
    ];

    pub fn available(has_project: bool) -> &'static [Self] {
        if has_project {
            &Self::ALL
        } else {
            &Self::ALL[..Self::ALL.len() - 1]
        }
    }

    pub fn title(self) -> Key {
        match self {
            Self::General => Key::General,
            Self::Models => Key::Settings,
            Self::Config => Key::UserConfig,
            Self::Mcp => Key::Mcp,
            Self::Skills => Key::Skills,
            Self::Memory => Key::Memory,
            Self::Environment => Key::Environment,
        }
    }
}

pub(super) struct Preferences {
    pub extension: Option<super::extensions::Extensions>,
    pub section: Option<Section>,
    pub cursor: Option<usize>,
    pub tools: runtime::environment::Tools,
    pub open: bool,
    pub expanded_provider: Option<String>,
    pub fields: [Entity<Field>; 3],
    pub initial: Option<Values>,
    pub status: Option<Key>,
    pub busy: bool,
}
impl Preferences {
    pub fn new(cx: &mut App) -> Self {
        Self {
            extension: None,
            section: None,
            cursor: None,
            tools: vec![],
            open: false,
            expanded_provider: None,
            fields: settings::LABELS.map(|name| Field::new(name, false, cx)),
            initial: None,
            status: None,
            busy: false,
        }
    }
}
impl Desktop {
    pub(super) fn apply_general(
        &mut self,
        general: runtime::preferences::General,
        cx: &mut Context<Self>,
    ) {
        let previous = *cx.global::<runtime::preferences::General>();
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
        self.chats
            .get_mut(&i)
            .unwrap()
            .open_panel(panel, self.preferences.open);
        self.preferences.extension = None;
        self.preferences.open = false;
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn show_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if section == Section::Memory {
            self.open_panel(Panel::Memory, cx);
            self.reload_notes(cx);
            return;
        }
        if self.preferences.section == Some(section) {
            return;
        }
        self.preferences.extension = None;
        self.preferences.section = Some(section);
        if matches!(section, Section::Mcp | Section::Skills) {
            self.load_extensions(section, cx);
        }
        self.preferences.cursor = None;
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn navigate_back(&mut self, cx: &mut Context<Self>) {
        if self.preferences.open {
            if let Some(section) = self.preferences.section.take() {
                self.preferences.extension = None;
                self.preferences.cursor = Section::ALL.iter().position(|&item| item == section);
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
        self.check_environment(cx);
        self.config_task(false, cx);
        cx.notify()
    }
    pub(super) fn check_environment(&self, cx: &mut Context<Self>) {
        let job = self
            .workers
            .rt
            .spawn_blocking(runtime::environment::inspect);
        cx.spawn(async move |view, cx| {
            if let Ok(tools) = job.await {
                let _ = view.update(cx, |s, cx| {
                    s.preferences.tools = tools;
                    cx.notify()
                });
            }
        })
        .detach();
    }
    pub(super) fn close_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.active {
            self.chats.get_mut(&i).unwrap().leave_settings(cx);
        }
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
            let Some(old) = prefs.initial else { return };
            let inputs = prefs.fields.each_ref().map(|f| f.read(cx).text.as_str());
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
            prefs.initial = None;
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
                    p.initial = Some(values);
                    for (field, value) in p.fields.iter().zip(values) {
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
