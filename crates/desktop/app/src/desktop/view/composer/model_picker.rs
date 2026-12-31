use super::*;
use crate::desktop::preferences::provider::configured;
use oven_app::ModelChoice;
use oven_llm::{ModelId, ProviderName};
use std::collections::BTreeMap;

pub(in crate::desktop::view) struct ModelPicker<'a> {
    pub active: &'a str,
    pub query: &'a str,
    pub groups: Vec<(&'a str, Vec<&'a ModelChoice>)>,
}

pub(super) fn group_name(choice: &ModelChoice) -> &str {
    choice
        .provider
        .strip_prefix("Custom(")
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(&choice.provider)
}

pub(in crate::desktop::view) fn choice_provider(choice: &ModelChoice) -> ProviderName {
    let name = choice
        .id
        .split_once('/')
        .map_or_else(|| group_name(choice), |(slug, _)| slug);
    ProviderName::from(name)
}

fn matches_filter(model: &ModelChoice, filter: &str) -> bool {
    filter.is_empty()
        || model.id.to_lowercase().contains(filter)
        || model.provider.to_lowercase().contains(filter)
}

impl Session {
    pub(super) fn missing_provider(&self, choice: &ModelChoice) -> Option<ProviderName> {
        let levels = &self.frame.levels;
        let provider = choice_provider(choice);
        (!configured(levels, &provider)).then_some(provider)
    }

    pub(in crate::desktop::view) fn model_choices(&self) -> impl Iterator<Item = &ModelChoice> {
        // The runtime also inserts its current ID into the catalog before setup.
        let levels = &self.frame.levels;
        let fallback = levels
            .provider
            .needs_setup()
            .then(|| ModelId::without_variant(&levels.model));
        levels
            .models
            .iter()
            .filter(move |m| Some(m.id.as_str()) != fallback)
    }

    pub(in crate::desktop::view) fn model_picker<'a>(&'a self, query: &'a str) -> ModelPicker<'a> {
        ModelPicker::new(
            self.model_choices(),
            self.active_model().unwrap_or_default(),
            query,
        )
    }

    pub(super) fn preview_model<'a>(&'a self, cx: &'a App) -> Option<&'a ModelChoice> {
        let query = self.model.read(cx).text.trim();
        let Some(id) = &self.model_cursor else {
            return self.model_picker(query).preview(None);
        };
        // Recheck the exact target without grouping the entire catalog for each effort key.
        self.model_choices()
            .find(|m| m.id == *id)
            .filter(|m| matches_filter(m, &query.to_lowercase()))
    }
}

impl<'a> ModelPicker<'a> {
    fn new(
        models: impl IntoIterator<Item = &'a ModelChoice>,
        model: &'a str,
        query: &'a str,
    ) -> Self {
        let active = ModelId::without_variant(model);
        let query = query.trim();
        let filter = query.to_lowercase();
        let mut groups = BTreeMap::<&str, Vec<&ModelChoice>>::new();
        for m in models {
            if matches_filter(m, &filter) {
                groups.entry(group_name(m)).or_default().push(m);
            }
        }
        let mut groups: Vec<_> = groups.into_iter().collect();
        groups.sort_by_key(|(_, models)| !models.iter().any(|m| m.id == active));
        Self {
            active,
            query,
            groups,
        }
    }

    pub fn valid_id(&self) -> bool {
        !self.query.is_empty() && !self.query.contains(char::is_whitespace)
    }

    pub(super) fn preview(&self, cursor: Option<&str>) -> Option<&'a ModelChoice> {
        let mut choices = self
            .groups
            .iter()
            .flat_map(|(_, models)| models.iter().copied());
        if let Some(id) = cursor {
            return choices.find(|m| m.id == id);
        }
        choices
            .clone()
            .find(|m| m.id == self.query)
            .or_else(|| choices.clone().find(|m| m.id == self.active))
            .or_else(|| choices.next())
    }
}

impl Desktop {
    pub(in crate::desktop) fn picker_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.model_preview_key(k, cx) {
            return true;
        }
        let Some(id) = self.active else { return false };
        let c = self.sessions.get_mut(&id).unwrap();
        let reverse = keyboard::backwards(k);
        let confirm = k.key == "enter";
        if !matches!(k.key.as_str(), "up" | "down" | "tab" | "enter")
            || (confirm && k.modifiers.shift)
        {
            return false;
        }
        if c.panel() == Panel::Providers && !c.setup.configuring {
            let choices = preferences::provider_choices(c, &oven_models::snapshot(), cx);
            let current = choices
                .iter()
                .position(|p| Some(p) == c.provider_cursor.as_ref());
            if confirm {
                if let Some(i) = current.or_else(|| {
                    (choices.len() > 1 && !c.provider_filter.read(cx).text.trim().is_empty())
                        .then_some(0)
                }) {
                    c.configure(choices[i].clone(), cx);
                    self.refocus = true;
                }
            } else if let Some(i) = keyboard::next_index(choices.len(), current, reverse) {
                c.provider_cursor = Some(choices[i].clone());
                c.provider_scroll.scroll_to_item(i);
            }
            return true;
        }
        if !c.model_menu {
            return false;
        }
        let picker = c.model_picker(&c.model.read(cx).text);
        let query = picker.query;
        if query.is_empty() && confirm && c.model_cursor.is_none() {
            return true;
        }
        // Each group heading occupies one additional child in the scroll container.
        let results: Vec<_> = picker
            .groups
            .into_iter()
            .enumerate()
            .flat_map(|(group, (_, choices))| choices.into_iter().map(move |m| (group, m)))
            .collect();
        let current = results
            .iter()
            .position(|(_, m)| Some(&m.id) == c.model_cursor.as_ref());
        if confirm {
            if c.model_cursor.is_some() && current.is_none() {
                return true;
            }
            if results.is_empty() && query.contains(char::is_whitespace) {
                return true;
            }
            let Some(i) = current
                .or_else(|| results.iter().position(|(_, m)| m.id == query))
                .or_else(|| (results.len() == 1).then_some(0))
            else {
                // Ambiguous searches require an explicit choice. Unlisted IDs still work.
                if results.is_empty() {
                    c.select_model(query.to_owned());
                    self.refocus = true;
                }
                return true;
            };
            let choice = results[i].1.clone();
            self.activate_model(&choice, cx);
        } else if let Some(i) = keyboard::next_index(results.len(), current, reverse) {
            let (group, choice) = results[i];
            c.model_cursor = Some(choice.id.clone());
            c.model_scroll.scroll_to_item(group + i + 1);
        }
        true
    }

    fn model_row(&self, m: &ModelChoice, active: &str, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let id = self.active.unwrap();
        let model = m.clone();
        let focused = self.sessions[&id].model_cursor.as_ref() == Some(&m.id);
        let selected = m.id == active;
        let label = ModelId::from(m.id.as_str()).wire_id().to_owned();
        let qualified = m.id.as_str() != label;
        let image_hint = m.supports_vision.map(|supported| {
            self.t(if supported {
                Key::ImageInput
            } else {
                Key::TextOnly
            })
        });
        t.menu_item(m.id.clone(), selected, focused)
            .debug_selector(|| format!("model-choice-{}", m.id))
            .when(self.split_model_menu(), |row| {
                let target = m.id.clone();
                row.on_hover(cx.listener(move |s, inside: &bool, _, cx| {
                    if !*inside || s.active != Some(id) {
                        return;
                    }
                    let c = s.sessions.get_mut(&id).unwrap();
                    if c.model_menu && c.model_cursor.as_deref() != Some(&target) {
                        c.model_cursor = Some(target.clone());
                        c.model_detail = None;
                        cx.notify();
                    }
                }))
            })
            .aria_label(
                image_hint.map_or_else(|| m.id.clone(), |hint| format!("{} · {hint}", m.id)),
            )
            .when(qualified, |b| b.tooltip(ui::hint(t, m.id.clone())))
            .child(Icon::model(&m.id).draw(16.).text_color(rgb(t.muted)))
            .child(div().min_w_0().flex_1().truncate().child(t.marquee(label)))
            .when_some(image_hint, |b, hint| b.child(t.muted(hint).flex_shrink_0()))
            .child(t.menu_check(selected))
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.active != Some(id) {
                    return;
                }
                s.activate_model(&model, cx);
            }))
    }

    fn model_result(
        &self,
        choice: &ModelChoice,
        active: &str,
        narrow: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let row = self.model_row(choice, active, cx);
        if narrow {
            bar()
                .gap_0()
                .child(row.flex_1())
                .child(self.model_detail_button(choice, cx))
                .into_any_element()
        } else {
            row.into_any_element()
        }
    }

    pub(in crate::desktop) fn activate_model(
        &mut self,
        choice: &ModelChoice,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active else { return };
        let session = self.sessions.get_mut(&id).unwrap();
        if !session.model_menu
            || session.read_only()
            || session.setup.configuring
            || !session
                .model_choices()
                .any(|m| m.id == choice.id && m.provider == choice.provider)
        {
            return;
        }
        if let Some(provider) = session.missing_provider(choice) {
            let model = ModelId::from(choice.id.as_str());
            session.prepare_setup(provider, Some(model.wire_id()), cx);
            self.open_panel(Panel::Setup, cx);
            return;
        }
        session.select_model(choice.id.clone());
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn model_list(
        &self,
        id: &'static str,
        c: &Session,
        picker: ModelPicker<'_>,
        cx: &Context<Self>,
    ) -> ui::ScrollArea {
        let ModelPicker {
            groups,
            active,
            query,
        } = picker;
        let t = self.theme;
        let mut rows = column();
        if groups.is_empty() {
            rows = rows.child(
                t.muted(self.t(if query.is_empty() {
                    Key::NoModels
                } else {
                    Key::NoModelMatch
                }))
                .py_6()
                .text_center(),
            );
        }
        let narrow = !self.split_model_menu();
        for (index, (name, choices)) in groups.into_iter().enumerate() {
            let provider = name.to_owned();
            rows = rows.child(
                bar()
                    .id(("model-provider", index))
                    .px_2()
                    .h(px(30.))
                    .text_size(px(12.))
                    .text_color(rgb(t.muted))
                    .font_weight(FontWeight::MEDIUM)
                    .child(div().min_w_0().truncate().child(t.marquee(provider)))
                    .child(t.muted(choices.len().to_string())),
            );
            rows = rows.children(
                choices
                    .into_iter()
                    .map(|m| self.model_result(m, active, narrow, cx)),
            );
        }
        rows.id(id).scrollable_with(&c.model_scroll).flex_1()
    }
}

#[cfg(test)]
mod tests {
    use super::{ModelChoice, ModelPicker};

    #[test]
    fn custom_id_requires_a_single_nonempty_token() {
        let picker = ModelPicker::new(&[], "proxy/model:responses", "  custom/新模型  ");
        assert_eq!(picker.active, "proxy/model");
        assert_eq!(picker.query, "custom/新模型");
        assert!(picker.valid_id());
        assert!(picker.groups.is_empty());
        for query in ["", "  ", "two words", "model\tname"] {
            assert!(!ModelPicker::new(&[], "", query).valid_id());
        }
    }

    #[test]
    fn groups_interleaved_models_and_keeps_qualified_ids() {
        let model = |provider: &str, id: &str| ModelChoice {
            supports_vision: None,
            provider: provider.into(),
            id: id.into(),
            effort_support: Default::default(),
        };
        let models = [
            model("Custom(proxy)", "proxy/shared"),
            model("OpenAI", "openai/shared"),
            model("Custom(proxy)", "proxy/second"),
        ];
        for (provider, id, expected) in [
            ("Custom(proxy)", "local", "proxy"),
            ("OpenAI", "bare", "openai"),
            ("Custom(ark)", "volcengine/doubao", "volcengine"),
        ] {
            assert_eq!(
                super::choice_provider(&model(provider, id)).slug(),
                expected
            );
        }
        let all = ModelPicker::new(&models, "openai/shared", "").groups;
        assert_eq!(all[0].0, "OpenAI");
        assert_eq!(all[1].0, "proxy");
        assert_eq!(all[1].1.len(), 2);
        let filtered = ModelPicker::new(&models, "proxy/shared", " SHARED ").groups;
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].1[0].id, "proxy/shared");
        assert_eq!(ModelPicker::new(&models, "", "PROXY").groups[0].1.len(), 2);
    }
}
