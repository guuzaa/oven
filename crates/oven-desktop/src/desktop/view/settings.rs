use super::*;
use oven_app::ModelChoice;
use oven_llm::{ModelId, ProviderKind, ProviderName};
use std::collections::BTreeMap;

pub(super) fn groups<'a>(
    models: &'a [ModelChoice],
    active: &str,
    query: &str,
) -> Vec<(&'a str, Vec<&'a ModelChoice>)> {
    let query = query.trim().to_lowercase();
    let mut groups = BTreeMap::<&str, Vec<&ModelChoice>>::new();
    for m in models {
        if m.id.to_lowercase().contains(&query) || m.provider.to_lowercase().contains(&query) {
            let provider = m
                .provider
                .strip_prefix("Custom(")
                .and_then(|s| s.strip_suffix(')'))
                .unwrap_or(&m.provider);
            groups.entry(provider).or_default().push(m);
        }
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(_, models)| !models.iter().any(|m| m.id == active));
    groups
}

fn providers(configured: &[String]) -> impl Iterator<Item = ProviderName> + '_ {
    let saved_custom = configured
        .iter()
        .map(|s| ProviderName::from(s.as_str()))
        .filter(|p| matches!(p, ProviderName::Custom(_)));
    ProviderName::known()
        .iter()
        .cloned()
        .chain(saved_custom)
        .chain([ProviderName::Custom(String::new())])
}

fn provider_title(name: &ProviderName) -> String {
    match name {
        ProviderName::Custom(id) => id.clone(),
        ProviderName::Grok => "xAI · Grok".into(),
        ProviderName::Moonshot => "Moonshot · Kimi".into(),
        ProviderName::Zhipu => "Zhipu · GLM".into(),
        _ => name.to_string(),
    }
}

impl Desktop {
    pub(in crate::desktop) fn picker_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.active else { return false };
        let c = self.chats.get_mut(&id).unwrap();
        let reverse = k.key == "up" || (k.key == "tab" && k.modifiers.shift);
        let confirm = k.key == "enter";
        if !matches!(k.key.as_str(), "up" | "down" | "tab" | "enter")
            || (confirm && k.modifiers.shift)
        {
            return false;
        }
        if c.panel() == Panel::Providers && !c.setup.configuring {
            let choices: Vec<_> = providers(&c.frame.levels.configured_providers).collect();
            let current = choices
                .iter()
                .position(|p| Some(p) == c.provider_cursor.as_ref());
            if confirm {
                if let Some(i) = current {
                    c.configure(choices[i].clone(), cx);
                    self.refocus = true;
                }
            } else if let Some(i) = keyboard::next_index(choices.len(), current, reverse) {
                c.provider_cursor = Some(choices[i].clone());
                c.provider_scroll.scroll_to_item(i);
            }
            return true;
        }
        if c.panel() != Panel::Models && !c.model_menu {
            return false;
        }
        let query = c.model.read(cx).text.trim();
        if query.is_empty() && confirm && c.model_cursor.is_none() {
            return true;
        }
        let active = c.frame.levels.model.split(':').next().unwrap_or_default();
        // Each group heading occupies one additional child in the scroll container.
        let results: Vec<_> = groups(&c.frame.levels.models, active, query)
            .into_iter()
            .enumerate()
            .flat_map(|(group, (_, choices))| choices.into_iter().map(move |m| (group, m)))
            .collect();
        let current = results
            .iter()
            .position(|(_, m)| Some(&m.id) == c.model_cursor.as_ref());
        if confirm {
            if results.is_empty() && query.contains(char::is_whitespace) {
                return true;
            }
            let Some(i) = current
                .or_else(|| results.iter().position(|(_, m)| m.id == query))
                .or_else(|| (results.len() == 1).then_some(0))
            else {
                // Ambiguous searches require an explicit choice. Unlisted IDs still work.
                if c.model_menu && results.is_empty() {
                    c.select_model(query.to_owned());
                    self.refocus = true;
                    return true;
                }
                return !results.is_empty();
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

    pub(super) fn providers(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        if c.setup.configuring {
            return column()
                .flex_1()
                .p_6()
                .child(t.muted(self.t(Key::Connecting)));
        }
        let configured = &c.frame.levels.configured_providers;
        let mut list = column()
            .id("providers")
            .track_scroll(&c.provider_scroll)
            .flex_1()
            .overflow_y_scroll()
            .gap_1();
        let providers = providers(configured);
        for (i, provider) in providers.enumerate() {
            let focused = c.provider_cursor.as_ref() == Some(&provider);
            let custom = provider.slug().is_empty();
            let saved = configured.iter().any(|s| s == provider.slug());
            let label = if custom {
                self.t(Key::CustomProvider).to_owned()
            } else {
                provider_title(&provider)
            };
            let hint = if saved {
                self.t(Key::Configured)
            } else if custom {
                self.t(Key::CustomHint)
            } else {
                provider.default_model().unwrap_or(self.t(Key::ProxyHint))
            };
            list = list.child(
                self.action(("provider", i), label, false, cx, move |c, cx| {
                    c.configure(provider.clone(), cx)
                })
                .h(px(46.))
                .aria_selected(focused)
                .when(focused, |b| {
                    b.bg(rgb(t.selected)).border_1().border_color(rgb(t.focus))
                })
                .justify_start()
                .font_weight(FontWeight::MEDIUM)
                .when(custom, |b| b.mt_2())
                .when(custom && !focused, |b| {
                    b.border_1().border_color(rgb(t.line))
                })
                .child(div().flex_1())
                .child(t.muted(hint).truncate())
                .child(Icon::Forward.draw(15.)),
            );
        }
        column()
            .flex_1()
            .p_6()
            .gap_3()
            .when(!c.in_settings(), |b| {
                b.child(heading(self.t(Key::Providers)))
            })
            .child(t.muted(self.t(Key::SetupHint)))
            .child(t.muted(self.t(Key::Options)))
            .child(list)
            .child(
                self.panel_button("model-list", self.t(Key::Models), Panel::Models, cx)
                    .bg(rgb(t.surface)),
            )
    }

    pub(super) fn setup(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let setup = &c.setup;
        let preset = setup.preset.as_ref();
        let custom = preset.is_none();
        let name = preset
            .map(provider_title)
            .unwrap_or_else(|| self.t(Key::CustomProvider).to_owned());
        let field = |label, input: &Entity<Field>| {
            column()
                .gap_1()
                .flex_shrink_0()
                .child(t.muted(self.t(label)))
                .child(
                    t.field(input, w, cx)
                        .when(setup.invalid.as_ref() == Some(input), |f| {
                            f.border_color(rgb(t.bad))
                        }),
                )
        };
        let mut form = column()
            .w_full()
            .max_w(px(536.))
            .flex_shrink_0()
            .gap_3()
            .child(heading(name))
            .child(t.muted(self.t(Key::SetupHint)));
        if custom {
            let mut protocols = bar().gap_1();
            for (kind, label) in [
                (ProviderKind::Completions, "Chat Completions"),
                (ProviderKind::Responses, "Responses"),
            ] {
                let selected = setup.protocol == kind;
                protocols = protocols.child(
                    self.action(label, label, false, cx, move |c, _| c.setup.protocol = kind)
                        .aria_selected(selected)
                        .bg(rgb(t.faint))
                        .when(selected, |b| {
                            b.bg(rgb(t.selected))
                                .child(Icon::Check.draw(14.).text_color(rgb(t.ink)))
                        }),
                );
            }
            form = form.child(field(Key::ProviderName, &setup.provider)).child(
                column()
                    .gap_1()
                    .child(t.muted(self.t(Key::Protocol)))
                    .child(protocols),
            );
        } else if preset == Some(&ProviderName::Anthropic) {
            form = form.child(
                t.muted(self.t(Key::ProxyHint))
                    .bg(rgb(t.surface))
                    .p_2()
                    .rounded(px(ui::RADIUS)),
            );
        } else if preset.is_some_and(|p| {
            c.frame
                .levels
                .configured_providers
                .iter()
                .any(|n| n == p.slug())
        }) {
            form = form.child(t.muted(self.t(Key::SavedDefaults)));
        }
        form = form
            .child(field(Key::ApiCredential, &setup.key))
            .child(field(Key::ModelId, &setup.model));
        if let Some(p) = preset {
            let models = p.known_models();
            if !models.is_empty() {
                let mut choices = bar().flex_wrap().gap_1();
                for (i, m) in models.into_iter().enumerate() {
                    let id = m.id;
                    choices = choices.child(
                        self.action(("suggest", i), id.clone(), false, cx, move |c, cx| {
                            c.setup.model.update(cx, |f, cx| f.set(id.clone(), cx));
                        })
                        .bg(rgb(t.surface))
                        .text_size(px(12.))
                        .h(px(28.))
                        .px_2(),
                    );
                }
                form = form.child(choices);
            }
        }
        form = form.child(field(Key::BaseUrl, &setup.endpoint));
        if custom {
            form = form.child(
                bar()
                    .gap_3()
                    .child(field(Key::WindowLimit, &setup.window).flex_1())
                    .child(field(Key::OutputLimit, &setup.output).flex_1()),
            );
        }
        column()
            .flex_1()
            .child(
                div()
                    .id("setup-scroll")
                    .track_scroll(&setup.scroll)
                    .size_full()
                    .overflow_y_scroll()
                    .child(column().items_center().px_6().py_4().child(form)),
            )
            .child(
                bar()
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .px_6()
                    .py_3()
                    .justify_end()
                    .when(setup.configuring, |b| {
                        b.child(t.muted(self.t(Key::Connecting)))
                    })
                    .when(!c.frame.levels.phase.is_idle(), |b| {
                        b.child(t.muted(self.t(Key::WaitForTurn)))
                    })
                    .when(!setup.configuring && c.frame.levels.phase.is_idle(), |b| {
                        let label = if c.error().is_some() {
                            Key::Retry
                        } else {
                            Key::SaveModel
                        };
                        b.child(self.action("save", self.t(label), true, cx, Chat::send))
                    }),
            )
    }

    pub(super) fn model_row(
        &self,
        m: &ModelChoice,
        active: &str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let id = self.active.unwrap();
        let model = m.clone();
        let focused =
            !self.preferences.open && self.chats[&id].model_cursor.as_ref() == Some(&m.id);
        let selected = m.id == active;
        let label = ModelId::from(m.id.as_str()).wire_id().to_owned();
        t.button(m.id.clone(), label, false)
            .aria_label(m.id.clone())
            .tooltip(ui::hint(t, m.id.clone()))
            .when(focused, |b| {
                b.bg(rgb(t.selected)).border_1().border_color(rgb(t.focus))
            })
            .aria_selected(selected || focused)
            .justify_start()
            .h(px(36.))
            .pl_4()
            .when(selected, |b| {
                b.bg(rgb(t.selected))
                    .child(div().flex_1())
                    .child(Icon::Check.draw(16.).text_color(rgb(t.ink)))
            })
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.active != Some(id) {
                    return;
                }
                s.activate_model(&model, cx);
            }))
    }

    pub(in crate::desktop) fn activate_model(
        &mut self,
        choice: &ModelChoice,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active else { return };
        let settings = self.in_settings();
        let chat = self.chats.get_mut(&id).unwrap();
        if settings {
            if chat.setup.configuring {
                return;
            }
            let model = ModelId::from(choice.id.as_str());
            let provider = ProviderName::from(model.vendor().unwrap_or(&choice.provider));
            chat.prepare_setup(provider, Some(model.wire_id()), cx);
            self.open_panel(Panel::Setup, cx);
        } else {
            chat.select_model(choice.id.clone());
            self.refocus = true;
            cx.notify();
        }
    }

    pub(super) fn model_groups(
        &self,
        groups: Vec<(&str, Vec<&ModelChoice>)>,
        active: &str,
        query: &str,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let mut rows = column().gap_1();
        if groups.is_empty() {
            return rows.child(
                t.muted(self.t(if query.is_empty() {
                    Key::NoModels
                } else {
                    Key::NoModelMatch
                }))
                .py_6()
                .text_center(),
            );
        }
        let id = self.active.unwrap();
        let searching = self.chats[&id].model_menu
            || !query.trim().is_empty()
            || (!self.preferences.open && self.chats[&id].model_cursor.is_some());
        let expanded_provider = if self.preferences.open {
            self.preferences.expanded_provider.as_deref()
        } else {
            self.chats[&id].expanded_provider.as_deref()
        };
        for (index, (name, choices)) in groups.into_iter().enumerate() {
            let current = choices.iter().find(|m| m.id == active);
            let expanded = searching || expanded_provider == Some(name);
            let provider = name.to_owned();
            if searching {
                rows = rows.child(
                    bar()
                        .px_2()
                        .h(px(30.))
                        .child(provider)
                        .child(t.muted(choices.len().to_string())),
                );
            } else {
                rows = rows.child(
                    t.button(("model-group", index), provider.clone(), false)
                        .aria_expanded(expanded)
                        .justify_start()
                        .h(px(38.))
                        .bg(rgb(t.faint))
                        .font_weight(FontWeight::MEDIUM)
                        .child(div().flex_1())
                        .when_some(current, |b, m| {
                            b.child(
                                t.muted(ModelId::from(m.id.as_str()).wire_id().to_owned())
                                    .truncate(),
                            )
                            .child(Icon::Check.draw(14.).text_color(rgb(t.ink)))
                        })
                        .child(t.muted(choices.len().to_string()))
                        .child(if expanded { Icon::Up } else { Icon::Down }.draw(14.))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if s.active != Some(id) {
                                return;
                            }
                            let next = (!expanded).then(|| provider.clone());
                            if s.preferences.open {
                                s.preferences.expanded_provider = next;
                            } else {
                                s.chats.get_mut(&id).unwrap().expanded_provider = next;
                            }
                            cx.notify();
                        })),
                );
            }
            if searching {
                for model in choices {
                    let row = self.model_row(model, active, cx);
                    rows = if self.chats[&id].model_menu {
                        rows.child(self.menu_row(model, row, cx))
                    } else {
                        rows.child(row)
                    };
                }
            } else if expanded {
                rows = rows.child(
                    column()
                        .pl_3()
                        .flex_shrink_0()
                        .children(choices.into_iter().map(|m| self.model_row(m, active, cx))),
                );
            }
        }
        rows
    }

    pub(super) fn models(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let levels = &c.frame.levels;
        let active = levels.model.split(':').next().unwrap_or_default();
        let query = c.model.read(cx).text.trim();
        let choices = groups(&levels.models, active, query);
        let has_matches = !choices.is_empty();
        let rows = self
            .model_groups(choices, active, query, cx)
            .id("choices")
            .track_scroll(&c.model_scroll)
            .flex_1()
            .overflow_y_scroll();
        column()
            .flex_1()
            .gap_3()
            .p_6()
            .child(
                bar()
                    .when(!c.in_settings(), |b| b.child(heading(self.t(Key::Models))))
                    .child(div().flex_1())
                    .child(
                        self.panel_button("setup", self.t(Key::Configure), Panel::Providers, cx)
                            .bg(rgb(t.surface))
                            .flex_row_reverse()
                            .child(Icon::New.draw(16.)),
                    ),
            )
            .child(
                t.muted(format!(
                    "{}   {}",
                    self.t(Key::ActiveModel),
                    if levels.model.is_empty() {
                        self.t(Key::NotSelected)
                    } else {
                        &levels.model
                    }
                ))
                .truncate(),
            )
            .child(
                bar()
                    .child(div().flex_1().min_w_0().child(t.field(&c.model, w, cx)))
                    .when(
                        c.model_cursor.is_none()
                            && !query.is_empty()
                            && !query.contains(char::is_whitespace),
                        |b| {
                            b.child(self.action(
                                "switch",
                                self.t(Key::Switch),
                                true,
                                cx,
                                Chat::send,
                            ))
                        },
                    ),
            )
            .when(has_matches, |b| {
                b.child(t.muted(self.t(if c.in_settings() {
                    Key::EditModelKeys
                } else {
                    Key::ModelKeys
                })))
            })
            .child(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::{ModelChoice, groups};
    #[test]
    fn groups_interleaved_models_and_keeps_qualified_ids() {
        let model = |provider: &str, id: &str| ModelChoice {
            provider: provider.into(),
            id: id.into(),
            effort_support: Default::default(),
        };
        let models = [
            model("Custom(proxy)", "proxy/shared"),
            model("OpenAI", "openai/shared"),
            model("Custom(proxy)", "proxy/second"),
        ];
        let all = groups(&models, "openai/shared", "");
        assert_eq!(all[0].0, "OpenAI");
        assert_eq!(all[1].0, "proxy");
        assert_eq!(all[1].1.len(), 2);
        let filtered = groups(&models, "proxy/shared", " SHARED ");
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].1[0].id, "proxy/shared");
        assert_eq!(groups(&models, "", "PROXY")[0].1.len(), 2);
    }
}
