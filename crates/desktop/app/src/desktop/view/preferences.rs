mod mcp;
mod memory;
mod providers;
mod shortcuts;

pub(super) use providers::provider_choices;

use super::*;
use crate::desktop::preferences::{ABOUT_LINKS, BROWSER_OPTIONS, GeneralControl};
use runtime::preferences::{Appearance, General};

impl Desktop {
    pub(super) fn settings_panel(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let content = match self.preferences.section {
            None | Some(Section::General) if self.preferences.dropdown.is_none() => self
                .regions
                .general
                .element(self, w, cx, div().flex_1().min_h_0()),
            Some(Section::Memory)
                if self.active_chat().is_some_and(|c| {
                    c.notes.selected.is_none() && !c.notes.busy && c.notes.error.is_none()
                }) =>
            {
                self.regions
                    .notes
                    .element(self, w, cx, div().flex_1().min_h_0())
            }
            _ => self.preferences_view(w, cx).into_any_element(),
        };
        let header = self
            .panel_header(w)
            .debug_selector(|| "settings-header".into())
            .child(
                t.icon_button(
                    "settings-back",
                    self.t(Key::BackToApp),
                    Icon::Back.draw(18.),
                )
                .debug_selector(|| "settings-back".into())
                .w(px(32.))
                .on_click(cx.listener(|s, _, _, cx| s.close_settings(cx))),
            )
            .child(
                self.header_space()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(16.))
                    .child(self.t(Key::Preferences)),
            );
        self.panel_surface().child(header).child(content)
    }

    pub(super) fn settings_dialog(&self, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let t = self.theme;
        let (title, content, back) = if let Some(c) = self.active_chat().filter(|c| c.in_settings())
        {
            match c.panel() {
                Panel::Providers => (Key::Providers, self.providers(w, c, cx), true),
                Panel::Models => (Key::Models, self.models(w, c, cx), true),
                Panel::Setup => (Key::Configure, self.setup(w, c, cx), true),
                _ => unreachable!("unexpected settings panel"),
            }
        } else if let Some(id) = self.memory_chat() {
            let c = &self.chats[&id];
            let n = &c.notes;
            (
                Key::Memory,
                self.note_detail(c, n.selected?, w, cx),
                n.editing && !n.importing,
            )
        } else if self.preferences.section == Some(Section::Keybindings) {
            let editor = self
                .preferences
                .shortcuts
                .as_ref()
                .filter(|e| e.dialog_open())?;
            let title = match editor.target {
                Some((id, slot)) if slot == editor.map.keys(id).len() => Key::ShortcutAdd,
                Some(_) => Key::ShortcutEdit,
                None if editor.capture.is_some() => Key::ShortcutFind,
                None => Key::Shortcuts,
            };
            (title, self.shortcut_change(editor, cx), false)
        } else if self.preferences.section == Some(Section::Mcp) {
            let ext = self
                .preferences
                .extension
                .as_ref()
                .filter(|ext| ext.editing)?;
            let title = match &ext.server {
                Some(form) if form.original.is_none() => Key::McpAdd,
                _ => Key::EditMcp,
            };
            (title, self.mcp_editor(ext, w, cx), false)
        } else {
            return None;
        };
        let header = bar()
            .h(px(48.))
            .flex_shrink_0()
            .px_4()
            .border_b_1()
            .border_color(rgb(t.line))
            .when(back, |b| {
                b.child(
                    t.icon_button("dialog-back", self.t(Key::GoBack), Icon::Back.draw(18.))
                        .debug_selector(|| "dialog-back".into())
                        .w(px(32.))
                        .on_click(cx.listener(|s, _, _, cx| s.navigate_back(cx))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(16.))
                    .child(self.t(title)),
            )
            .child(
                t.icon_button(
                    "settings-close",
                    self.t(Key::Dismiss),
                    Icon::Close.draw(18.),
                )
                .debug_selector(|| "settings-close".into())
                .w(px(32.))
                .on_click(cx.listener(|s, _, _, cx| s.dismiss_settings_dialog(cx))),
            );
        Some(
            ui::overlay()
                .child(
                    ui::backdrop(0x00000033)
                        .bg(rgb(t.page).opacity(0.46))
                        .id("settings-backdrop")
                        .occlude()
                        .on_click(cx.listener(|s, _, _, cx| s.dismiss_settings_dialog(cx))),
                )
                .child(
                    t.modal_surface()
                        .id("settings-dialog")
                        .debug_selector(|| "settings-dialog".into())
                        .occlude()
                        .w(gpui::Length::Auto)
                        .min_w(px(400.).min((w.viewport_size().width - px(48.)).max(px(0.))))
                        .max_w(px(640.))
                        .max_h(w.viewport_size().height * 0.85)
                        .rounded(px(16.))
                        .border_1()
                        .border_color(rgb(t.line))
                        .overflow_hidden()
                        .child(header)
                        .child(content.flex_auto()),
                ),
        )
    }

    pub(super) fn settings_navigation(&self, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.sidebar_theme();
        let p = &self.preferences;
        let selected = p.section.unwrap_or(Section::General);
        let mut menu = column()
            .id("settings-navigation")
            .flex_1()
            .overflow_y_scroll()
            .gap(px(2.));
        for (i, section) in Section::available(self.active.is_some()).enumerate() {
            if section == Section::Plugins {
                menu = menu.child(t.muted(self.t(Key::Integrations)).px_2().mt_2().mb_1());
            }
            let icon = match section {
                Section::About => Icon::About,
                Section::General => Icon::Gear,
                Section::Keybindings => Icon::Input,
                Section::Models => Icon::Agent,
                Section::Config => Icon::Settings,
                Section::Mcp => Icon::Server,
                Section::Skills => Icon::Skill,
                Section::Memory => Icon::Book,
                Section::Plugins => Icon::Plug,
                Section::Browser => Icon::Language,
            };
            menu = menu.child(
                t.nav(("settings-section", i), icon, self.t(section.title()))
                    .debug_selector(move || format!("settings-section-{section:?}"))
                    .gap_2()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .aria_selected(selected == section)
                    .when(selected == section, |b| b.bg(rgb(t.selected)))
                    .when(p.section.is_none() && p.cursor == Some(i), |b| {
                        b.border_color(rgb(t.focus))
                    })
                    .on_click(cx.listener(move |s, _, _, cx| s.show_section(section, cx))),
            );
        }
        menu
    }

    pub(super) fn preferences_view(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let p = &self.preferences;
        let selected = p.section.unwrap_or(Section::General);
        let page = div().flex().size_full().flex_1().min_h_0();
        let content = match p.section {
            None | Some(Section::General) => self.general_preferences(w, cx),
            // The virtualized list owns its scroll view.
            Some(Section::Memory) => {
                if let Some(id) = self.active {
                    return page.child(self.notes_panel(w, &self.chats[&id], cx));
                }
                column().child(t.muted(self.t(Key::ChooseHint)))
            }
            Some(Section::Keybindings) => return page.child(self.shortcut_settings(w, cx)),
            Some(Section::Models) => self.model_preferences(cx),
            Some(Section::Config) => self.config_preferences(w, cx),
            Some(section @ (Section::Mcp | Section::Skills)) => {
                self.extension_preferences(section, w, cx)
            }
            Some(Section::Plugins) => self.plugin_preferences(cx),
            Some(Section::Browser) => self.browser_preferences(cx),
            Some(Section::About) => self.about_preferences(cx),
        };
        page.child(
            column()
                .flex_1()
                .min_w_0()
                .h_full()
                .id(("settings-scroll", selected as usize))
                .overflow_y_scroll()
                .child(content.flex_shrink_0().p_4()),
        )
    }

    fn about_preferences(&self, cx: &Context<Self>) -> Div {
        use runtime::update::Update;
        let t = self.theme;
        let version = format!(
            "{} {}",
            self.t(Key::Version),
            runtime::update::build_version()
        );
        let (action, status) = match &self.preferences.update {
            Update::Idle => (Key::MenuUpdates, String::new()),
            Update::Checking => (Key::CheckingUpdates, String::new()),
            Update::Current => (Key::MenuUpdates, self.t(Key::UpToDate).to_string()),
            Update::Failed => (Key::Retry, self.t(Key::UpdateCheckFailed).to_string()),
            Update::Available(package) => (Key::DownloadUpdate, format!("v{}", package.version)),
            Update::Unsupported => (Key::MenuUpdates, self.t(Key::NoPackage).to_string()),
            Update::Downloading(percent) => (Key::DownloadingUpdate, format!("{percent}%")),
            Update::DownloadFailed => (Key::Retry, self.t(Key::DownloadFailed).to_string()),
            Update::Ready(ready) => (Key::RestartUpdate, format!("v{}", ready.package.version)),
            Update::Installing => (Key::InstallingUpdate, String::new()),
            Update::InstallFailed => (Key::Retry, self.t(Key::InstallFailed).to_string()),
        };
        let labels = [self.t(Key::Website), "GitHub"];
        column()
            .gap_2()
            .child(
                bar()
                    .gap_3()
                    .px_3()
                    .py_4()
                    .child(Icon::Oven.draw(44.).text_color(rgb(t.ink)))
                    .child(
                        column()
                            .gap_1()
                            .child(bar().child(heading("Oven")).child(t.muted(version)))
                            .child(t.muted(self.t(Key::Slogan)).text_size(px(ui::LABEL))),
                    ),
            )
            .children(ABOUT_LINKS.into_iter().enumerate().map(|(i, url)| {
                t.control(("about-link", i))
                    .debug_selector(move || format!("about-link-{i}"))
                    .aria_label(format!("{} · {url}", labels[i]))
                    .h(px(48.))
                    .px_3()
                    .gap_2()
                    .when(self.preferences.cursor == Some(i), |row| t.focused_row(row))
                    .child(div().flex_1().child(labels[i]))
                    .child(t.muted(url.trim_start_matches("https://")).truncate())
                    .child(Icon::Forward.draw(16.))
                    .on_click(move |_, _, cx| cx.open_url(url))
            }))
            .child(
                t.control("about-update")
                    .debug_selector(|| "about-update".into())
                    .aria_label(format!("{} {status}", self.t(action)))
                    .h(px(48.))
                    .px_3()
                    .gap_2()
                    .when(self.preferences.cursor == Some(ABOUT_LINKS.len()), |row| {
                        t.focused_row(row)
                    })
                    .child(div().flex_1().child(self.t(action)))
                    .child(t.muted(status).truncate())
                    .when_else(
                        self.preferences.update.busy(),
                        |row| row.cursor_default(),
                        |row| {
                            row.child(Icon::Forward.draw(16.))
                                .on_click(cx.listener(|s, _, w, cx| s.activate_update(w, cx)))
                        },
                    ),
            )
            .when_some(
                match &self.preferences.update {
                    Update::Downloading(percent) => Some(*percent),
                    _ => None,
                },
                |page, percent| {
                    page.child(
                        div()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgb(t.line))
                            .child(
                                div()
                                    .w(relative(f32::from(percent) / 100.))
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(t.accent)),
                            ),
                    )
                },
            )
    }

    fn general_focus(&self, control: GeneralControl) -> bool {
        let p = &self.preferences;
        p.section == Some(Section::General)
            && p.dropdown.is_none()
            && p.cursor
                .is_some_and(|i| GeneralControl::ALL.get(i) == Some(&control))
    }

    fn general_button(
        &self,
        button: Stateful<Div>,
        control: GeneralControl,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let button = button
            .border_1()
            .border_color(gpui::transparent_black())
            .when(self.general_focus(control), |b| {
                b.border_color(rgb(self.theme.ink))
            });
        if !control.enabled(cx.global::<General>()) {
            return button.opacity(0.4).cursor_default();
        }
        button.on_click(cx.listener(move |s, _, _, cx| s.activate_general(control, cx)))
    }

    fn appearance_cards(&self, g: &General, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut cards = bar().child(div().flex_1().child(self.t(Key::Appearance)));
        for (appearance, icon, key) in [
            (Appearance::Light, Icon::Sun, Key::Light),
            (Appearance::Dark, Icon::Moon, Key::Dark),
            (Appearance::System, Icon::Monitor, Key::System),
        ] {
            let selected = g.appearance == appearance;
            let control = GeneralControl::Theme(appearance);
            let card = t
                .control(("appearance", appearance as usize))
                .aria_label(self.t(key))
                .aria_selected(selected)
                .px_2()
                .gap_1()
                .rounded(px(ui::PANEL_RADIUS))
                .when(selected, |b| b.bg(rgb(t.faint)))
                .child(
                    icon.draw(18.)
                        .text_color(rgb(if selected { t.ink } else { t.muted })),
                )
                .child(self.t(key))
                .when(selected, |b| {
                    b.child(Icon::Check.draw(14.).text_color(rgb(t.ink)))
                });
            cards = cards.child(
                self.general_button(card, control, cx)
                    .when(!self.general_focus(control), |b| {
                        b.border_color(rgb(if selected { t.focus } else { t.line }))
                    }),
            );
        }
        cards
    }

    fn dropdown<const N: usize>(
        &self,
        menu: Dropdown,
        labels: [String; N],
        cx: &Context<Self>,
    ) -> Div {
        let width = px(168.);
        let t = self.theme;
        let p = &self.preferences;
        let open = p.dropdown == Some(menu);
        let g = cx.global::<General>();
        let selected = menu.selected(self.lang, g, &p.fonts);
        let current = if menu == Dropdown::Font {
            g.font_family.as_ref().unwrap_or(&labels[0])
        } else {
            &labels[selected]
        };
        let title = self.t(match menu {
            Dropdown::Preset => Key::ColorTheme,
            Dropdown::Font => Key::FontFamily,
            Dropdown::Mode => Key::DefaultMode,
            Dropdown::Language => Key::Language,
            Dropdown::Steps => Key::Steps,
            Dropdown::Replies => Key::FoldedReplies,
        });
        let swatches = |index| {
            bar().gap(px(2.)).children(
                t.swatches(ui::Preset::ALL[index])
                    .map(|color| div().size(px(10.)).rounded_full().bg(rgb(color))),
            )
        };
        let trigger = t
            .button(("settings-dropdown", menu as usize), current.clone(), false)
            .debug_selector(move || format!("settings-dropdown-{menu:?}"))
            .aria_label(format!("{title} · {current}"))
            .w_full()
            .gap_1()
            .justify_between()
            .bg(rgb(t.faint))
            .aria_expanded(open)
            .when(menu == Dropdown::Preset, |b| b.child(swatches(selected)))
            .border_1()
            .border_color(gpui::transparent_black())
            .when(
                open || self.general_focus(GeneralControl::Menu(menu)),
                |b| b.border_color(rgb(t.ink)),
            )
            .child(menu_arrow(t.muted, 14., open))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if !open {
                        s.open_dropdown(menu, cx)
                    }
                }),
            );
        let mut field = column().w(width).flex_shrink_0().child(trigger);
        if open {
            let list = column()
                .w(width)
                .p_1()
                .bg(rgb(t.page))
                .rounded(px(ui::RADIUS))
                .shadow_lg()
                .border_1()
                .border_color(rgb(t.line))
                .occlude()
                .on_mouse_down_out(cx.listener(|s, _, _, cx| s.close_dropdown(cx)));
            let mut list =
                list.id(("settings-list", menu as usize))
                    .when(menu == Dropdown::Font, |list| {
                        list.max_h(px(240.))
                            .overflow_y_scroll()
                            .track_scroll(&p.font_scroll)
                    });
            let fonts = if menu == Dropdown::Font {
                p.fonts.as_slice()
            } else {
                &[]
            };
            for (i, label) in labels.into_iter().chain(fonts.iter().cloned()).enumerate() {
                list = list.child(
                    t.button(("settings-choice", i), label, false)
                        .flex_shrink_0()
                        .debug_selector(move || format!("settings-choice-{i}"))
                        .px_2()
                        .gap_1()
                        .justify_between()
                        .aria_selected(i == selected)
                        .when(menu == Dropdown::Preset, |b| b.child(swatches(i)))
                        .when(i == selected, |b| b.child(Icon::Check.draw(14.)))
                        .when(p.cursor == Some(i), |b| b.bg(rgb(t.selected)))
                        .on_click(cx.listener(move |s, _, _, cx| s.choose_option(i, cx))),
                );
            }
            field = field.child(
                deferred(
                    anchored()
                        .position_mode(AnchoredPositionMode::Local)
                        .attach(
                            Bounds::new(Point::default(), size(width, px(ui::CONTROL))),
                            Anchor::BottomLeft,
                        )
                        .offset(point(px(0.), px(4.)))
                        .child(list),
                )
                .with_priority(4),
            );
        }
        bar().child(div().flex_1().child(title)).child(field)
    }

    fn general_preferences(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let g = cx.global::<General>();
        let padding = if w.viewport_size().height >= px(680.) {
            px(11.)
        } else {
            px(6.)
        };
        let row = |content: Div| content.py(padding).border_b_1().border_color(rgb(t.line));
        let modes = self.dropdown(
            Dropdown::Mode,
            MODES.map(|m| {
                m.map_or_else(
                    || self.t(Key::AutoMode).to_owned(),
                    |mode| super::composer::mode_info(mode).0,
                )
            }),
            cx,
        );
        let languages = self.dropdown(
            Dropdown::Language,
            Locale::ALL.map(|l| l.name().to_owned()),
            cx,
        );
        let mut size = bar().child(
            column()
                .flex_1()
                .gap_1()
                .child(self.t(Key::FontSize))
                .child(t.muted(self.t(Key::ChatOnly))),
        );
        for delta in [-1i8, 1] {
            let (label, key) = if delta < 0 {
                ("−", Key::DecreaseFont)
            } else {
                ("+", Key::IncreaseFont)
            };
            let button = t
                .button(("font-size", usize::from(delta > 0)), label, false)
                .aria_label(self.t(key))
                .tooltip(ui::hint(t, self.t(key)))
                .w(px(ui::CONTROL))
                .px_0()
                .bg(rgb(t.faint))
                .text_size(px(18.));
            size = size.child(self.general_button(button, GeneralControl::Size(delta), cx));
            if delta < 0 {
                size = size.child(format!("{} px", g.font_size));
            }
        }
        let options = |menu, labels: [Key; 2]| {
            row(self.dropdown(menu, labels.map(|key| self.t(key).to_owned()), cx))
        };
        column()
            .child(modes)
            .child(
                t.muted(self.t(Key::DefaultModeHint))
                    .mt_1()
                    .pb(padding)
                    .border_b_1()
                    .border_color(rgb(t.line)),
            )
            .child(row(languages))
            .child(row(self.appearance_cards(g, cx)))
            .child(row(self.dropdown(
                Dropdown::Preset,
                ui::Preset::ALL.map(|preset| self.t(preset.label()).to_owned()),
                cx,
            )))
            .child(row(size))
            .child(row(self.dropdown(
                Dropdown::Font,
                [self.t(Key::System).to_owned()],
                cx,
            )))
            .child(options(Dropdown::Steps, [Key::FoldAfter, Key::KeepOpen]))
            .child(options(
                Dropdown::Replies,
                [Key::FinalOnly, Key::AllReplies],
            ))
            .child(
                self.general_button(
                    bar()
                        .id("restore-window")
                        .debug_selector(|| "restore-window".into())
                        .role(Role::Switch)
                        .aria_label(self.t(Key::RestoreWindow))
                        .aria_toggled(g.restore_window.into())
                        .cursor_pointer()
                        .py(padding)
                        .gap_3()
                        .child(div().flex_1().child(self.t(Key::RestoreWindow)))
                        .child(self.preference_switch(g.restore_window)),
                    GeneralControl::RestoreWindow,
                    cx,
                ),
            )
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
            let chat = &self.chats[&i];
            if !chat.frame.levels.provider.needs_setup() {
                let picker = chat.model_picker("");
                if !picker.groups.is_empty() {
                    model = model.child(self.model_groups(picker, true, cx));
                }
            }
            model = model.child(buttons);
        } else {
            model = model
                .child(t.muted(self.t(Key::SetupHint)))
                .child(
                    t.nav("settings-guide", Icon::Oven, self.t(Key::RestartGuide))
                        .debug_selector(|| "settings-guide".into())
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.close_settings(cx);
                            s.start_onboarding(runtime::preferences::Onboarding::Welcome, cx);
                        })),
                )
                .child(
                    t.nav("settings-open", Icon::Folder, self.t(Key::Open))
                        .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
                )
        }
        model
    }

    fn preference_switch(&self, enabled: bool) -> Div {
        let t = self.theme;
        bar()
            .flex_shrink_0()
            .w(px(38.))
            .h(px(22.))
            .px(px(3.))
            .rounded_full()
            .bg(rgb(if enabled { t.good } else { t.line }))
            .when(enabled, |track| track.justify_end())
            .child(
                div()
                    .size(px(16.))
                    .rounded_full()
                    .bg(rgb(0xffffff))
                    .shadow_sm(),
            )
    }

    fn browser_preferences(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let g = cx.global::<General>();
        let settings = [
            g.browser_use,
            g.browser_screenshots,
            g.browser_files,
            g.browser_diagnostics,
        ];
        column()
            .gap_3()
            .child(heading(self.t(Key::Browser)))
            .child(t.muted(self.t(Key::BrowserHint)))
            .children(BROWSER_OPTIONS.into_iter().zip(settings).enumerate().map(
                |(i, ((label, hint), checked))| {
                    let enabled = i == 0 || g.browser_use;
                    let title = self.t(label);
                    bar()
                        .id(("browser-setting", i))
                        .role(Role::Switch)
                        .aria_label(title)
                        .aria_toggled((enabled && checked).into())
                        .debug_selector(move || format!("browser-setting-{i}"))
                        .gap_3()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(t.line))
                        .when(!enabled, |row| row.opacity(0.5))
                        .when(self.preferences.cursor == Some(i), |row| {
                            row.border_color(rgb(t.focus))
                        })
                        .when(enabled, |row| {
                            row.cursor_pointer()
                                .hover(move |b| b.bg(rgb(t.hover)))
                                .on_click(
                                    cx.listener(move |s, _, _, cx| s.toggle_browser_option(i, cx)),
                                )
                        })
                        .child(
                            column()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                                .child(t.muted(self.t(hint))),
                        )
                        .child(self.preference_switch(enabled && checked))
                },
            ))
    }

    fn plugin_preferences(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let content = column().gap_3().child(heading(self.t(Key::Plugins))).when(
            cfg!(any(target_os = "macos", windows)),
            |content| {
                content.child(
                    t.nav("plugin-browser", Icon::Language, self.t(Key::Browser))
                        .debug_selector(|| "plugin-browser".into())
                        .when(self.preferences.cursor == Some(0), |row| {
                            row.border_1().border_color(rgb(t.focus))
                        })
                        .child(div().flex_1())
                        .child(Icon::Forward.draw(14.))
                        .on_click(cx.listener(|s, _, _, cx| s.show_section(Section::Browser, cx))),
                )
            },
        );
        let Some(id) = self.active else {
            return content.child(t.muted(self.t(Key::ChooseHint)));
        };
        let plugins = &self.chats[&id].frame.plugins;
        if plugins.is_empty() {
            return content.child(t.muted(self.t(Key::NoPlugins)));
        }
        content.children(plugins.iter().enumerate().map(|(i, plugin)| {
            let enabled = plugin.generation.is_some();
            let summary = column()
                .flex_1()
                .gap_1()
                .when(!enabled, |row| row.text_color(rgb(t.muted)).opacity(0.72))
                .child(div().truncate().child(plugin.id.clone()))
                .when(!plugin.description.is_empty(), |row| {
                    row.child(
                        t.muted(plugin.description.clone())
                            .debug_selector(|| "plugin-description".into()),
                    )
                });
            let (key, selector) = if enabled {
                (Key::TurnOffPlugin, "plugin-off")
            } else {
                (Key::TurnOnPlugin, "plugin-on")
            };
            let name = plugin.id.clone();
            let digest = plugin.digest.clone();
            let toggle = t
                .control((selector, i))
                .role(Role::Switch)
                .aria_toggled(enabled.into())
                .aria_label(format!("{} {}", self.t(key), name))
                .debug_selector(|| selector.into())
                .px_1()
                .child(self.preference_switch(enabled))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if s.active != Some(id) {
                        return;
                    }
                    if enabled {
                        s.confirm_plugin_off(id, &name, w, cx);
                    } else {
                        s.run_plugin_command(id, format!("enable {name} {digest:.12}"), cx);
                    }
                }));
            bar()
                .pb_3()
                .border_b_1()
                .border_color(rgb(t.line))
                .child(summary)
                .child(toggle)
        }))
    }

    fn run_plugin_command(&mut self, id: ChatId, args: String, cx: &mut Context<Self>) {
        self.chat_action(id, cx, |chat, _| {
            chat.slash("plugins", args);
        });
        cx.notify();
    }

    fn confirm_plugin_off(&self, id: ChatId, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        let args = format!("disable {name}");
        self.confirm_warning(
            Key::ConfirmPluginOff,
            name,
            Key::TurnOffPlugin,
            w,
            cx,
            move |s, _, cx| {
                if s.active == Some(id)
                    && s.preferences.open
                    && s.preferences.section == Some(Section::Plugins)
                {
                    s.run_plugin_command(id, args, cx);
                }
            },
        );
    }

    fn config_preferences(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let p = &self.preferences;
        let mut config = column().gap_3().child(
            bar().child(
                t.button("open-config", self.t(Key::EditConfig), false)
                    .on_click(cx.listener(|s, _, _, cx| s.open_config(cx))),
            ),
        );
        if let Some(form) = &p.config
            && !p.busy
        {
            for (name, field) in runtime::settings::LABELS.iter().zip(&form.fields) {
                config = config.child(
                    bar()
                        .child(
                            column()
                                .flex_1()
                                .child(self.t(*name))
                                .when(*name == Key::CompactThreshold, |label| {
                                    label.child(t.muted(self.t(Key::CompactThresholdHint)))
                                }),
                        )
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
                    .when(p.config.is_some(), |b| {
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

impl Desktop {
    fn extension_actions(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        bar()
            .justify_end()
            .child(
                t.button("cancel-extension", self.t(Key::CancelDelete), false)
                    .on_click(cx.listener(|s, _, _, cx| s.edit_extension(false, cx))),
            )
            .child(
                t.button("save-extension", self.t(Key::NoteSave), true)
                    .on_click(cx.listener(|s, _, _, cx| s.save_extension(cx))),
            )
    }

    fn extension_preferences(&self, section: Section, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut content = column().gap_3();
        let Some(ext) = &self.preferences.extension else {
            return content;
        };
        let mcp = section == Section::Mcp;
        if mcp {
            content = content
                .child(heading(self.t(Key::Mcp)))
                .child(t.muted(self.t(Key::McpIntro)));
        } else {
            content = content.child(t.muted(self.t(Key::SkillHint)));
        }
        if ext.busy && (!mcp || !ext.editing) {
            return content.child(t.muted(self.t(Key::Running)));
        }
        if let Some(key) = ext.status.filter(|_| !mcp || !ext.editing) {
            content = content.child(
                t.muted(self.t(key))
                    .when(key != Key::ConfigSaved, |d| d.text_color(rgb(t.bad))),
            );
        }
        if !mcp && ext.editing {
            for (field, label) in
                ext.fields
                    .iter()
                    .zip([Key::SkillName, Key::NoteSummary, Key::NoteBody])
            {
                content = content.child(ui::labeled_field(
                    t.muted(self.t(label)),
                    t.field(field, w, cx),
                ));
            }
            return content.child(self.extension_actions(cx));
        }
        let mut buttons = bar().flex_wrap().child(
            t.button("reload-extension", self.t(Key::Reload), false)
                .on_click(cx.listener(move |s, _, _, cx| s.load_extensions(section, cx))),
        );
        if ext.status == Some(Key::BadConfig) {
            buttons = buttons.child(
                t.button("open-config", self.t(Key::EditConfig), false)
                    .on_click(cx.listener(|s, _, _, cx| s.open_config(cx))),
            );
        } else {
            buttons = buttons.child(
                t.button(
                    "edit-extension",
                    self.t(if mcp { Key::EditMcp } else { Key::AddSkill }),
                    !mcp,
                )
                .on_click(cx.listener(|s, _, _, cx| s.edit_extension(true, cx))),
            );
        }
        if mcp {
            if !ext.editing
                && ext.status.is_some_and(|key| key != Key::ConfigSaved)
                && ext.catalog.servers.is_empty()
            {
                return content.child(buttons);
            }
            return content.child(self.server_list(ext, buttons, cx));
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
                                t.muted(oven_host::display_path(path))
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
                        t.icon_button(
                            ("extension-folder", i),
                            self.t(Key::Reveal),
                            Icon::Folder.draw(16.),
                        )
                        .w(px(34.))
                        .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                    ),
            );
        }
        content
    }
}
