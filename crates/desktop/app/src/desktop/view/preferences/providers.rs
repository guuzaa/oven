use super::*;
use crate::desktop::preferences::provider::{
    LocalModels, ProviderForm, ProviderPicker, SetupMode, billing_key, billing_label, configured,
};
use crate::desktop::preferences::reasoning::ReasoningMode;
use oven_llm::{EffortSupport, ProviderKind, ProviderName};
use oven_models::Billing;

pub(in crate::desktop::view) fn provider_choices(
    c: &Session,
    catalog: &oven_models::Catalog,
    cx: &App,
) -> Vec<ProviderName> {
    let mut choices = c
        .provider_picker
        .choices(catalog, &c.frame.levels.configured_providers, cx);
    if c.in_settings() {
        choices.retain(|provider| !configured(&c.frame.levels, provider));
    } else {
        choices.sort_by_key(|provider| !configured(&c.frame.levels, provider));
    }
    choices.push(ProviderName::Custom(String::new()));
    choices
}

impl Desktop {
    pub(in crate::desktop::view) fn billing_filters(
        &self,
        picker: &ProviderPicker,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let mut filters = bar().flex_wrap().gap_1();
        for (id, scope) in [
            ("all-connections", None),
            ("plan-connections", Some(Billing::CodingPlan)),
            ("metered-connections", Some(Billing::Metered)),
        ] {
            let label = self.t(scope.as_ref().map_or(Key::NoteAll, billing_label));
            let selected = picker.billing == scope;
            let field = picker.query.clone();
            filters = filters.child(
                t.button(id, label, false)
                    .aria_selected(selected)
                    .bg(rgb(if selected { t.selected } else { t.faint }))
                    .h(px(28.))
                    .px_2()
                    .child(t.menu_check(selected))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let Some(picker) = s.provider_picker_mut(&field) else {
                            return;
                        };
                        if picker.billing != scope {
                            picker.billing = scope.clone();
                            picker.reset_cursor();
                            cx.notify();
                        }
                        field.read(cx).focus.clone().focus(w, cx);
                    })),
            );
        }
        filters
    }

    pub(in crate::desktop::view) fn no_providers(
        &self,
        picker: &ProviderPicker,
        cx: &Context<Self>,
    ) -> Div {
        let field = picker.query.clone();
        bar()
            .justify_center()
            .gap_2()
            .py_2()
            .child(self.theme.muted(self.t(Key::NoMatch)))
            .child(
                self.button("clear-provider-filters", Key::ClearFilters, false)
                    .bg(rgb(self.theme.faint))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let Some(picker) = s.provider_picker_mut(&field) else {
                            return;
                        };
                        picker.clear(cx);
                        field.read(cx).focus.clone().focus(w, cx);
                        cx.notify();
                    })),
            )
    }

    pub(in crate::desktop::view) fn connection_label(
        &self,
        catalog: &oven_models::Catalog,
        provider: &ProviderName,
        endpoint: Option<&str>,
    ) -> String {
        let name = catalog.provider_title(provider);
        match billing_key(provider, endpoint) {
            Some(key) => format!("{name} · {}", self.t(key)),
            // A proxy can serve either plan. Disambiguate the two saved connections
            // without guessing which billing plan the proxy uses.
            None if oven_models::connection_preset(provider.slug()).is_some() => {
                format!("{name} ({})", provider.slug())
            }
            None => name,
        }
    }

    pub(in crate::desktop::view) fn provider_row(
        &self,
        session: Option<&Session>,
        catalog: &oven_models::Catalog,
        provider: &ProviderName,
        index: usize,
        focused: bool,
    ) -> Stateful<Div> {
        let t = self.theme;
        let custom = provider.slug().is_empty();
        let connection = catalog.connection(provider);
        let label = if custom {
            self.t(Key::CustomProvider).to_owned()
        } else {
            self.connection_label(catalog, provider, connection.endpoint)
        };
        let hint = if session.is_some_and(|c| configured(&c.frame.levels, provider)) {
            self.t(Key::Configured)
        } else if custom {
            self.t(Key::CustomHint)
        } else if session.is_none() {
            connection.model.unwrap_or_default()
        } else {
            connection.model.or(connection.endpoint).unwrap_or_else(|| {
                self.lang.choose(
                    connection.protocol.is_some(),
                    Key::NeedsEndpoint,
                    Key::ProxyHint,
                )
            })
        };
        let id = if session.is_some() {
            "provider"
        } else {
            "guide-provider"
        };
        t.nav((id, index), Icon::provider(provider.slug()), label)
            .aria_selected(focused)
            .border_1()
            .border_color(transparent_black())
            .when(focused, |row| t.focused_row(row))
            .child(t.muted_marquee(hint).truncate())
            .child(Icon::Forward.draw(15.))
    }

    pub(in crate::desktop::view) fn providers(
        &self,
        w: &Window,
        c: &Session,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        if c.setup.configuring {
            return column()
                .flex_1()
                .p_6()
                .child(t.muted(self.t(Key::Connecting)));
        }
        let mut list = column()
            .id("providers")
            .scrollable_with(&c.provider_picker.scroll)
            .flex_auto()
            .gap_1();
        let catalog = oven_models::snapshot();
        let providers = provider_choices(c, &catalog, cx);
        let selected = c.provider_picker.selected(&providers, false, cx);
        if providers.len() == 1 && c.provider_picker.filtered(cx) {
            list = list.child(self.no_providers(&c.provider_picker, cx));
        }
        for (i, provider) in providers.into_iter().enumerate() {
            let focused = selected == Some(i);
            let custom = provider.slug().is_empty();
            let row = self
                .provider_row(Some(c), &catalog, &provider, i, focused)
                .gap_2()
                .px_3()
                .h(px(46.))
                .font_weight(FontWeight::MEDIUM)
                .when(custom, |b| b.mt_2())
                .when(custom && !focused, |b| {
                    b.border_1().border_color(rgb(t.line))
                });
            list = list
                .child(self.bind_action(row, cx, move |c, cx| c.configure(provider.clone(), cx)));
        }
        column()
            .flex_1()
            .p_6()
            .gap_3()
            .children((!c.in_settings()).then(|| heading(self.t(Key::Providers))))
            .children(
                (!c.in_settings() && c.draft_needs_setup(cx) && c.can_submit_message(cx)).then(
                    || {
                        bar()
                            .debug_selector(|| "setup-keeps-draft".into())
                            .rounded(px(ui::RADIUS))
                            .bg(rgb(t.faint))
                            .px_3()
                            .py_2()
                            .child(Icon::Check.tinted(15., t.muted))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(ui::LABEL))
                                    .child(self.t(Key::SetupKeepsDraft)),
                            )
                    },
                ),
            )
            .child(t.muted(self.t(Key::ProviderKeyHint)))
            .child(self.billing_filters(&c.provider_picker, cx))
            .child(t.field(&c.provider_picker.query, w, cx))
            .child(list)
    }

    pub(in crate::desktop::view) fn setup(
        &self,
        w: &Window,
        c: &Session,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let setup = &c.setup;
        self.provider_form(w, setup, cx).child(
            bar()
                .border_t_1()
                .border_color(rgb(t.line))
                .px_6()
                .py_3()
                .justify_end()
                .children((c.in_settings() && !setup.configuring).then(|| {
                    self.button("cancel-setup", Key::CancelDelete, false)
                        .on_click(cx.listener(|s, _, _, cx| s.navigate_back(cx)))
                }))
                .children(setup.configuring.then(|| t.muted(self.t(Key::Connecting))))
                .children(
                    (!c.frame.levels.phase.is_idle()).then(|| t.muted(self.t(Key::WaitForTurn))),
                )
                .when(!setup.configuring && c.frame.levels.phase.is_idle(), |b| {
                    let label = if c.error().is_some() {
                        Key::Retry
                    } else if c.save_without_switching() {
                        Key::Save
                    } else {
                        Key::SaveModel
                    };
                    b.child(self.action("save", self.t(label), true, cx, Session::send))
                }),
        )
    }

    fn form_choice(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        selected: bool,
        cx: &Context<Self>,
        change: impl Fn(&mut ProviderForm) + 'static,
    ) -> Stateful<Div> {
        let t = self.theme;
        t.button(id, label, false)
            .aria_selected(selected)
            .bg(rgb(if selected { t.selected } else { t.faint }))
            .h(px(30.))
            .px_2()
            .gap_1()
            .child(t.menu_check(selected))
            .on_click(cx.listener(move |s, _, _, cx| {
                let form = if let Some(guide) = &mut s.guide {
                    if guide.form.configuring {
                        return;
                    }
                    guide.issue = None;
                    &mut guide.form
                } else if let Some(session) = s.active_session_mut() {
                    if session.setup.configuring {
                        return;
                    }
                    session.dismiss_error();
                    &mut session.setup
                } else {
                    return;
                };
                form.invalid = None;
                change(form);
                cx.notify();
            }))
    }

    fn protocol_choices(&self, current: Option<ProviderKind>, cx: &Context<Self>) -> Div {
        let mut protocols = bar().flex_wrap().gap_1();
        for (kind, label) in [
            (ProviderKind::Completions, "Chat Completions"),
            (ProviderKind::Responses, "Responses"),
            (ProviderKind::LlamaCpp, "llama.cpp"),
            (ProviderKind::Ollama, "Ollama"),
        ] {
            protocols = protocols.child(self.form_choice(
                label,
                label,
                current == Some(kind),
                cx,
                move |form| {
                    form.protocol = Some(kind);
                    if !form.supports_mode(form.reasoning.mode) {
                        form.reasoning.mode = ReasoningMode::Inherit;
                    }
                },
            ));
        }
        protocols
    }

    fn reasoning_choices(
        &self,
        setup: &ProviderForm,
        field: &impl Fn(Key, &Entity<Field>) -> Div,
        cx: &Context<Self>,
    ) -> Div {
        use ReasoningMode::*;
        let t = self.theme;
        let editor = &setup.reasoning;
        let (title, inherit) = if setup.provider_scope() {
            let default = if setup.custom_protocol() {
                Key::ReasoningAuto
            } else {
                Key::ReasoningBuiltIn
            };
            (Key::ProviderReasoning, default)
        } else {
            (Key::ModelReasoning, Key::ReasoningInherit)
        };
        let mut choices = bar().flex_wrap().gap_1();
        for (mode, key, id) in [
            (Inherit, inherit, "reasoning-inherit"),
            (
                Unsupported,
                Key::ReasoningUnsupported,
                "reasoning-unsupported",
            ),
            (Fixed, Key::ReasoningFixed, "reasoning-fixed"),
            (Toggle, Key::ReasoningToggle, "reasoning-toggle"),
            (Levels, Key::ReasoningLevels, "reasoning-levels"),
            (Budget, Key::ReasoningBudget, "reasoning-budget"),
            (Unknown, Key::GenericEffort, "reasoning-unknown"),
        ] {
            if mode != editor.mode && (!setup.supports_mode(mode) || mode == Unknown) {
                continue;
            }
            choices = choices.child(self.form_choice(
                id,
                self.t(key),
                mode == editor.mode,
                cx,
                move |form| form.reasoning.mode = mode,
            ));
        }
        let mut group = column()
            .gap_1()
            .flex_shrink_0()
            .child(t.muted(self.t(title)))
            .child(choices);
        if editor.mode == Levels {
            let mut levels = bar().flex_wrap().gap_1();
            for &level in EffortSupport::Unknown.choices() {
                levels = levels.child(self.form_choice(
                    level.keyword().unwrap(),
                    composer::effort_label(level, self.lang),
                    editor.levels.contains(&level),
                    cx,
                    move |form| form.reasoning.toggle(level),
                ));
            }
            group = group
                .child(t.muted(self.t(Key::ReasoningLevelsHint)))
                .child(levels);
        } else if editor.mode == Budget {
            group = group
                .child(t.muted(self.t(Key::ReasoningBudgetHint)))
                .child(
                    bar()
                        .gap_3()
                        .child(field(Key::MinBudget, &editor.min).flex_1())
                        .child(field(Key::MaxBudget, &editor.max).flex_1()),
                );
        }
        group
    }

    pub(in crate::desktop) fn endpoint_action(
        &mut self,
        action: Key,
        i: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = if let Some(guide) = &mut self.guide {
            &mut guide.form
        } else if let Some(session) = self.active_session_mut() {
            &mut session.setup
        } else {
            return;
        };
        if form.configuring {
            return;
        }
        form.invalid = None;
        match action {
            Key::AddUrl => {
                let field = Field::new(Key::Endpoint, false, cx);
                field.read(cx).focus.clone().focus(w, cx);
                form.reveal(&field, w);
                form.alternates.push(field);
            }
            Key::ActivateUrl if i < form.alternates.len() => {
                std::mem::swap(&mut form.endpoint, &mut form.alternates[i]);
                form.endpoint.read(cx).focus.clone().focus(w, cx);
                form.reveal(&form.endpoint, w);
            }
            Key::RemoveUrl if i < form.alternates.len() => {
                form.alternates.remove(i);
            }
            _ => return,
        }
        cx.notify();
    }

    fn discover_models(&mut self, cx: &mut Context<Self>) {
        let form = if let Some(guide) = &mut self.guide {
            &mut guide.form
        } else if let Some(session) = self.active_session_mut() {
            &mut session.setup
        } else {
            return;
        };
        let Some(kind) = form.local_kind() else {
            return;
        };
        if form.configuring || matches!(form.local_models(cx), Some(Err(Key::FindingLocalModels))) {
            return;
        }
        let endpoint = form.endpoint.read(cx).text.trim().to_owned();
        let key = form.key.read(cx).text.trim();
        let provider = oven_app::config::ProviderConfig {
            name: Some(kind.to_string()),
            protocol: Some(kind),
            base_url: (!endpoint.is_empty()).then(|| endpoint.clone()),
            api_key: (!key.is_empty()).then(|| key.to_owned()),
            ..Default::default()
        };
        // A late response only updates the form and endpoint that requested it.
        let models = cx.new(|_| LocalModels {
            kind,
            endpoint,
            result: Err(Key::FindingLocalModels),
        });
        form.discovery = Some(models.clone());
        cx.notify();
        let job = self.workers.read(async move {
            let models = oven_app::provider_models(&provider, std::time::Duration::from_secs(5))
                .await
                .map_err(|_| Key::LocalModelsFailed)?;
            let ids: Vec<_> = models
                .into_iter()
                .map(|m| oven_llm::ModelId::from(m.slug()).wire_id().to_owned())
                .collect();
            if ids.is_empty() {
                Err(Key::NoModels)
            } else {
                Ok(ids)
            }
        });
        Self::on_config(job, cx, move |_, result, cx| {
            models.update(cx, |m, _| m.result = result);
        });
    }

    fn model_field(&self, setup: &ProviderForm, model: Div, cx: &Context<Self>) -> Div {
        if !setup.local()
            || (setup.mode == SetupMode::AddModel && setup.endpoint.read(cx).text.is_empty())
        {
            return model;
        }
        let t = self.theme;
        let load = t
            .nav(
                "load-local-models",
                Icon::Refresh,
                self.t(Key::FindLocalModels),
            )
            .on_click(cx.listener(|s, _, _, cx| s.discover_models(cx)));
        let mut field = column().gap_1().flex_shrink_0().child(
            bar()
                .gap_1()
                .items_end()
                .child(model.flex_1().min_w_0())
                .child(load),
        );
        if let Some(Err(issue)) = setup.local_models(cx) {
            field = field.child(t.muted(self.t(*issue)));
        }
        field
    }

    fn model_suggestions(
        &self,
        setup: &ProviderForm,
        catalog: &oven_models::Catalog,
        cx: &App,
    ) -> Option<Div> {
        let provider = ProviderName::from(setup.provider.read(cx).text.trim());
        let query = setup.model.read(cx).text.trim();
        let query = if catalog.connection(&provider).model == Some(query) {
            ""
        } else {
            query
        };
        let models = if setup.local() {
            let query = query.to_ascii_lowercase();
            setup
                .local_models(cx)?
                .as_ref()
                .ok()?
                .iter()
                .filter(|id| id.to_ascii_lowercase().contains(&query))
                .take(12)
                .cloned()
                .collect()
        } else {
            catalog.suggestions(&provider, query)
        };
        if models.is_empty() {
            return None;
        }
        let t = self.theme;
        let mut choices = bar().flex_wrap().gap_1();
        for (i, id) in models.into_iter().enumerate() {
            let model = setup.model.clone();
            choices = choices.child(
                t.button(("suggest", i), id.clone(), false)
                    .on_click(move |_, _, cx| {
                        model.update(cx, |f, cx| f.set(id.clone(), cx));
                    })
                    .bg(rgb(t.surface))
                    .text_size(px(12.))
                    .h(px(28.))
                    .px_2(),
            );
        }
        Some(choices)
    }

    fn provider_form_header(
        &self,
        setup: &ProviderForm,
        catalog: &oven_models::Catalog,
        cx: &App,
    ) -> Div {
        let t = self.theme;
        let preset = setup.preset.as_ref();
        let endpoint = setup.endpoint.read(cx).text.trim();
        let name = preset
            .map(|p| {
                if setup.mode == SetupMode::AddModel && endpoint.is_empty() {
                    p.slug().to_owned()
                } else {
                    self.connection_label(catalog, p, Some(endpoint))
                }
            })
            .unwrap_or_else(|| self.t(Key::CustomProvider).to_owned());
        let mut form = column()
            .w_full()
            .max_w(px(536.))
            .flex_shrink_0()
            .gap_3()
            .child(heading(name))
            .child(t.muted(self.t(match setup.mode {
                SetupMode::Connect if setup.local() => Key::LocalServerHint,
                SetupMode::Connect => Key::SetupHint,
                SetupMode::AddModel => Key::ReuseConnection,
                SetupMode::Manage { .. } => Key::SavedDefaults,
            })));
        if setup.mode != SetupMode::AddModel
            && let Some(access) = preset.and_then(|p| billing_key(p, Some(endpoint)))
        {
            let hint = if access == Key::CodingPlan {
                Key::PlanKeyHint
            } else {
                Key::MeteredKeyHint
            };
            form = form.child(t.muted(self.t(hint)));
        }
        form
    }

    pub(in crate::desktop::view) fn provider_form(
        &self,
        w: &Window,
        setup: &ProviderForm,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let preset = setup.preset.as_ref();
        let catalog = oven_models::snapshot();
        let custom = setup.custom_protocol();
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
        let mut form = self.provider_form_header(setup, &catalog, cx);
        let connection = setup.mode != SetupMode::AddModel;
        if custom
            && connection
            && !preset.is_some_and(|p| ProviderKind::local_preset(p.slug()).is_some())
        {
            let protocols = self.protocol_choices(setup.protocol, cx);
            if preset.is_none() {
                form = form.child(field(Key::ProviderName, &setup.provider));
            } else if setup.mode == SetupMode::Connect
                && preset.is_some_and(|p| catalog.connection(p).protocol.is_none())
            {
                form = form.child(t.muted(self.t(Key::ProxyHint)));
            }
            form = form.child(
                column()
                    .gap_1()
                    .child(t.muted(self.t(Key::Protocol)))
                    .child(protocols),
            );
        } else if setup.mode == SetupMode::Connect && preset == Some(&ProviderName::Anthropic) {
            form = form.child(
                t.muted(self.t(Key::ProxyHint))
                    .bg(rgb(t.surface))
                    .p_2()
                    .rounded(px(ui::RADIUS)),
            );
        }
        if !setup.edits_model() {
            form = form.child(self.reasoning_choices(setup, &field, cx));
        }
        if connection && !setup.local() {
            let key = if matches!(setup.mode, SetupMode::Manage { .. }) {
                Key::ReplaceKey
            } else {
                Key::ApiCredential
            };
            form = form.child(field(key, &setup.key));
        }
        if setup.editing_model {
            form = form.child(t.marquee(setup.model.read(cx).text.clone()));
        } else if setup.edits_model() {
            let model = field(Key::ModelId, &setup.model);
            form = form.child(self.model_field(setup, model, cx));
            form = form.children(self.model_suggestions(setup, &catalog, cx));
        }
        if connection {
            form = form.child(field(Key::BaseUrl, &setup.endpoint));
            for (i, url) in setup.alternates.iter().enumerate() {
                let button = |id: &'static str, key, icon: Icon| {
                    self.icon_button((id, i), key, icon.draw(16.))
                        .w(px(ui::CONTROL))
                        .on_click(cx.listener(move |s, _, w, cx| s.endpoint_action(key, i, w, cx)))
                };
                form = form.child(
                    bar()
                        .items_end()
                        .gap_1()
                        .child(field(Key::AlternateUrl, url).flex_1().min_w_0())
                        .child(button("use-url", Key::ActivateUrl, Icon::Up))
                        .child(button("remove-url", Key::RemoveUrl, Icon::Trash)),
                );
            }
            form = form.child(
                t.nav("add-url", Icon::Plus, self.t(Key::AddUrl))
                    .on_click(cx.listener(|s, _, w, cx| s.endpoint_action(Key::AddUrl, 0, w, cx))),
            );
            if setup.local() {
                form = form.child(field(
                    if setup.mode == SetupMode::Connect {
                        Key::OptionalKey
                    } else {
                        Key::ReplaceKey
                    },
                    &setup.key,
                ));
            }
        }
        if custom && setup.edits_model() {
            form = form.child(
                bar()
                    .gap_3()
                    .child(field(Key::WindowLimit, &setup.window).flex_1())
                    .child(field(Key::OutputLimit, &setup.output).flex_1()),
            );
        }
        if setup.edits_model() {
            form = form.child(self.reasoning_choices(setup, &field, cx));
        }
        if !connection && !setup.configuring && !setup.editing_model {
            form = form.child(
                t.nav("manage-provider", Icon::Gear, self.t(Key::ProviderSettings))
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(session) = s.active_session_mut() {
                            session.dismiss_error();
                            session.setup.manage_connection(cx);
                            s.request_refocus(cx);
                        }
                    })),
            );
        }
        column().flex_1().child(
            div()
                .id("setup-scroll")
                .scrollable_with(&setup.scroll)
                .flex_auto()
                .min_h_0()
                .w_full()
                .child(column().items_center().px_6().py_4().child(form)),
        )
    }
}
