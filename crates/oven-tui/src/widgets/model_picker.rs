use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use oven_app::{ModelChoice, complete};
use oven_llm::{EffortSupport, ModelId, ReasoningEffort};
use ratatui::Frame;
use ratatui::layout::Rect;

use super::list;

const EMPTY_HINT: &str = "no matching models";
const KEEP_CURRENT: &str = "saved";

/// Result of a key consumed by the model picker.
pub(crate) enum ModelPickerAction {
    /// The key was consumed without filling or submitting.
    Handled,
    /// Submit the composed `/model` command.
    Submit(String),
    /// Close the picker and restore the input line.
    Close,
    CloseEffort,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Models,
    Effort,
    Current,
}

/// Modal two-stage picker for `/model`: filter/select a model, then pick a
/// reasoning effort. Owns the keyboard while open; the input line stays frozen
/// at `/model ` and is restored to `/model` when cancelled.
pub(crate) struct ModelPicker {
    models: Vec<ModelChoice>,
    pub(super) active: String,
    support: EffortSupport,
    effective: Option<ReasoningEffort>,
    filter: String,
    stage: Stage,
    selected: usize,
    model: Option<String>,
    open: bool,
}

impl ModelPicker {
    pub(crate) fn hint(&self) -> &'static str {
        match self.stage {
            Stage::Models if self.matches().is_empty() => "type to filter · esc close",
            Stage::Models => "enter select · ↑↓ move · tab complete · esc close",
            Stage::Effort => "enter apply · ↑↓ move · esc back",
            Stage::Current => "enter apply · ↑↓ move · esc close",
        }
    }

    pub(crate) fn new(models: Vec<ModelChoice>) -> Self {
        Self {
            models,
            active: String::new(),
            support: EffortSupport::Unknown,
            effective: None,
            filter: String::new(),
            stage: Stage::Models,
            selected: 0,
            model: None,
            open: false,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Replace the model list (e.g. after a provider switch).
    /// Takes the catalog the app reports. One that has not changed leaves the
    /// selection where the user put it.
    pub(crate) fn update_models(&mut self, models: &[ModelChoice]) {
        if self.models == models {
            return;
        }
        self.models = models.to_vec();
        if self.stage == Stage::Models {
            self.selected = 0;
        }
    }

    pub(super) fn sync_active(&mut self, levels: &oven_app::AppLevels) {
        let support = levels.effort_support();
        if self.stage == Stage::Current && (self.active != levels.model || self.support != support)
        {
            self.close();
        }
        self.active.clone_from(&levels.model);
        self.support = support;
        self.effective = self
            .support
            .resolve(&self.active, levels.reasoning_effort)
            .effective;
    }

    pub(super) fn adjustable(&self) -> bool {
        !self.active.is_empty() && !self.support.choices().is_empty()
    }

    pub(super) fn open_effort(&mut self) {
        self.open = true;
        self.stage = Stage::Current;
        self.model = Some(self.active.clone());
        self.selected = self
            .support
            .choices()
            .iter()
            .position(|level| Some(*level) == self.effective)
            .map_or(0, |i| i + 1);
    }

    /// Open the picker, seeding the filter from the typed fragment.
    pub(crate) fn open(&mut self, filter: &str) {
        self.open = true;
        self.stage = Stage::Models;
        self.filter = filter.trim().to_lowercase();
        self.model = None;
        self.selected = 0;
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.stage = Stage::Models;
        self.filter.clear();
        self.model = None;
        self.selected = 0;
    }

    /// The reasoning-effort choices for the model in focus: what it supports
    /// and nothing else, so the picker cannot name a level the model does not
    /// have.
    fn effort_items(&self) -> Vec<(&'static str, &'static str)> {
        let mut items = Vec::new();
        let support = if self.stage == Stage::Current {
            if matches!(self.effective, Some(ReasoningEffort::Budget(_))) {
                items.push((KEEP_CURRENT, "Keep the current token budget"));
            }
            &self.support
        } else {
            items.push((KEEP_CURRENT, "Use this model’s saved setting"));
            self.models
                .iter()
                .find(|choice| Some(&choice.id) == self.model.as_ref())
                .map_or(&EffortSupport::Unknown, |choice| &choice.effort_support)
        };
        if !support.choices().is_empty() {
            items.push(("default", "Use the provider default"));
            items.extend(
                support
                    .choices()
                    .iter()
                    .filter_map(|level| level.keyword())
                    .map(|word| (word, level_label(word))),
            );
        }
        items
    }

    /// Indices of items in the active stage: models filtered by `filter`, or
    /// the effort list of the model in focus.
    pub(crate) fn matches(&self) -> Vec<usize> {
        match self.stage {
            Stage::Models => self
                .models
                .iter()
                .enumerate()
                .filter(|(_, choice)| complete::matches_model(&choice.id, &self.filter))
                .map(|(i, _)| i)
                .collect(),
            Stage::Effort | Stage::Current => (0..self.effort_items().len()).collect(),
        }
    }

    /// The composer line the picker is editing, so the typed query, the list
    /// and the command that will be submitted can never disagree.
    pub(crate) fn line(&self) -> String {
        match self.stage {
            Stage::Models => format!("/model {}", self.filter),
            Stage::Effort | Stage::Current => {
                let Some(model) = self.model.as_deref() else {
                    return format!("/model {}", self.filter);
                };
                let items = self.effort_items();
                let Some((word, _)) = items.get(self.selected) else {
                    return format!("/model {model}");
                };
                match *word {
                    KEEP_CURRENT => format!("/model {model}"),
                    effort => format!("/model {model} {effort}"),
                }
            }
        }
    }

    fn selected_item(&self) -> Option<usize> {
        self.matches().get(self.selected).copied()
    }

    #[cfg(test)]
    pub(crate) fn filter(&self) -> &str {
        &self.filter
    }

    pub(crate) fn height(&self) -> u16 {
        if !self.open {
            return 0;
        }
        match self.stage {
            Stage::Models => list::bounded_rows(self.matches().len()),
            Stage::Effort | Stage::Current => {
                u16::try_from(self.effort_items().len()).unwrap_or(u16::MAX)
            }
        }
    }

    pub(crate) fn draw(&self, f: &mut Frame<'_>, area: Rect, app: &oven_app::App) {
        if !self.open {
            return;
        }
        match self.stage {
            Stage::Models => self.draw_models(f, area, app),
            Stage::Effort | Stage::Current => self.draw_effort(f, area),
        }
    }

    /// Handle keys while the picker is open. Every key is consumed so the
    /// frozen input line is never edited.
    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> ModelPickerAction {
        match self.stage {
            Stage::Models => self.handle_models_key(key),
            Stage::Effort | Stage::Current => self.handle_effort_key(key),
        }
    }

    pub(crate) fn paste(&mut self, text: &str) {
        if self.stage != Stage::Models {
            return;
        }
        let cleaned: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if cleaned.is_empty() {
            return;
        }
        self.filter.push_str(&cleaned.to_lowercase());
        self.selected = 0;
    }

    fn handle_models_key(&mut self, key: KeyEvent) -> ModelPickerAction {
        let rows = self.matches().len();
        match key.code {
            KeyCode::Char(ch)
                if !key.modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) =>
            {
                self.filter.push(ch);
                self.selected = 0;
                ModelPickerAction::Handled
            }
            KeyCode::Backspace => {
                self.filter.pop();
                self.selected = 0;
                ModelPickerAction::Handled
            }
            KeyCode::Tab => {
                self.complete_selected();
                ModelPickerAction::Handled
            }
            _ if list::cycle_key(key, &mut self.selected, rows) => ModelPickerAction::Handled,
            KeyCode::Enter if key.modifiers.is_empty() => {
                if let Some(idx) = self.selected_item() {
                    if self.models[idx].effort_support.choices().is_empty() {
                        let line = format!("/model {}", self.models[idx].id);
                        self.close();
                        return ModelPickerAction::Submit(line);
                    }
                    self.model = Some(self.models[idx].id.clone());
                    self.stage = Stage::Effort;
                    self.selected = 0;
                }
                ModelPickerAction::Handled
            }
            KeyCode::Esc => {
                self.close();
                ModelPickerAction::Close
            }
            _ => ModelPickerAction::Handled,
        }
    }

    fn handle_effort_key(&mut self, key: KeyEvent) -> ModelPickerAction {
        let rows = self.effort_items().len();
        match key.code {
            KeyCode::Enter if key.modifiers.is_empty() => {
                if self.model.is_none() {
                    return ModelPickerAction::Handled;
                }
                let line = self.line();
                self.close();
                ModelPickerAction::Submit(line)
            }
            KeyCode::Esc if self.stage == Stage::Current => {
                self.close();
                ModelPickerAction::CloseEffort
            }
            KeyCode::Esc => {
                let back = self
                    .models
                    .iter()
                    .position(|choice| Some(&choice.id) == self.model.as_ref())
                    .unwrap_or(0);
                self.stage = Stage::Models;
                self.model = None;
                self.filter.clear();
                self.selected = back;
                ModelPickerAction::Handled
            }
            _ if list::cycle_key(key, &mut self.selected, rows) => ModelPickerAction::Handled,
            _ => ModelPickerAction::Handled,
        }
    }

    /// Writes the highlighted model into the filter, keeping it highlighted.
    fn complete_selected(&mut self) {
        let Some(idx) = self.selected_item() else {
            return;
        };
        self.filter = self.models[idx].id.clone();
        self.selected = self
            .matches()
            .iter()
            .position(|&matched| matched == idx)
            .unwrap_or(0);
    }

    fn draw_models(&self, f: &mut Frame<'_>, area: Rect, app: &oven_app::App) {
        let indices = self.matches();
        list::draw_choice_list(
            f,
            area,
            EMPTY_HINT,
            indices.iter().map(|&idx| {
                let choice = &self.models[idx];
                let mut label = choice.provider.clone();
                if let Some(metadata) = app.model_metadata(&choice.id) {
                    use std::fmt::Write;
                    if let Some(n) = metadata.context_window {
                        let _ = write!(label, " · ctx {n}");
                    }
                    if let Some(n) = metadata.max_output_tokens {
                        let _ = write!(label, " · out {n}");
                    }
                }
                (wire_id(&choice.id), label)
            }),
            self.selected,
        );
    }

    fn draw_effort(&self, f: &mut Frame<'_>, area: Rect) {
        list::draw_choice_list(f, area, EMPTY_HINT, self.effort_items(), self.selected);
    }
}

/// The label a level word carries in the picker.
fn level_label(word: &str) -> &'static str {
    match word {
        "on" => "Enable reasoning",
        "none" => "Disable reasoning",
        "minimal" => "Minimal reasoning effort",
        "low" => "Low reasoning effort",
        "medium" => "Medium reasoning effort",
        "high" => "High reasoning effort",
        "xhigh" => "Extra-high reasoning effort",
        "max" => "Maximum reasoning effort",
        _ => "Reasoning effort",
    }
}

fn wire_id(slug: &str) -> String {
    ModelId::from(slug).wire_id().to_string()
}
