use super::preferences::provider::{ProviderForm, ProviderPicker};
use super::{Desktop, Field, Key, Locale, Panel, keyboard, runtime};
use gpui::{App, Context, FocusHandle, Keystroke, ScrollHandle, Window};
use oven_app::config::{AppConfig, ProviderConfig};
use oven_llm::ProviderName;
use runtime::preferences::Onboarding;
use std::{path::PathBuf, time::Duration};

const HOME_RECENTS: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Welcome,
    Providers,
    Setup,
    Workspace,
}

pub(super) struct Guide {
    pub step: Step,
    pub picker: ProviderPicker,
    pub scroll: ScrollHandle,
    pub cursor: Option<usize>,
    pub language_cursor: Option<usize>,
    pub form: ProviderForm,
    pub issue: Option<Key>,
    pub configured: bool,
}

impl Guide {
    fn new(step: Step, cx: &mut Context<Desktop>) -> Self {
        let form = ProviderForm::new(cx);
        for input in [&form.model, &form.provider, &form.endpoint] {
            cx.observe(input, |_, _, cx| cx.notify()).detach();
        }
        Self {
            step,
            picker: ProviderPicker::new(cx),
            scroll: ScrollHandle::new(),
            cursor: None,
            language_cursor: None,
            form,
            issue: None,
            configured: step == Step::Workspace,
        }
    }

    pub fn providers(&self, cx: &App) -> Vec<ProviderName> {
        let mut choices = self.picker.choices(&oven_models::snapshot(), &[], cx);
        choices.push(ProviderName::Custom(String::new()));
        choices
    }

    pub fn focus(&self, root: &FocusHandle, w: &mut Window, cx: &mut App) {
        let target = match self.step {
            Step::Providers => Some(&self.picker.query),
            Step::Setup if !self.form.configuring => self
                .form
                .invalid
                .as_ref()
                .or_else(|| self.form.fields().first().copied()),
            _ => None,
        };
        if let Some(field) = target {
            field.read(cx).focus.clone().focus(w, cx);
            if self.step == Step::Setup {
                self.form.reveal(field, w);
            }
        } else {
            root.focus(w, cx);
        }
    }
}

impl Desktop {
    pub(crate) fn start_onboarding(&mut self, initial: Onboarding, cx: &mut Context<Self>) {
        let step = match initial {
            Onboarding::Done => return,
            Onboarding::Welcome => Step::Welcome,
            Onboarding::Model => Step::Providers,
            Onboarding::Workspace => Step::Workspace,
        };
        self.guide = Some(Box::new(Guide::new(step, cx)));
        self.refocus = true;
        if self.active.is_some() {
            self.finish_onboarding(cx);
        }
    }

    // A launch path may have opened synchronously or may still be resolving.
    // Only retire the guide after the workspace has actually attached.
    pub(super) fn finish_onboarding(&mut self, cx: &mut Context<Self>) {
        let Some(guide) = self.guide.take() else {
            return;
        };
        self.remember_guide(Onboarding::Done, cx);
        if guide.step != Step::Workspace
            && self
                .active_session()
                .is_some_and(|c| c.frame.levels.provider.needs_setup())
        {
            self.open_panel(Panel::Providers, cx);
        }
    }

    pub(super) fn choosing_workspace(&self) -> bool {
        self.guide
            .as_ref()
            .is_some_and(|g| g.step == Step::Workspace)
            && !self.navigation.loading()
    }

    pub(super) fn recent_workspaces(&self) -> &[PathBuf] {
        let recent = &self.sidebar.recent;
        if self.guide.is_some() {
            recent
        } else {
            &recent[..recent.len().min(HOME_RECENTS)]
        }
    }

    fn workspace_picker_visible(&self) -> bool {
        if self.guide.is_some() {
            return self.choosing_workspace() && self.project_review.is_none();
        }
        self.active.is_none()
            && !self.navigation.loading()
            && self.showing_workspace()
            && self.title_controls_available()
            && self.menu.is_none()
            && self.app_menu.is_none()
    }

    pub(super) fn workspace_picker_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        if !self.workspace_picker_visible()
            || k.modifiers.platform
            || k.modifiers.control
            || k.modifiers.alt
        {
            return;
        }
        let recent = self.recent_workspaces();
        let cursor = self.sidebar.recent_cursor.as_ref();
        match k.key.as_str() {
            "tab" | "up" | "down" => {
                // The open-folder button is the extra stop between the last and first rows.
                let index = recent
                    .iter()
                    .position(|path| Some(path) == cursor)
                    .unwrap_or(recent.len());
                let row =
                    keyboard::next_index(recent.len() + 1, Some(index), keyboard::backwards(k))
                        .filter(|&i| i < recent.len());
                if let (Some(guide), Some(i)) = (&self.guide, row) {
                    guide.scroll.scroll_to_item(i);
                }
                self.sidebar.recent_cursor = row.map(|i| recent[i].clone());
                cx.notify();
            }
            "enter" | "space" if !k.modifiers.shift => {
                if let Some(path) = cursor {
                    if recent.contains(path) {
                        self.switch_workspace(path.clone(), cx);
                    }
                } else {
                    self.choose(cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn remember_guide(&self, state: Onboarding, cx: &mut Context<Self>) {
        self.persist(
            runtime::Preference::Onboarding(state),
            Key::ConfigFailed,
            cx,
        );
    }

    pub(super) fn guide_step(&mut self, step: Step, cx: &mut Context<Self>) {
        let Some(g) = &mut self.guide else { return };
        if g.form.configuring {
            return;
        }
        if self
            .error
            .as_ref()
            .is_some_and(|error| error.retry.is_some() || error.message == Key::DropFolder.into())
        {
            self.error = None;
        }
        if g.step == Step::Setup {
            g.form.key.update(cx, Field::clear);
        }
        g.step = step;
        self.sidebar.recent_cursor = None;
        g.issue = None;
        g.cursor = None;
        g.language_cursor = None;
        g.picker.reset_cursor();
        g.scroll.set_offset(Default::default());
        let state = match step {
            Step::Welcome => Onboarding::Welcome,
            Step::Providers | Step::Setup => Onboarding::Model,
            Step::Workspace => Onboarding::Workspace,
        };
        if step != Step::Setup {
            self.remember_guide(state, cx);
        }
        self.request_refocus(cx);
    }

    pub(super) fn toggle_guide_language(&mut self, cx: &mut Context<Self>) {
        let Some(g) = &mut self.guide else { return };
        g.language_cursor = if g.language_cursor.is_some() {
            None
        } else {
            Locale::ALL.iter().position(|&lang| lang == self.lang)
        };
        cx.notify();
    }

    pub(super) fn guide_language(&mut self, lang: Locale, cx: &mut Context<Self>) {
        let Some(g) = &mut self.guide else { return };
        g.language_cursor = None;
        g.cursor = None;
        cx.notify();
        if self.lang != lang {
            // A language-only layout would otherwise look like a pre-guide installation.
            self.remember_guide(Onboarding::Welcome, cx);
            self.switch_language(lang, cx);
        }
    }

    fn welcome_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        let Some(g) = &mut self.guide else { return };
        let reverse = keyboard::backwards(k);
        match (g.language_cursor, k.key.as_str()) {
            (Some(_), "escape") => self.toggle_guide_language(cx),
            (Some(i), "enter" | "space") => self.guide_language(Locale::ALL[i], cx),
            (Some(i), "up" | "down" | "tab") => {
                g.language_cursor = keyboard::next_index(Locale::ALL.len(), Some(i), reverse);
                cx.notify();
            }
            (None, "escape") => self.skip_guide(cx),
            (None, "tab") => {
                g.cursor = keyboard::next_index(3, Some(g.cursor.unwrap_or(0)), reverse);
                cx.notify();
            }
            (None, "enter" | "space") => match g.cursor {
                Some(2) => self.toggle_guide_language(cx),
                Some(1) => self.skip_guide(cx),
                _ => self.guide_step(Step::Providers, cx),
            },
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn guide_next(&mut self, cx: &mut Context<Self>) {
        match self.guide.as_ref().map(|g| g.step) {
            Some(Step::Providers | Step::Setup) => self.guide_step(Step::Workspace, cx),
            _ => self.skip_guide(cx),
        }
    }

    pub(super) fn guide_back(&mut self, cx: &mut Context<Self>) {
        let Some(g) = &self.guide else { return };
        match g.step {
            Step::Welcome => self.skip_guide(cx),
            Step::Providers => self.guide_step(Step::Welcome, cx),
            Step::Setup | Step::Workspace => self.guide_step(Step::Providers, cx),
        }
    }

    pub(super) fn skip_guide(&mut self, cx: &mut Context<Self>) {
        if self.guide.as_ref().is_none_or(|g| g.form.configuring) {
            return;
        }
        self.guide = None;
        self.sidebar.recent_cursor = None;
        if self
            .error
            .as_ref()
            .is_some_and(|error| error.message == Key::DropFolder.into())
        {
            self.error = None;
        }
        self.remember_guide(Onboarding::Done, cx);
        self.request_refocus(cx);
    }

    pub(super) fn guide_provider(&mut self, provider: ProviderName, cx: &mut Context<Self>) {
        let Some(g) = &mut self.guide else { return };
        if g.step != Step::Providers {
            return;
        }
        g.form.prepare(provider, None, None, cx);
        self.guide_step(Step::Setup, cx);
    }

    pub(super) fn guide_verify(&mut self, cx: &mut Context<Self>) {
        let Some(g) = &mut self.guide else { return };
        if g.step != Step::Setup || g.form.configuring {
            return;
        }
        self.refocus = true;
        cx.notify();
        let args = match g.form.arguments(cx) {
            Ok(args) => args,
            Err((issue, field)) => {
                g.issue = Some(issue);
                g.form.invalid = Some(field.clone());
                return;
            }
        };
        let Ok(provider) = oven_app::parse_provider_setup(&args) else {
            g.issue = Some(Key::InvalidModel);
            return;
        };
        g.issue = None;
        g.form.invalid = None;
        g.form.configuring = true;
        // Network checks are cancellable on quit. Only the file mutation must drain.
        let job = self.workers.read(async move {
            oven_app::verify(&provider, Duration::from_secs(12))
                .await
                .map(|_| provider)
                .map_err(|e| {
                    match oven_app::errors::report(&e, oven_errors::Code::Unknown).code() {
                        oven_errors::Code::Unknown => Key::VerifyFailed,
                        code => code.into(),
                    }
                })
        });
        Self::on_config(job, cx, |s, checked, cx| {
            let provider = match checked {
                Ok(provider) => provider,
                Err(issue) => return s.guide_result(Err(issue), cx),
            };
            let job = s.workers.background(save_provider(
                provider,
                AppConfig::default_user_config_path(),
            ));
            Self::on_config(job, cx, Self::guide_result);
        });
    }

    fn guide_result(&mut self, result: Result<(), Key>, cx: &mut Context<Self>) {
        let Some(g) = &mut self.guide else { return };
        g.form.configuring = false;
        self.refocus = true;
        match result {
            Err(issue) => {
                if issue == Key::CredentialRejected {
                    g.form.invalid = Some(g.form.key.clone());
                }
                g.issue = Some(issue);
            }
            Ok(()) => {
                g.configured = true;
                self.guide_step(Step::Workspace, cx);
            }
        }
    }

    pub(super) fn drop_workspace(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if !self.workspace_picker_visible() {
            return;
        }
        if let [path] = paths
            && path.is_dir()
        {
            if self
                .error
                .as_ref()
                .is_some_and(|e| e.message == Key::DropFolder.into())
            {
                self.error = None;
            }
            self.switch_workspace(path.clone(), cx);
        } else {
            self.error = Some(Key::DropFolder.into());
            cx.notify();
        }
    }

    pub(super) fn guide_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = &mut self.guide else { return };
        if g.form.configuring
            || self.navigation.loading()
            || k.modifiers.platform
            || k.modifiers.control
            || g.form
                .fields()
                .into_iter()
                .chain([&g.picker.query])
                .any(|f| f.read(cx).focus.is_focused(w) && f.read(cx).composing())
        {
            return;
        }
        let reverse = keyboard::backwards(k);
        match (g.step, k.key.as_str()) {
            (Step::Welcome, _) => return self.welcome_key(k, cx),
            (_, "escape") => self.guide_back(cx),
            (Step::Providers, "enter") => {
                let choices = g.providers(cx);
                if let Some(i) = g.picker.selected(&choices, true, cx) {
                    self.guide_provider(choices[i].clone(), cx);
                }
            }
            (Step::Workspace, _) => return self.workspace_picker_key(k, cx),
            (Step::Providers, "tab" | "up" | "down") => {
                let choices = g.providers(cx);
                let selected = g.picker.selected(&choices, true, cx);
                if let Some(i) = keyboard::next_index(choices.len(), selected, reverse) {
                    g.picker.cursor = Some(choices[i].clone());
                    if i + 1 < choices.len() {
                        g.picker.scroll.scroll_to_item(i);
                    }
                }
                cx.notify();
            }
            (Step::Setup, "tab") => {
                let fields = g.form.fields();
                if let Some(i) = keyboard::cycle_focus(&fields, reverse, w, cx) {
                    g.form.reveal(fields[i], w);
                }
            }
            (Step::Setup, "enter") => self.guide_verify(cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

async fn save_provider(provider: ProviderConfig, path: Option<PathBuf>) -> Result<(), Key> {
    AppConfig::save_provider_at(&path.ok_or(Key::ConfigFailed)?, &provider)
        .await
        .map_err(|_| Key::ConfigFailed)
}
