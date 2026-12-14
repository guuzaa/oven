use super::*;

impl Desktop {
    pub(super) fn settings_overlay(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let nested = self
            .active
            .map(|i| &self.chats[&i])
            .filter(|c| c.in_settings());
        let (title, content) = match nested {
            None => (
                self.preferences
                    .section
                    .map_or(Key::Preferences, Section::title),
                self.preferences_view(w, cx),
            ),
            Some(c) => match c.panel {
                Panel::Providers => (Key::Providers, self.providers(c, cx)),
                Panel::Models => (Key::Models, self.models(w, c, cx)),
                Panel::Setup => (Key::Configure, self.setup(w, c, cx)),
                _ => unreachable!("unexpected settings panel"),
            },
        };
        let header = bar()
            .h(px(56.))
            .px_4()
            .border_b_1()
            .border_color(rgb(t.line))
            .when(
                nested.is_some() || self.preferences.section.is_some(),
                |bar| {
                    bar.child(
                        t.control("settings-back")
                            .aria_label(self.t(Key::GoBack))
                            .w(px(32.))
                            .child(Icon::Back.draw(18.))
                            .on_click(cx.listener(|s, _, _, cx| s.navigate_back(cx))),
                    )
                },
            )
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .child(self.t(title)),
            )
            .child(
                t.control("settings-close")
                    .aria_label(self.t(Key::Dismiss))
                    .w(px(32.))
                    .child(Icon::Close.draw(18.))
                    .on_click(cx.listener(|s, _, _, cx| s.close_settings(cx))),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                div()
                    .id("settings-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x00000066))
                    .occlude()
                    .on_click(cx.listener(|s, _, _, cx| s.close_settings(cx))),
            )
            .child(
                column()
                    .id("settings-dialog")
                    .occlude()
                    .size_full()
                    .max_w(px(680.))
                    .max_h(px(
                        if nested.is_none()
                            && matches!(self.preferences.section, None | Some(Section::Language))
                        {
                            if self.preferences.section.is_none() {
                                440.
                            } else {
                                320.
                            }
                        } else {
                            720.
                        },
                    ))
                    .rounded(px(16.))
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.page))
                    .shadow_lg()
                    .overflow_hidden()
                    .child(header)
                    .children(nested.and_then(|c| self.alert(c, cx)))
                    .child(content),
            )
    }

    pub(super) fn preferences_view(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let p = &self.preferences;
        let content = match p.section {
            None => {
                let mut menu = column().gap_1();
                for (i, section) in Section::ALL.into_iter().enumerate() {
                    let icon = match section {
                        Section::Language => Icon::Language,
                        Section::Models => Icon::Agent,
                        Section::Config => Icon::Settings,
                        Section::Mcp => Icon::Fork,
                        Section::Skills => Icon::Book,
                        Section::Environment => Icon::Trace,
                    };
                    let detail = match section {
                        Section::Language => Some(self.lang.name()),
                        Section::Models => self
                            .active
                            .map(|id| self.chats[&id].frame.levels.model.as_str()),
                        _ => None,
                    };
                    menu = menu.child(
                        t.nav(("settings-section", i), icon, self.t(section.title()))
                            .h(px(52.))
                            .px_3()
                            .text_size(px(15.))
                            .when(p.cursor == Some(i), |b| b.bg(rgb(t.selected)))
                            .when_some(detail, |b, value| {
                                b.child(t.muted(value.to_owned()).max_w(relative(0.55)).truncate())
                            })
                            .child(Icon::Forward.draw(16.).text_color(rgb(t.muted)))
                            .on_click(cx.listener(move |s, _, _, cx| s.show_section(section, cx))),
                    );
                }
                menu
            }
            Some(Section::Language) => {
                let mut languages = column().gap_1();
                for (i, lang) in Locale::ALL.into_iter().enumerate() {
                    languages = languages.child(
                        t.button(lang.code(), lang.name(), false)
                            .aria_selected(self.lang == lang)
                            .h(px(52.))
                            .justify_start()
                            .text_size(px(15.))
                            .when(self.lang == lang, |b| {
                                b.bg(rgb(t.bubble))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(div().flex_1())
                                    .child(Icon::Check.draw(16.))
                            })
                            .when(p.cursor == Some(i), |b| {
                                b.border_1().border_color(rgb(t.ink))
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.preferences.cursor = None;
                                s.switch_language(lang, cx);
                                cx.notify();
                            })),
                    );
                }
                languages
            }
            Some(Section::Models) => self.model_preferences(cx),
            Some(Section::Config) => self.config_preferences(w, cx),
            Some(section @ (Section::Mcp | Section::Skills)) => {
                self.extension_preferences(section, w, cx)
            }
            Some(Section::Environment) => self.environment_preferences(),
        };
        column().flex_1().min_h_0().child(
            column()
                .size_full()
                .id((
                    "settings-scroll",
                    p.section.map_or(0, |section| section as usize + 1),
                ))
                .overflow_y_scroll()
                .child(content.flex_shrink_0().p_4()),
        )
    }

    fn model_preferences(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let p = &self.preferences;
        let mut model = column().gap_2();
        if let Some(i) = self.active {
            let mut buttons = bar();
            for (id, key, panel) in [
                ("settings-model", Key::Models, Panel::Models),
                ("settings-provider", Key::Configure, Panel::Providers),
            ] {
                buttons = buttons.child(
                    self.panel_button(id, self.t(key), panel, cx)
                        .bg(rgb(t.faint)),
                );
            }
            let levels = &self.chats[&i].frame.levels;
            let active = levels.model.split(':').next().unwrap_or_default();
            if !levels.provider.needs_setup() {
                for (index, (name, choices)) in settings::groups(&levels.models, active, "")
                    .into_iter()
                    .enumerate()
                {
                    let expanded = p.expanded_provider.as_deref() == Some(name);
                    let current = choices.iter().find(|m| m.id == active);
                    let provider = name.to_owned();
                    model = model.child(
                        t.button(("settings-group", index), provider.clone(), false)
                            .aria_expanded(expanded)
                            .justify_start()
                            .h(px(38.))
                            .bg(rgb(t.faint))
                            .font_weight(FontWeight::MEDIUM)
                            .child(div().flex_1())
                            .when_some(current, |b, m| {
                                b.child(
                                    t.muted(
                                        oven_llm::ModelId::from(m.id.as_str()).wire_id().to_owned(),
                                    )
                                    .truncate(),
                                )
                                .child(Icon::Check.draw(14.).text_color(rgb(t.ink)))
                            })
                            .child(t.muted(choices.len().to_string()))
                            .child(if expanded { Icon::Up } else { Icon::Down }.draw(14.))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.preferences.expanded_provider =
                                    (!expanded).then(|| provider.clone());
                                cx.notify();
                            })),
                    );
                    if expanded {
                        model = model.child(
                            column()
                                .id(("provider-models", index))
                                .max_h(px(200.))
                                .overflow_y_scroll()
                                .children(
                                    choices.into_iter().map(|m| self.model_row(m, active, cx)),
                                ),
                        );
                    }
                }
            }
            model = model.child(buttons);
        } else {
            model = model.child(t.muted(self.t(Key::ModelHint))).child(
                t.nav("settings-open", Icon::Folder, self.t(Key::Open))
                    .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
            )
        }
        model
    }

    fn environment_preferences(&self) -> Div {
        let t = self.theme;
        let p = &self.preferences;
        let mut environment = column().gap_3().child(t.muted(self.t(Key::ToolHint)));
        for (name, path) in &p.tools {
            let value = match path {
                Some(path) => t.muted(path.display().to_string()),
                None => t.muted(self.t(Key::MissingTool)).text_color(rgb(t.bad)),
            };
            environment = environment.child(
                bar()
                    .child(div().w(px(84.)).child(*name))
                    .child(value.flex_1().min_w_0()),
            );
        }
        environment
    }

    fn config_preferences(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let p = &self.preferences;
        let mut config = column()
            .gap_3()
            .child(
                bar()
                    .child(
                        t.button("edit-config", self.t(Key::EditConfig), false)
                            .text_color(rgb(t.accent))
                            .on_click(cx.listener(|s, _, _, cx| s.open_config(false, cx))),
                    )
                    .child(
                        t.button("show-config", self.t(Key::Reveal), false)
                            .on_click(cx.listener(|s, _, _, cx| s.open_config(true, cx))),
                    ),
            )
            .child(t.muted(self.t(Key::ConfigHint)));
        if p.initial.is_some() && !p.busy {
            for (name, field) in runtime::settings::LABELS.iter().zip(&p.fields) {
                config = config.child(
                    bar()
                        .child(div().flex_1().child(self.t(*name)))
                        .child(div().w(px(115.)).child(t.field(field, w, cx))),
                )
            }
        }
        if let Some(status) = p.status {
            config = config.child(t.muted(self.t(status)).text_color(rgb(
                if status == Key::ConfigSaved {
                    t.good
                } else {
                    t.bad
                },
            )))
        }
        if !p.busy {
            config = config.child(
                bar()
                    .mt_1()
                    .when(p.initial.is_some(), |b| {
                        b.child(
                            t.button("save-config", self.t(Key::Save), true)
                                .on_click(cx.listener(|s, _, _, cx| s.config_task(true, cx))),
                        )
                    })
                    .child(
                        t.button("reload-config", self.t(Key::Reload), false)
                            .on_click(cx.listener(|s, _, _, cx| s.config_task(false, cx))),
                    ),
            );
        }
        config
    }
}

const MCP_EXAMPLE: &str = r#"[mcps.local]
command = "example"
args = []

[mcps.remote]
url = "https://example.org/mcp""#;

impl Desktop {
    fn extension_preferences(&self, section: Section, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut content = column().gap_3();
        let Some(ext) = &self.preferences.extension else {
            return content;
        };
        let mcp = section == Section::Mcp;
        content =
            content.child(t.muted(self.t(if mcp { Key::ConfigHint } else { Key::SkillHint })));
        if ext.busy {
            return content.child(t.muted(self.t(Key::Running)));
        }
        if let Some(key) = ext.status {
            content = content.child(
                t.muted(self.t(key))
                    .when(key != Key::ConfigSaved, |d| d.text_color(rgb(t.bad))),
            );
        }
        if ext.editing {
            if mcp {
                content = content
                    .child(self.t(Key::McpHint))
                    .child(t.muted(MCP_EXAMPLE).p_3().rounded_md().bg(rgb(t.faint)));
            }
            for (i, field) in ext.fields.iter().enumerate() {
                let label = if mcp {
                    "~/.oven/config.toml · TOML"
                } else {
                    self.t([Key::SkillName, Key::NoteSummary, Key::NoteBody][i])
                };
                content = content.child(
                    column()
                        .gap_1()
                        .child(t.muted(label))
                        .child(t.field(field, w, cx)),
                );
            }
            return content.child(
                bar()
                    .justify_end()
                    .child(
                        t.button("cancel-extension", self.t(Key::CancelDelete), false)
                            .on_click(cx.listener(|s, _, _, cx| s.edit_extension(false, cx))),
                    )
                    .child(
                        t.button("save-extension", self.t(Key::NoteSave), true)
                            .on_click(cx.listener(|s, _, _, cx| s.save_extension(cx))),
                    ),
            );
        }
        let mut buttons = bar().flex_wrap().child(
            t.button("reload-extension", self.t(Key::Reload), false)
                .on_click(cx.listener(move |s, _, _, cx| s.load_extensions(section, cx))),
        );
        if ext.status == Some(Key::BadConfig) {
            buttons = buttons.child(
                t.button("open-config", self.t(Key::EditConfig), false)
                    .on_click(cx.listener(|s, _, _, cx| s.open_config(false, cx))),
            );
        } else {
            buttons = buttons.child(
                t.button(
                    "edit-extension",
                    self.t(if mcp { Key::EditMcp } else { Key::AddSkill }),
                    true,
                )
                .on_click(cx.listener(|s, _, _, cx| s.edit_extension(true, cx))),
            );
        }
        content = content.child(buttons).child(t.muted(format!(
            "{} · {}",
            self.t(section.title()),
            ext.catalog.rows.len()
        )));
        for (i, (name, path)) in ext.catalog.rows.iter().enumerate() {
            let file = path.clone();
            let reveal = path.clone();
            content = content.child(
                bar()
                    .rounded_lg()
                    .p_2()
                    .bg(rgb(t.surface))
                    .child(
                        column()
                            .flex_1()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(name.clone()),
                            )
                            .child(
                                t.muted(path.display().to_string())
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis_start(),
                            ),
                    )
                    .child(
                        t.button(("extension-file", i), self.t(Key::Edit), false)
                            .on_click(move |_, _, cx| cx.open_with_system(&file)),
                    )
                    .child(
                        t.control(("extension-folder", i))
                            .w(px(34.))
                            .aria_label(self.t(Key::Reveal))
                            .child(Icon::Folder.draw(16.))
                            .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                    ),
            );
        }
        content
    }
}
