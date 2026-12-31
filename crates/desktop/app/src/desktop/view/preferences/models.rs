use super::{CARD_RADIUS, Desktop, Div, Icon, Key, Panel, Session, bar, column, menu_arrow, ui};
use crate::desktop::preferences::provider::configured;
use crate::desktop::view::composer::choice_provider;
use crate::runtime::preferences::Onboarding;
use gpui::{Context, FontWeight, Stateful, div, prelude::*, px, rgb};
use oven_app::ModelChoice;
use oven_llm::{ModelId, ProviderName};
use oven_models::Catalog;
use std::collections::BTreeMap;

// A connection exists independently of discovery. Use its canonical slug even
// when two billing presets share a display name or a provider has no rows.
fn connections(session: &Session) -> Vec<(&str, Vec<&ModelChoice>)> {
    let active = session.current_provider();
    let mut groups: BTreeMap<&str, Vec<&ModelChoice>> = session
        .frame
        .levels
        .configured_providers
        .iter()
        .map(String::as_str)
        .chain(active)
        .map(|name| (name, Vec::new()))
        .collect();
    for choice in session.model_choices() {
        if let Some(models) = groups.get_mut(choice_provider(choice).slug()) {
            models.push(choice);
        }
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(slug, _)| Some(*slug) != active);
    groups
}

impl Desktop {
    fn model_control(&self, button: Stateful<Div>) -> Stateful<Div> {
        button
            .focusable()
            .tab_stop(true)
            .focus_visible(|s| s.border_1().border_color(rgb(self.theme.focus)))
    }

    pub(super) fn add_provider_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let label = self.t(Key::AddProvider);
        self.model_control(
            self.theme
                .button("settings-provider", label, true)
                .debug_selector(|| "settings-provider".into())
                .occlude()
                .flex_row_reverse()
                .gap_1()
                .child(Icon::Plus.draw(15.).text_color(rgb(self.theme.page)))
                .on_click(cx.listener(|s, _, _, cx| s.open_panel(Panel::Providers, cx))),
        )
    }

    pub(super) fn model_preferences(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let Some(session) = self.active_session() else {
            return column()
                .gap_2()
                .child(self.settings_hint(Key::SetupHint))
                .child(
                    self.model_control(
                        t.nav("settings-guide", Icon::Oven, self.t(Key::RestartGuide))
                            .debug_selector(|| "settings-guide".into())
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.close_settings(cx);
                                s.start_onboarding(Onboarding::Welcome, cx);
                            })),
                    ),
                )
                .child(
                    self.model_control(
                        t.nav("settings-open", Icon::Folder, self.t(Key::Open))
                            .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
                    ),
                );
        };
        let providers = connections(session);
        if providers.is_empty() {
            return self.settings_card([column()
                .p_6()
                .items_center()
                .gap_2()
                .child(Icon::BrainCog.draw(24.).text_color(rgb(t.muted)))
                .child(self.settings_hint(Key::NoProviders))]);
        }
        let catalog = oven_models::snapshot();
        column()
            .gap_3()
            .child(self.settings_hint(Key::ModelSwitchHint))
            .children(
                providers
                    .into_iter()
                    .map(|(slug, models)| self.provider_card(session, &catalog, slug, models, cx)),
            )
    }

    fn provider_card(
        &self,
        session: &Session,
        catalog: &Catalog,
        slug: &str,
        models: Vec<&ModelChoice>,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let levels = &session.frame.levels;
        let current = session.current_provider() == Some(slug);
        let expanded = self.preferences.expanded_provider.as_deref() == Some(slug);
        let provider = ProviderName::from(slug);
        let settings = levels.provider_settings.get(slug);
        let endpoint = settings
            .and_then(|s| s.base_url.as_deref())
            .or_else(|| settings.and_then(|s| s.protocol)?.local_url())
            .or_else(|| oven_llm::ProviderKind::local_preset(slug)?.local_url());
        let name = self.connection_label(catalog, &provider, endpoint);
        let count = self.lang.model_count(models.len());
        let title = bar()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t.marquee(name.clone())),
            )
            .when(current, |b| {
                b.child(t.shortcut(self.t(Key::ProjectCurrent)).text_size(px(11.)))
            });
        let id = format!("provider-group-{slug}");
        let target = slug.to_owned();
        let mut description = format!("{name} · {count}");
        if current {
            description.push_str(&format!(" · {}", self.t(Key::ProjectCurrent)));
        }
        let toggle = self.model_control(
            t.control(id.clone())
                .debug_selector(move || id.clone())
                .aria_expanded(expanded)
                .aria_label(description)
                .flex_1()
                .min_w_0()
                .h(px(58.))
                .px_2()
                .gap_3()
                .justify_start()
                .child(menu_arrow(t.muted, 14., expanded))
                .child(Icon::provider(slug).draw(22.).text_color(rgb(t.muted)))
                .child(
                    column().flex_1().gap_1().child(title).child(
                        t.muted_marquee(
                            endpoint
                                .unwrap_or_else(|| self.t(Key::Configured))
                                .to_owned(),
                        )
                        .truncate(),
                    ),
                )
                .child(t.muted(count).flex_shrink_0())
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.preferences.expanded_provider = (!expanded).then(|| target.clone());
                    cx.notify();
                })),
        );
        let edit_id = format!("edit-provider-{slug}");
        let edit = self.model_control(
            t.icon_button(
                edit_id.clone(),
                format!("{} · {name}", self.t(Key::ProviderSettings)),
                Icon::Gear.draw(17.).text_color(rgb(t.muted)),
            )
            .debug_selector(move || edit_id.clone())
            .w(px(ui::CONTROL))
            .on_click(cx.listener(move |s, _, _, cx| {
                s.edit_connection(&provider, None, true, cx);
            })),
        );
        let header = bar()
            .p_1()
            .pr_3()
            .gap_1()
            .rounded(px(CARD_RADIUS))
            .child(toggle)
            .child(edit);
        if !expanded {
            return self.settings_card([header]);
        }
        let active = session.active_model().map(ModelId::without_variant);
        let provider = ProviderName::from(slug);
        let add = self.model_control(
            t.nav("add-model", Icon::Plus, self.t(Key::Configure))
                .gap_2()
                .debug_selector(|| "add-model".into())
                .on_click(
                    cx.listener(move |s, _, _, cx| s.edit_connection(&provider, None, false, cx)),
                ),
        );
        let rows = column()
            .p_2()
            .gap_1()
            .child(bar().child(add))
            .when(models.is_empty(), |rows| {
                rows.child(self.settings_hint(Key::NoProviderModels).px_2().py_2())
            })
            .children(
                models
                    .into_iter()
                    .map(|m| self.model_settings_row(m, Some(m.id.as_str()) == active, cx)),
            );
        self.settings_card([header, rows])
    }

    fn model_settings_row(
        &self,
        choice: &ModelChoice,
        current: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let model = ModelId::from(choice.id.as_str());
        let provider = choice_provider(choice);
        let id = format!("edit-model-{}", choice.id);
        let label = self.t(Key::EditModel);
        let mut hint = format!("{label} · {}", choice.id);
        if current {
            hint.push_str(&format!(" · {}", self.t(Key::ActiveModel)));
        }
        self.model_control(
            t.control(id.clone())
                .debug_selector(move || id.clone())
                .aria_label(hint.clone())
                .tooltip(ui::hint(t, hint))
                .h(px(36.))
                .pl_3()
                .pr_3()
                .gap_3()
                .child(Icon::BrainCog.draw(15.).text_color(rgb(t.muted)))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(t.marquee(model.wire_id().to_owned())),
                )
                .when(current, |b| {
                    b.child(t.muted(self.t(Key::ActiveModel)).flex_shrink_0())
                })
                .when_some(choice.supports_vision, |b, vision| {
                    b.child(
                        t.muted(self.t(if vision {
                            Key::ImageInput
                        } else {
                            Key::TextOnly
                        }))
                        .flex_shrink_0(),
                    )
                })
                .child(Icon::SlidersHorizontal.draw(15.).text_color(rgb(t.muted)))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.edit_connection(&provider, Some(model.wire_id()), false, cx);
                })),
        )
    }

    fn edit_connection(
        &mut self,
        provider: &ProviderName,
        model: Option<&str>,
        manage: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.active_session_mut() else {
            return;
        };
        if session.setup.configuring || !configured(&session.frame.levels, provider) {
            return;
        }
        session.prepare_setup(provider.clone(), model, cx);
        if manage {
            session.setup.manage_connection(cx);
        }
        self.open_panel(Panel::Setup, cx);
    }
}
