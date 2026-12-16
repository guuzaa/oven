use super::*;
use runtime::preferences::{Appearance, General};

impl Desktop {
    pub(super) fn settings_overlay(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let nested = self
            .active
            .map(|i| &self.chats[&i])
            .filter(|c| c.in_settings());
        let (title, content) = match nested {
            None => (Key::Preferences, self.preferences_view(w, cx)),
            Some(c) => match c.panel() {
                Panel::Memory => (Key::Memory, self.notes_panel(w, c, cx)),
                Panel::Providers => (Key::Providers, self.providers(c, cx)),
                Panel::Models => (Key::Models, self.models(w, c, cx)),
                Panel::Setup => (Key::Configure, self.setup(w, c, cx)),
                _ => unreachable!("unexpected settings panel"),
            },
        };
        let header = bar()
            .h(px(ui::HEADER))
            .px_4()
            .border_b_1()
            .border_color(rgb(t.line))
            .when(
                nested.is_some() || self.preferences.section.is_some(),
                |bar| {
                    bar.child(
                        t.control("settings-back")
                            .aria_label(self.t(Key::GoBack))
                            .tooltip(ui::hint(t, self.t(Key::GoBack)))
                            .w(px(32.))
                            .child(Icon::Back.draw(18.))
                            .on_click(cx.listener(|s, _, _, cx| s.navigate_back(cx))),
                    )
                },
            )
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(16.))
                    .child(self.t(title)),
            )
            .child(
                t.button("open-settings-file", self.t(Key::EditConfig), false)
                    .border_1()
                    .border_color(rgb(t.line))
                    .on_click(cx.listener(|s, _, _, cx| s.open_config(false, cx))),
            )
            .child(
                t.control("settings-close")
                    .aria_label(self.t(Key::Dismiss))
                    .tooltip(ui::hint(t, self.t(Key::Dismiss)))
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
                    .max_w(px(820.))
                    .max_h(px(660.))
                    .rounded(px(ui::PANEL_RADIUS))
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.page))
                    .shadow_lg()
                    .overflow_hidden()
                    .child(header)
                    .children(nested.and_then(|c| self.alert(c, cx)))
                    .child(ui::reveal(content, "settings-enter")),
            )
    }

    pub(super) fn preferences_view(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let p = &self.preferences;
        let selected = p.section.unwrap_or(Section::General);
        let mut menu = column().w(px(182.)).flex_shrink_0().gap_1().p_2();
        for (i, section) in Section::available(self.active.is_some())
            .iter()
            .copied()
            .enumerate()
        {
            let icon = match section {
                Section::General => Icon::Settings,
                Section::Models => Icon::Agent,
                Section::Config => Icon::Files,
                Section::Mcp => Icon::Fork,
                Section::Skills | Section::Memory => Icon::Book,
                Section::Environment => Icon::Trace,
            };
            menu = menu.child(
                t.nav(("settings-section", i), icon, self.t(section.title()))
                    .h(px(42.))
                    .px_3()
                    .text_size(px(14.))
                    .aria_selected(selected == section)
                    .when(selected == section, |b| b.bg(rgb(t.selected)))
                    .when(p.section.is_none() && p.cursor == Some(i), |b| {
                        b.border_1().border_color(rgb(t.focus))
                    })
                    .on_click(cx.listener(move |s, _, _, cx| s.show_section(section, cx))),
            );
        }
        let content = match p.section {
            None | Some(Section::General) => self.general_preferences(cx),
            Some(Section::Memory) => unreachable!("memory opens as a project panel"),
            Some(Section::Models) => self.model_preferences(cx),
            Some(Section::Config) => self.config_preferences(w, cx),
            Some(section @ (Section::Mcp | Section::Skills)) => {
                self.extension_preferences(section, w, cx)
            }
            Some(Section::Environment) => self.environment_preferences(),
        };
        div().flex().flex_1().min_h_0().child(menu).child(
            column()
                .flex_1()
                .min_w_0()
                .h_full()
                .id(("settings-scroll", selected as usize))
                .overflow_y_scroll()
                .child(content.flex_shrink_0().p_4()),
        )
    }

    fn appearance_cards(&self, g: General, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut cards = bar();
        for (appearance, icon, key) in [
            (Appearance::Light, Icon::Sun, Key::Light),
            (Appearance::Dark, Icon::Moon, Key::Dark),
            (Appearance::System, Icon::Monitor, Key::System),
        ] {
            let selected = g.appearance == appearance;
            cards = cards.child(
                t.control(("appearance", appearance as usize))
                    .aria_label(self.t(key))
                    .aria_selected(selected)
                    .flex_col()
                    .flex_1()
                    .h(px(76.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(rgb(if selected { t.focus } else { t.line }))
                    .when(selected, |b| b.bg(rgb(t.faint)))
                    .child(icon.draw(18.))
                    .child(self.t(key))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.apply_general(General { appearance, ..g }, cx)
                    })),
            );
        }
        cards
    }

    fn general_preferences(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let g = *cx.global::<General>();
        let row = |key: Key| {
            bar()
                .py_4()
                .border_b_1()
                .border_color(rgb(t.line))
                .child(div().flex_1().child(self.t(key)))
        };
        let mut modes = bar().gap_1();
        for (i, mode) in [
            None,
            Some(AgentMode::Ask),
            Some(AgentMode::Plan),
            Some(AgentMode::Agent),
        ]
        .into_iter()
        .enumerate()
        {
            let label = mode.map_or_else(
                || self.t(Key::AutoMode).to_owned(),
                |m| super::composer::mode_info(m).0,
            );
            modes = modes.child(
                t.button(("default-mode", i), label, false)
                    .aria_selected(g.mode == mode)
                    .when(g.mode == mode, |b| b.bg(rgb(t.selected)))
                    .on_click(
                        cx.listener(move |s, _, _, cx| s.apply_general(General { mode, ..g }, cx)),
                    ),
            );
        }
        let mut languages = bar().gap_1();
        for (i, lang) in Locale::ALL.into_iter().enumerate() {
            languages = languages.child(
                t.button(lang.code(), lang.name(), false)
                    .aria_selected(self.lang == lang)
                    .when(self.lang == lang, |b| b.bg(rgb(t.selected)))
                    .when(
                        self.preferences.section == Some(Section::General)
                            && self.preferences.cursor == Some(i),
                        |b| b.border_1().border_color(rgb(t.focus)),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.preferences.cursor = None;
                        s.switch_language(lang, cx);
                        cx.notify();
                    })),
            );
        }
        let mut size = bar().child(
            column()
                .flex_1()
                .gap_1()
                .child(self.t(Key::FontSize))
                .child(t.muted(self.t(Key::ChatOnly))),
        );
        for delta in [-1i8, 1] {
            let font_size = g.font_size.saturating_add_signed(delta);
            let label = if delta < 0 { "−" } else { "+" };
            let enabled = General::SIZES.contains(&font_size);
            size = size.child(
                t.button(("font-size", usize::from(delta > 0)), label, false)
                    .bg(rgb(t.faint))
                    .text_size(px(18.))
                    .when(!enabled, |b| b.opacity(0.4).cursor_default())
                    .when(enabled, |b| {
                        b.on_click(cx.listener(move |s, _, _, cx| {
                            s.apply_general(General { font_size, ..g }, cx)
                        }))
                    }),
            );
            if delta < 0 {
                size = size.child(format!("{} px", g.font_size));
            }
        }
        let mut content = column()
            .child(
                bar()
                    .child(div().flex_1().child(self.t(Key::DefaultMode)))
                    .child(modes),
            )
            .child(
                t.muted(self.t(Key::DefaultModeHint))
                    .mt_1()
                    .pb_4()
                    .border_b_1()
                    .border_color(rgb(t.line)),
            )
            .child(
                row(Key::Language)
                    .child(Icon::Language.draw(16.))
                    .child(languages),
            )
            .child(
                column()
                    .py_4()
                    .gap_3()
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(self.t(Key::Appearance))
                    .child(self.appearance_cards(g, cx)),
            )
            .child(size.py_4().border_b_1().border_color(rgb(t.line)));
        for (title, choices, current) in [
            (Key::Steps, [Key::FoldAfter, Key::KeepOpen], g.expand_steps),
            (
                Key::FoldedReplies,
                [Key::FinalOnly, Key::AllReplies],
                g.all_replies,
            ),
        ] {
            let mut options = row(title);
            for (value, key) in [false, true].into_iter().zip(choices) {
                options = options.child(
                    t.button(("general-option", key as usize), self.t(key), false)
                        .aria_selected(current == value)
                        .when(current == value, |b| b.bg(rgb(t.selected)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let mut next = g;
                            if title == Key::Steps {
                                next.expand_steps = value;
                            } else {
                                next.all_replies = value;
                            }
                            s.apply_general(next, cx);
                        })),
                );
            }
            content = content.child(options);
        }
        content
    }

    fn model_preferences(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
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
                let choices = settings::groups(&levels.models, active, "");
                if !choices.is_empty() {
                    model = model.child(self.model_groups(choices, active, "", cx));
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
                bar().child(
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
                content = content.child(self.t(Key::McpHint)).child(
                    t.muted(MCP_EXAMPLE)
                        .p_3()
                        .rounded(px(ui::RADIUS))
                        .bg(rgb(t.faint)),
                );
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
                    .rounded(px(ui::RADIUS))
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
                            .tooltip(ui::hint(t, self.t(Key::Reveal)))
                            .child(Icon::Folder.draw(16.))
                            .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                    ),
            );
        }
        content
    }
}
