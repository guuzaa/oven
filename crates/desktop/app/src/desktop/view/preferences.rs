mod mcp;
mod memory;
mod providers;
mod shortcuts;

pub(super) use providers::provider_choices;

use super::*;
use crate::desktop::preferences::{
    ABOUT_LINKS, BROWSER_OPTIONS, GeneralControl, Setting, browser_values, provider::SetupMode,
};
use runtime::preferences::{Appearance, General};

impl Desktop {
    pub(super) fn settings_panel(&self, w: &Window, cx: &Context<Self>) -> Div {
        let content = match self.preferences.section {
            None | Some(Section::General) if self.preferences.dropdown.is_none() => self
                .regions
                .general
                .element(self, w, cx, div().flex_1().min_h_0()),
            Some(Section::Memory)
                if self.active_session().is_some_and(|c| {
                    c.notes.selected.is_none() && !c.notes.busy && c.notes.error.is_none()
                }) =>
            {
                self.regions
                    .notes
                    .element(self, w, cx, div().flex_1().min_h_0())
            }
            _ => self.preferences_view(w, cx).into_any_element(),
        };
        let section = self.preferences.section.unwrap_or(Section::General);
        let save_hint = match section {
            Section::General | Section::Browser => Some(Key::AutoSaved),
            Section::Config
                if self
                    .preferences
                    .config
                    .as_ref()
                    .is_some_and(|form| form.dirty(cx)) =>
            {
                Some(Key::PendingChanges)
            }
            Section::Config => Some(Key::SaveRequired),
            _ => None,
        };
        let header = self
            .panel_header(w)
            .border_b_1()
            .border_color(rgb(self.theme.line))
            .debug_selector(|| "settings-header".into())
            .child(
                self.header_space()
                    .gap_3()
                    .child(
                        div()
                            .text_color(rgb(self.theme.muted))
                            .child(self.t(Key::Preferences)),
                    )
                    .child(div().text_color(rgb(self.theme.muted)).child("/"))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(16.))
                            .truncate()
                            .child(self.theme.marquee(self.t(section.title()))),
                    ),
            )
            .when_some(save_hint, |header, key| {
                header.child(self.settings_hint(key))
            });
        self.panel_surface().child(header).child(content)
    }

    pub(super) fn settings_dialog(&self, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let t = self.theme;
        let (title, content, back) =
            if let Some(c) = self.active_session().filter(|c| c.in_settings()) {
                match c.panel() {
                    Panel::Providers => (Key::Providers, self.providers(w, c, cx), true),
                    Panel::Models => (Key::Models, self.models(w, c, cx), true),
                    Panel::Setup => {
                        let title = match c.setup.mode {
                            SetupMode::Connect => Key::AddProvider,
                            SetupMode::AddModel if c.setup.editing_model => Key::EditModel,
                            SetupMode::AddModel => Key::Configure,
                            SetupMode::Manage { .. } => Key::ProviderSettings,
                        };
                        (title, self.setup(w, c, cx), true)
                    }
                    _ => unreachable!("unexpected settings panel"),
                }
            } else if let Some(id) = self.memory_session() {
                let c = &self.sessions[&id];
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

    pub(super) fn settings_navigation(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.sidebar_theme();
        let p = &self.preferences;
        let selected = p.section.unwrap_or(Section::General);
        let compact = w.viewport_size().height < px(640.);
        let mut menu = column()
            .id("settings-navigation")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&p.navigation_scroll)
            .gap(if compact { px(0.) } else { px(2.) });
        let mut side = column().flex_1().gap_2();
        let filtering = !p.query(cx).is_empty();
        if let Some(search) = &p.search {
            side = side.child(
                bar()
                    .gap_1()
                    .child(
                        t.field(search, w, cx)
                            .debug_selector(|| "settings-search".into())
                            .py_1()
                            .px_2()
                            .min_w_0()
                            .flex_1(),
                    )
                    .when(filtering, |row| {
                        row.child(
                            t.icon_button(
                                "clear-settings-search",
                                self.t(Key::ClearSettingsSearch),
                                Icon::Close.draw(15.),
                            )
                            .w(px(26.))
                            .on_click(cx.listener(|s, _, _, cx| s.clear_settings_search(cx))),
                        )
                    }),
            );
        }
        let results = self.settings_results(cx);
        if results.is_empty() {
            menu = menu.child(t.muted(self.t(Key::NoSettings)).px_2().py_3());
        }
        let group_gap = if compact { px(6.) } else { px(18.) };
        let divider_gap = if compact { px(6.) } else { px(12.) };
        let mut previous = None;
        for (i, result) in results.into_iter().enumerate() {
            let section = result.section;
            let mut entry = column().flex_shrink_0();
            if !filtering && section.group() != previous {
                previous = section.group();
                entry = entry.child(if let Some(group) = previous {
                    t.muted(self.t(group))
                        .text_size(px(ui::LABEL))
                        .font_weight(FontWeight::MEDIUM)
                        .px_2()
                        .when(i > 0, |h| h.mt(group_gap))
                        .mb_1()
                } else {
                    div().h(px(1.)).bg(rgb(t.line)).mx_2().my(divider_gap)
                });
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
            let label = result.item.map_or(section.title(), Setting::label);
            let focused = p.search_cursor == Some(i)
                || (!filtering && p.section.is_none() && p.cursor == Some(i));
            menu = menu.child(
                entry.child(
                    t.nav(("settings-section", i), icon, self.t(label))
                        .when(result.item.is_some(), |b| {
                            b.tooltip(ui::hint(
                                t,
                                format!("{} / {}", self.t(section.title()), self.t(label)),
                            ))
                        })
                        .debug_selector(move || format!("settings-section-{section:?}"))
                        .gap_2()
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .aria_selected(!filtering && selected == section)
                        .when(!filtering && selected == section, |b| b.bg(rgb(t.selected)))
                        .when(focused, |b| b.border_color(rgb(t.focus)))
                        .on_click(cx.listener(move |s, _, _, cx| s.select_setting(result, cx))),
                ),
            );
        }
        side.child(menu)
    }

    pub(super) fn preferences_view(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let p = &self.preferences;
        let selected = p.section.unwrap_or(Section::General);
        let page = column().size_full().flex_1().items_center().px_4();
        let body = column()
            .debug_selector(|| "settings-body".into())
            .w_full()
            .max_w(px(ui::CONTENT))
            .flex_1();
        let content = match p.section {
            None | Some(Section::General) => {
                // The nine regular rows and group headings need room for a wrapped mode hint.
                let compact = panel_body_height(w) < px(648.);
                return page.child(
                    body.id("general-scroll")
                        .overflow_y_scroll()
                        .track_scroll(&p.general_scroll)
                        .py(if compact { px(6.) } else { px(16.) })
                        .children(self.general_preferences(compact, w, cx)),
                );
            }
            // The virtualized list owns its scroll view.
            Some(Section::Memory) => {
                if let Some(id) = self.active {
                    return page.child(body.child(self.notes_panel(w, &self.sessions[&id], cx)));
                }
                column().child(t.muted(self.t(Key::ChooseHint)))
            }
            Some(Section::Keybindings) => {
                return page.child(body.child(self.shortcut_settings(w, cx)));
            }
            Some(Section::Models) => self.model_preferences(cx),
            Some(Section::Config) => self.config_preferences(w, cx),
            Some(section @ (Section::Mcp | Section::Skills)) => {
                self.extension_preferences(section, w, cx)
            }
            Some(Section::Plugins) => self.plugin_preferences(cx),
            Some(Section::Browser) => self.browser_preferences(cx),
            Some(Section::About) => self.about_preferences(cx),
        };
        let compact = w.viewport_size().height < px(680.);
        page.child(
            body.id(("settings-scroll", selected as usize))
                .overflow_y_scroll()
                .py(if compact { px(6.) } else { px(16.) })
                .child(content.flex_shrink_0()),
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
                    .child(
                        t.muted_marquee(url.trim_start_matches("https://"))
                            .truncate(),
                    )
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
                    .child(t.muted_marquee(status).truncate())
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
        let mut cards = bar().gap_1().flex_wrap().justify_end();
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
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let width = px(184.);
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
        let title = self.t(Setting::Menu(menu).label());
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
            let font = menu == Dropdown::Font;
            let mut popup = list.id(("settings-list", menu as usize));
            if font && let Some(search) = &p.font_search {
                popup = popup.child(
                    t.field(search, w, cx)
                        .debug_selector(|| "font-search".into())
                        .py_1()
                        .px_2()
                        .mb_1(),
                );
            }
            let mut choices = column()
                .id(("settings-options", menu as usize))
                .when(font, |list| {
                    list.max_h(px(204.))
                        .overflow_y_scroll()
                        .track_scroll(&p.font_scroll)
                });
            let indices = if font {
                self.font_options(cx)
            } else {
                (0..N).collect()
            };
            if indices.is_empty() {
                choices = choices.child(
                    self.settings_hint(Key::NoFonts)
                        .p_2()
                        .debug_selector(|| "no-fonts".into()),
                );
            }
            for (i, index) in indices.into_iter().enumerate() {
                let label = if index < N {
                    &labels[index]
                } else {
                    &p.fonts[index - N]
                };
                choices = choices.child(
                    t.button(("settings-choice", i), label.clone(), false)
                        .flex_shrink_0()
                        .debug_selector(move || format!("settings-choice-{i}"))
                        .px_2()
                        .gap_1()
                        .justify_between()
                        .aria_selected(index == selected)
                        .when(menu == Dropdown::Preset, |b| b.child(swatches(i)))
                        .when(index == selected, |b| b.child(Icon::Check.draw(14.)))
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
                        .child(popup.child(choices)),
                )
                .with_priority(4),
            );
        }
        field
    }

    fn settings_hint(&self, key: Key) -> Div {
        self.theme
            .muted(self.t(key))
            .text_size(px(ui::LABEL))
            .line_height(px(19.))
    }

    fn group_title(&self, key: Key) -> Div {
        div()
            .text_size(px(16.))
            .line_height(px(22.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.t(key))
    }

    fn setting_label(&self, item: Setting, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let key = item.label();
        let disabled =
            matches!(item, Setting::Browser(i) if i > 0 && !cx.global::<General>().browser_use);
        let title = bar()
            .gap_1()
            .child(div().min_w_0().child(self.t(key)))
            .when(!disabled && self.modified(item, cx), |label| {
                let hint = format!("{} · {}", self.t(key), self.t(Key::ModifiedSetting));
                label.child(
                    t.icon_button(
                        ("reset-setting", key as usize),
                        hint,
                        Icon::Refresh.draw(14.).text_color(rgb(t.muted)),
                    )
                    .debug_selector(move || format!("reset-{key:?}"))
                    .size(px(22.))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        s.reset_setting(item, cx);
                    })),
                )
            });
        column()
            .flex_1()
            .gap(px(3.))
            .child(title)
            .when_some(item.hint(), |label, hint| {
                label.child(self.settings_hint(hint))
            })
    }

    fn general_preferences(&self, compact: bool, w: &Window, cx: &Context<Self>) -> Vec<Div> {
        let t = self.theme;
        let g = cx.global::<General>();
        Setting::GENERAL
            .into_iter()
            .map(|item| {
                let mut block = column().flex_shrink_0();
                let group = match item {
                    Setting::Menu(Dropdown::Mode) => Some(Key::StartupGroup),
                    Setting::Menu(Dropdown::Language) => Some(Key::InterfaceGroup),
                    Setting::Size => Some(Key::MessageGroup),
                    _ => None,
                };
                if let Some(title) = group {
                    let space = if compact { px(6.) } else { px(16.) };
                    block = block
                        .when(title != Key::StartupGroup, |b| {
                            b.mt(space).pt(space).border_t_1().border_color(rgb(t.line))
                        })
                        .child(
                            self.group_title(title)
                                .mb(if compact { px(0.) } else { px(6.) }),
                        );
                }
                let row = bar()
                    .py(if compact { px(3.) } else { px(7.) })
                    .child(self.setting_label(item, cx));
                let row = match item {
                    Setting::Menu(menu) => row.child(match menu {
                        Dropdown::Mode => self.dropdown(
                            menu,
                            MODES.map(|mode| {
                                mode.map_or_else(
                                    || self.t(Key::AutoMode).to_owned(),
                                    |m| super::composer::mode_info(m).0,
                                )
                            }),
                            w,
                            cx,
                        ),
                        Dropdown::Language => {
                            self.dropdown(menu, Locale::ALL.map(|l| l.name().to_owned()), w, cx)
                        }
                        Dropdown::Preset => self.dropdown(
                            menu,
                            ui::Preset::ALL.map(|p| self.t(p.label()).to_owned()),
                            w,
                            cx,
                        ),
                        Dropdown::Font => {
                            self.dropdown(menu, [self.t(Key::System).to_owned()], w, cx)
                        }
                        Dropdown::Steps | Dropdown::Replies => {
                            let options = if menu == Dropdown::Steps {
                                [Key::FoldAfter, Key::KeepOpen]
                            } else {
                                [Key::FinalOnly, Key::AllReplies]
                            };
                            self.dropdown(menu, options.map(|key| self.t(key).to_owned()), w, cx)
                        }
                    }),
                    Setting::Restore => {
                        let toggle = row
                            .id("restore-window")
                            .debug_selector(|| "restore-window".into())
                            .role(Role::Switch)
                            .aria_label(self.t(Key::RestoreWindow))
                            .aria_toggled(g.restore_window.into())
                            .rounded(px(ui::RADIUS))
                            .cursor_pointer()
                            .hover(move |b| b.bg(rgb(t.hover)))
                            .child(self.preference_switch(g.restore_window));
                        return block.child(self.general_button(
                            toggle,
                            GeneralControl::RestoreWindow,
                            cx,
                        ));
                    }
                    Setting::Appearance => row.child(self.appearance_cards(g, cx)),
                    Setting::Size => row.child(self.font_size_control(g, cx)),
                    _ => unreachable!("unexpected general setting"),
                };
                block.child(row)
            })
            .collect()
    }

    fn font_size_control(&self, g: &General, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut size = bar();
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
        size
    }

    fn model_preferences(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut model = column().gap_2();
        if let Some(i) = self.active {
            let session = &self.sessions[&i];
            let levels = &session.frame.levels;
            let connected =
                !levels.configured_providers.is_empty() || !levels.provider.needs_setup();
            let buttons = bar()
                .gap_2()
                .child(
                    self.panel_button(
                        "settings-provider",
                        self.t(Key::AddProvider),
                        Panel::Providers,
                        cx,
                    )
                    .bg(rgb(t.faint)),
                )
                .when(connected, |b| {
                    b.child(
                        self.panel_button("settings-model", self.t(Key::Models), Panel::Models, cx)
                            .bg(rgb(t.faint)),
                    )
                });
            model = model
                .child(self.settings_hint(Key::ProviderKeyHint))
                .child(buttons);
            if connected {
                model = model.child(self.model_groups(session.model_picker(""), true, cx));
            }
        } else {
            model = model
                .child(self.settings_hint(Key::SetupHint))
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
        let mut page = column().gap_2().child(self.settings_hint(Key::BrowserHint));
        for (i, checked) in browser_values(g).into_iter().enumerate() {
            let enabled = i == 0 || g.browser_use;
            if i == 1 {
                page = page
                    .child(
                        self.group_title(Key::BrowserAccess)
                            .mt_2()
                            .pt_4()
                            .border_t_1()
                            .border_color(rgb(t.line)),
                    )
                    .when(!enabled, |p| {
                        p.child(self.settings_hint(Key::BrowserPaused))
                    });
            }
            let row = bar()
                .id(("browser-setting", i))
                .py_2()
                .gap_3()
                .rounded(px(ui::RADIUS))
                .role(Role::Switch)
                .aria_label(self.t(BROWSER_OPTIONS[i].0))
                .aria_toggled((enabled && checked).into())
                .debug_selector(move || format!("browser-setting-{i}"))
                .border_1()
                .border_color(gpui::transparent_black())
                .when(enabled && self.preferences.cursor == Some(i), |b| {
                    b.border_color(rgb(t.focus))
                })
                .when_else(
                    enabled,
                    |b| {
                        b.cursor_pointer()
                            .hover(move |b| b.bg(rgb(t.hover)))
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.toggle_browser_option(i, cx)),
                            )
                    },
                    |b| b.cursor_default().text_color(rgb(t.muted)),
                )
                .child(self.setting_label(Setting::Browser(i), cx))
                .child(
                    self.preference_switch(enabled && checked)
                        .when(!enabled, |b| b.opacity(0.5)),
                );
            page = page.child(row);
        }
        page
    }

    fn plugin_preferences(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let content = column()
            .gap_3()
            .when(cfg!(any(target_os = "macos", windows)), |content| {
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
            });
        let Some(id) = self.active else {
            return content.child(t.muted(self.t(Key::ChooseHint)));
        };
        let plugins = &self.sessions[&id].frame.plugins;
        if plugins.is_empty() {
            return content.child(self.settings_hint(Key::NoPlugins));
        }
        let content = content.child(self.settings_hint(Key::PluginApprovalHint));
        content.children(plugins.iter().enumerate().map(|(i, plugin)| {
            let enabled = plugin.generation.is_some();
            let summary = column()
                .id(("plugin-summary", i))
                .flex_1()
                .gap_1()
                .when(!enabled, |row| row.text_color(rgb(t.muted)))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(t.marquee(plugin.id.clone())),
                )
                .when(!plugin.description.is_empty(), |row| {
                    row.child(
                        t.muted(plugin.description.clone())
                            .text_size(px(ui::LABEL))
                            .line_height(px(19.))
                            .debug_selector(|| "plugin-description".into()),
                    )
                });
            let (key, selector) = if enabled {
                (Key::DisablePlugin, "plugin-off")
            } else {
                (Key::EnablePlugin, "plugin-on")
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

    fn run_plugin_command(&mut self, id: LocalSessionId, args: String, cx: &mut Context<Self>) {
        self.session_action(id, cx, |session, _| {
            session.slash("plugins", args);
        });
        cx.notify();
    }

    fn confirm_plugin_off(
        &self,
        id: LocalSessionId,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let args = format!("disable {name}");
        self.confirm_warning(
            Key::ConfirmPluginOff,
            &format!("{name}\n{}", self.t(Key::PluginRevocationHint)),
            Key::DisablePlugin,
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
        let mut config = column().gap_2();
        if let Some(form) = &p.config
            && !p.busy
        {
            for (i, field) in form.fields.iter().enumerate() {
                let item = Setting::Config(i);
                match item.label() {
                    Key::Timeout => config = config.child(self.group_title(Key::RequestGroup)),
                    Key::Iterations => {
                        config = config.child(
                            self.group_title(Key::ExecutionGroup)
                                .mt_3()
                                .pt_4()
                                .border_t_1()
                                .border_color(rgb(t.line)),
                        )
                    }
                    _ => {}
                }
                let input = t
                    .field(field, w, cx)
                    .debug_selector(move || format!("config-field-{i}"))
                    .when(
                        item.label() == Key::CompactThreshold
                            && !field.read(cx).text.trim_end().ends_with(['%', '％']),
                        |field| {
                            field.flex().items_center().gap_1().child(
                                div()
                                    .flex_shrink_0()
                                    .debug_selector(|| "threshold-unit".into())
                                    .text_color(rgb(t.muted))
                                    .child("%"),
                            )
                        },
                    );
                config = config.child(
                    bar()
                        .py_1()
                        .child(self.setting_label(item, cx))
                        .child(div().w(px(115.)).child(input)),
                );
            }
        }
        if let Some(status) = p.status {
            let status = if status == Key::ConfigChanged {
                Key::ConfigReloadWarning
            } else {
                status
            };
            config = config.child(self.settings_hint(status).text_color(rgb(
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
                    .mt_3()
                    .pt_3()
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .child(
                        t.button("open-config", self.t(Key::EditConfig), false)
                            .on_click(cx.listener(|s, _, _, cx| s.open_config(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        t.button("reload-config", self.t(Key::Reload), false)
                            .on_click(cx.listener(|s, _, _, cx| s.config_task(false, cx))),
                    )
                    .when(p.config.is_some(), |b| {
                        b.child(
                            t.button("save-config", self.t(Key::Save), true)
                                .on_click(cx.listener(|s, _, _, cx| s.config_task(true, cx))),
                        )
                    }),
            );
        } else {
            config = config.child(self.settings_hint(Key::Running));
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
        content =
            content.child(self.settings_hint(if mcp { Key::McpIntro } else { Key::SkillHint }));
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
                    .id(("extension-row", i))
                    .pb_3()
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(
                        column()
                            .flex_1()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(t.marquee(name.clone())),
                            )
                            .child(
                                t.muted_marquee(oven_host::display_path(path))
                                    .text_size(px(ui::LABEL))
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
