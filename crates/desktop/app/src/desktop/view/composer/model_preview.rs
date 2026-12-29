use super::{
    Desktop, Icon, Key, LocalSessionId, Session, bar, branch_arrow, column, effort, keyboard,
    model_picker::group_name, ui,
};
use crate::desktop::session::{ModelAction, ModelDetail};
use crate::ui::Scrollable;
use gpui::{App, Context, Div, Keystroke, ScrollHandle, Stateful, div, prelude::*, px, rgb};
use oven_app::ModelChoice;
use oven_llm::{EffortSupport, ModelId, ReasoningEffort};

impl Session {
    fn preview_effort(&self, model: &ModelChoice) -> Option<ReasoningEffort> {
        (ModelId::without_variant(&self.frame.levels.model) == model.id)
            .then(|| self.effective_effort(&model.effort_support))
    }

    fn model_actions<'a>(&self, model: &'a ModelChoice) -> impl Iterator<Item = ModelAction> + 'a {
        let support = &model.effort_support;
        let adjustable = !support.choices().is_empty() && self.missing_provider(model).is_none();
        std::iter::once(ModelAction::Use).chain(
            effort::options(support, self.preview_effort(model))
                .filter(move |_| adjustable)
                .map(ModelAction::Effort),
        )
    }

    fn preview_model<'a>(&'a self, cx: &'a App) -> Option<&'a ModelChoice> {
        self.model_picker(&self.model.read(cx).text)
            .preview(self.model_cursor.as_deref())
    }

    fn open_model_detail(&mut self, target: String) {
        self.model_cursor = Some(target);
        self.model_detail = Some(ModelDetail {
            action: ModelAction::Use,
            scroll: ScrollHandle::new(),
        });
    }
}

impl Desktop {
    pub(super) fn model_preview_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.active else { return false };
        let c = self.sessions.get_mut(&id).unwrap();
        if !c.model_menu || (k.modifiers.shift && k.key != "tab") {
            return false;
        }
        if k.key == "right" && c.model_detail.is_none() {
            // Leave the caret alone until a filtered result is highlighted.
            if c.model_cursor.is_none() && !c.model.read(cx).text.is_empty() {
                return false;
            }
            if let Some(model) = c.preview_model(cx) {
                c.open_model_detail(model.id.clone());
                return true;
            }
        }
        let Some(detail) = &c.model_detail else {
            return false;
        };
        let action = detail.action;
        match k.key.as_str() {
            "left" => c.model_detail = None,
            "up" | "down" | "tab" => {
                let Some(model) = c.preview_model(cx) else {
                    c.model_detail = None;
                    return false;
                };
                let choices: Vec<_> = c.model_actions(model).collect();
                let selected = choices.iter().position(|a| *a == action);
                if let Some(index) =
                    keyboard::next_index(choices.len(), selected, keyboard::backwards(k))
                {
                    let detail = c.model_detail.as_mut().unwrap();
                    detail.action = choices[index];
                    // The model header and capability label sit between actions.
                    detail
                        .scroll
                        .scroll_to_item(if index == 0 { 0 } else { index + 2 });
                }
            }
            "enter" => {
                if let Some(target) = c.model_cursor.clone() {
                    self.apply_model_action(id, &target, action, cx);
                }
            }
            _ => return false,
        }
        true
    }

    // Provider discovery can replace a row between mouse-down and confirmation.
    fn apply_model_action(
        &mut self,
        id: LocalSessionId,
        target: &str,
        action: ModelAction,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(id) {
            return;
        }
        let c = self.sessions.get_mut(&id).unwrap();
        if !c.model_menu || c.read_only() || c.setup.configuring {
            return;
        }
        let Some(model) = c.preview_model(cx).filter(|m| m.id == target) else {
            return;
        };
        if !c.model_actions(model).any(|available| available == action) {
            return;
        }
        match action {
            ModelAction::Use => {
                let choice = model.clone();
                self.activate_model(&choice, cx);
            }
            ModelAction::Effort(level) => {
                let current = &c.frame.levels.model;
                let model = if ModelId::without_variant(current) == model.id {
                    current
                } else {
                    &model.id
                };
                c.select_model(format!("{model} {level}"));
                self.refocus = true;
                cx.notify();
            }
        }
    }

    pub(super) fn model_detail_button(
        &self,
        model: &ModelChoice,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = self.active.unwrap();
        let target = model.id.clone();
        let selector = format!("model-details-{target}");
        self.theme
            .icon_button(
                selector.clone(),
                format!("{} · {target}", self.t(Key::ModelDetails)),
                branch_arrow(self.theme.muted, 14., false),
            )
            .debug_selector(move || selector.clone())
            .w(px(ui::CONTROL))
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.active == Some(id) {
                    let c = s.sessions.get_mut(&id).unwrap();
                    if c.model_menu && !c.read_only() {
                        c.open_model_detail(target.clone());
                        cx.notify();
                    }
                }
            }))
    }

    fn capability(&self, support: &EffortSupport) -> Stateful<Div> {
        let label = match support {
            EffortSupport::Unknown => self.t(Key::UnverifiedEffort).to_owned(),
            EffortSupport::Unsupported => format!(
                "{} · {}",
                self.t(Key::Effort),
                self.t(Key::ReasoningUnsupported)
            ),
            EffortSupport::Fixed => {
                format!("{} · {}", self.t(Key::Effort), self.t(Key::ReasoningFixed))
            }
            EffortSupport::Budget { min, max } => {
                format!("{} · {min}–{max}", self.t(Key::ReasoningBudget))
            }
            EffortSupport::Levels(_) | EffortSupport::Toggle => self.t(Key::Effort).to_owned(),
        };
        self.theme
            .muted(label)
            .id("preview-capability")
            .debug_selector(|| "model-capability".into())
            .px_2()
            .py_1()
            .flex_shrink_0()
            .when(*support == EffortSupport::Unknown, |row| {
                row.tooltip(ui::hint(self.theme, self.t(Key::GenericEffortHint)))
            })
    }

    pub(super) fn model_preview(
        &self,
        c: &Session,
        model: &ModelChoice,
        cx: &Context<Self>,
    ) -> ui::ScrollArea {
        let t = self.theme;
        let id = self.active.unwrap();
        let selector = format!("model-preview-{}", model.id);
        let header =
            column()
                .px_2()
                .py_1()
                .flex_shrink_0()
                .child(
                    bar()
                        .child(Icon::model(&model.id).draw(16.).text_color(rgb(t.muted)))
                        .child(div().min_w_0().flex_1().truncate().child(
                            t.marquee(ModelId::from(model.id.as_str()).wire_id().to_owned()),
                        )),
                )
                .child(
                    bar()
                        .child(
                            t.muted_marquee(group_name(model).to_owned())
                                .truncate()
                                .flex_1()
                                .min_w_0(),
                        )
                        .when_some(model.supports_vision, |row, vision| {
                            row.child(t.muted(self.t(if vision {
                                Key::ImageInput
                            } else {
                                Key::TextOnly
                            })))
                        }),
                );
        let current = c.preview_effort(model);
        let setup = c.missing_provider(model).is_some();
        let mut panel = column()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .child(header);
        for action in c.model_actions(model) {
            let (selector, label, selected) = match action {
                ModelAction::Use => (
                    "model-use".to_owned(),
                    self.t(if setup {
                        Key::ConnectProvider
                    } else {
                        Key::UseModel
                    })
                    .to_owned(),
                    false,
                ),
                ModelAction::Effort(level) => (
                    format!("model-effort-{level}"),
                    effort::label(level, self.lang),
                    current == Some(level),
                ),
            };
            let focused = c
                .model_detail
                .as_ref()
                .is_some_and(|detail| detail.action == action);
            let target = model.id.clone();
            panel = panel.child(
                t.menu_option(selector.clone(), label, selected, focused)
                    .debug_selector(move || selector.clone())
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.apply_model_action(id, &target, action, cx)
                    })),
            );
            if action == ModelAction::Use {
                panel = panel.child(self.capability(&model.effort_support));
            }
        }
        match &c.model_detail {
            Some(detail) => panel.scrollable_with(&detail.scroll),
            None => panel.scrollable(),
        }
        .flex_1()
        .min_h_0()
    }
}
