use super::*;
use oven_llm::{ProviderKind, ProviderName};

pub(super) fn providers(configured: &[String]) -> impl Iterator<Item = ProviderName> + '_ {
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
                .when(focused, |b| t.focused_row(b))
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
            ui::labeled_field(
                t.muted(self.t(label)),
                t.field(input, w, cx)
                    .when(setup.invalid.as_ref() == Some(input), |f| {
                        f.border_color(rgb(t.bad))
                    }),
            )
            .flex_shrink_0()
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
}
