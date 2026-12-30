mod market;
mod mcp;
mod memory;
mod permissions;
mod providers;
mod ptc;
mod shortcuts;
mod storage;

pub(super) use providers::provider_choices;

use super::*;
use crate::desktop::preferences::{
    ABOUT_LINKS, BROWSER_OPTIONS, GeneralControl, Setting, browser_values, provider::SetupMode,
};
use runtime::preferences::{Appearance, General};

const SETTINGS_WIDTH: f32 = 720.;
const CARD_RADIUS: f32 = 16.;
const ROW_INSET: f32 = 16.;
const FIELD_HEIGHT: f32 = 32.;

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
            Section::General | Section::Browser | Section::About => Some(Key::AutoSaved),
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
            .px_6()
            .justify_center()
            .debug_selector(|| "settings-header".into())
            .on_mouse_down(MouseButton::Left, ui::drag_titlebar)
            .child(
                bar()
                    .w_full()
                    .max_w(px(SETTINGS_WIDTH))
                    .px_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(22.))
                            .truncate()
                            .child(self.theme.marquee(self.t(section.title()))),
                    )
                    .when_some(save_hint, |header, key| {
                        header.child(self.settings_hint(key))
                    }),
            );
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
                    ui::modal_backdrop()
                        .id("settings-backdrop")
                        .on_click(cx.listener(|s, _, _, cx| s.dismiss_settings_dialog(cx))),
                )
                .child(
                    t.modal_surface()
                        .id("settings-dialog")
                        .debug_selector(|| "settings-dialog".into())
                        .w(gpui::Length::Auto)
                        .min_w(px(400.).min((w.viewport_size().width - px(48.)).max(px(0.))))
                        .max_w(px(640.))
                        .max_h(w.viewport_size().height * 0.85)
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
        let compact = w.viewport_size().height < px(680.);
        let mut menu = column()
            .id("settings-navigation")
            .flex_1()
            .scrollable_with(&p.navigation_scroll)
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
                Section::Storage => Icon::HardDrive,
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
                        .when(compact, |b| b.h(px(30.)))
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
        let page = column().size_full().flex_1().items_center().px_6();
        let body = column()
            .debug_selector(|| "settings-body".into())
            .w_full()
            .max_w(px(SETTINGS_WIDTH))
            .px_1()
            .flex_1();
        let content = match p.section {
            None | Some(Section::General) => {
                // Reserve the controls, headings and wrapped hints before distributing
                // the remaining height across row padding and group gaps.
                let spacing = ((panel_body_height(w) - px(415.)) / 27.)
                    .clamp(px(3.), px(14.))
                    .floor();
                return page.child(
                    body.id("general-scroll")
                        .scrollable_with(&p.general_scroll)
                        .py(spacing + px(2.))
                        .gap(spacing * 2. + px(4.))
                        .children(Setting::GENERAL_GROUPS.map(|(title, items)| {
                            let rows = items
                                .iter()
                                .map(|&item| self.general_row(item, spacing, w, cx));
                            column()
                                .flex_shrink_0()
                                .gap(spacing.min(px(10.)))
                                .child(self.group_title(title))
                                .child(
                                    self.settings_card(rows)
                                        .debug_selector(move || format!("settings-card-{title:?}")),
                                )
                        })),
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
            Some(Section::Skills) if let Some(market) = self.skill_market() => {
                return page.child(body.child(self.market_panel(market, w, cx)));
            }
            Some(section @ (Section::Mcp | Section::Skills)) => {
                self.extension_preferences(section, w, cx)
            }
            Some(Section::Plugins) => self.plugin_preferences(cx),
            Some(Section::Browser) => self.browser_preferences(cx),
            Some(Section::Storage) => self.storage_preferences(cx),
            Some(Section::About) => self.about_preferences(cx),
        };
        let compact = w.viewport_size().height < px(680.);
        let body = body.id(("settings-scroll", selected as usize));
        let body = if selected == Section::Config {
            body.tab_group().scrollable_with(&p.config_focus.scroll)
        } else {
            body.scrollable()
        };
        page.child(
            body.py(if compact { px(6.) } else { px(16.) })
                .child(content.flex_shrink_0()),
        )
    }

    fn auto_download_switch(&self, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let enabled = cx.global::<General>().auto_download_updates;
        t.control("auto-download-updates")
            .debug_selector(|| "auto-download-updates".into())
            .role(Role::Switch)
            .aria_label(self.t(Key::AutoDownloadUpdates))
            .aria_toggled(enabled.into())
            .h_auto()
            .min_h(px(56.))
            .px(px(ROW_INSET))
            .py_2()
            .gap_3()
            .when(self.preferences.cursor == Some(ABOUT_LINKS.len()), |row| {
                t.focused_row(row)
            })
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .text_size(px(14.))
                    .child(self.t(Key::AutoDownloadUpdates))
                    .child(
                        t.muted(self.t(Key::AutoDownloadUpdatesHint))
                            .text_size(px(ui::LABEL)),
                    ),
            )
            .child(self.preference_switch(enabled))
            .on_click(cx.listener(|s, _, _, cx| s.toggle_auto_updates(cx)))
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
        let links = ABOUT_LINKS.into_iter().enumerate().map(|(i, url)| {
            t.control(("about-link", i))
                .debug_selector(move || format!("about-link-{i}"))
                .aria_label(format!("{} · {url}", labels[i]))
                .h(px(56.))
                .px(px(ROW_INSET))
                .text_size(px(14.))
                .when(i == 0, |b| b.rounded_t(px(CARD_RADIUS)))
                .gap_2()
                .when(self.preferences.cursor == Some(i), |row| t.focused_row(row))
                .child(div().flex_1().child(labels[i]))
                .child(
                    t.muted_marquee(url.trim_start_matches("https://"))
                        .truncate(),
                )
                .child(Icon::Forward.draw(16.))
                .on_click(move |_, _, cx| cx.open_url(url))
        });
        let update = t
            .control("about-update")
            .debug_selector(|| "about-update".into())
            .aria_label(format!("{} {status}", self.t(action)))
            .h(px(56.))
            .px(px(ROW_INSET))
            .text_size(px(14.))
            .rounded_b(px(CARD_RADIUS))
            .gap_2()
            .when(
                self.preferences.cursor == Some(ABOUT_LINKS.len() + 1),
                |row| t.focused_row(row),
            )
            .child(div().flex_1().child(self.t(action)))
            .child(t.muted_marquee(status).truncate())
            .when_else(
                self.preferences.update.busy(),
                |row| row.cursor_default(),
                |row| {
                    row.child(Icon::Forward.draw(16.))
                        .on_click(cx.listener(|s, _, w, cx| s.activate_update(w, cx)))
                },
            );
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
            .child(self.settings_card(links.chain([self.auto_download_switch(cx), update])))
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
                b.border_color(rgb(self.theme.focus))
            });
        if !control.enabled(cx.global::<General>()) {
            return button.opacity(0.4).cursor_default();
        }
        button.on_click(cx.listener(move |s, _, _, cx| s.activate_general(control, cx)))
    }

    fn appearance_control(&self, g: &General, cx: &Context<Self>) -> Div {
        self.theme
            .segmented()
            .debug_selector(|| "appearance-control".into())
            .children(
                [
                    (Appearance::System, Key::System),
                    (Appearance::Light, Key::Light),
                    (Appearance::Dark, Key::Dark),
                ]
                .map(|(appearance, key)| {
                    let button = self
                        .theme
                        .segment(
                            ("appearance", appearance as usize),
                            self.t(key),
                            g.appearance == appearance,
                        )
                        .debug_selector(move || format!("appearance-{key:?}"));
                    self.general_button(button, GeneralControl::Theme(appearance), cx)
                }),
            )
    }

    fn dropdown(
        &self,
        menu: Dropdown,
        labels: impl AsRef<[String]>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let width = px(184.);
        let t = self.theme;
        let p = &self.preferences;
        let open = p.dropdown == Some(menu);
        let g = cx.global::<General>();
        let selected = menu.selected(self, g);
        let labels = labels.as_ref();
        let legacy;
        let current = if menu == Dropdown::Font {
            g.font_family.as_ref().unwrap_or(&labels[0])
        } else if menu == Dropdown::Mode
            && selected == 0
            && let Some(mode) = g.mode.filter(|m| m.is_primary())
        {
            legacy = if mode == AgentMode::Ptc {
                self.t(Key::PtcDefaultUnavailable).to_owned()
            } else {
                super::composer::mode_info(mode).0
            };
            &legacy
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
            .h(px(FIELD_HEIGHT))
            .w_full()
            .gap_1()
            .justify_between()
            .bg(rgb(t.page))
            .rounded(px(ui::RADIUS))
            .text_size(px(14.))
            .aria_expanded(open)
            .when(menu == Dropdown::Preset, |b| b.child(swatches(selected)))
            .border_1()
            .border_color(rgb(t.line))
            .when(
                open || self.general_focus(GeneralControl::Menu(menu)),
                |b| b.border_color(rgb(t.focus)),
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
            let list = t
                .menu_surface(column())
                .w(width)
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
                    // Keep the search field anchored while filtering. Otherwise
                    // a short result list can flip the popup below its trigger.
                    list.h(px(ui::CONTROL * (p.fonts.len() + 1).min(6) as f32))
                });
            let indices = if font {
                self.font_options(cx)
            } else {
                (0..labels.len()).collect()
            };
            if indices.is_empty() {
                choices = choices.child(
                    self.settings_hint(Key::NoFonts)
                        .p_2()
                        .debug_selector(|| "no-fonts".into()),
                );
            }
            for (i, index) in indices.into_iter().enumerate() {
                let label = if index < labels.len() {
                    &labels[index]
                } else {
                    &p.fonts[index - labels.len()]
                };
                choices = choices.child(
                    t.menu_item(
                        ("settings-choice", i),
                        index == selected,
                        p.cursor == Some(i) && (index != selected || w.last_input_was_keyboard()),
                    )
                    .debug_selector(move || format!("settings-choice-{i}"))
                    .aria_label(label.clone())
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(t.marquee(label.clone())),
                    )
                    .when(menu == Dropdown::Preset, |b| b.child(swatches(index)))
                    .child(t.menu_check(index == selected))
                    .on_click(cx.listener(move |s, _, _, cx| s.choose_option(i, cx))),
                );
            }
            field = field.child(
                deferred(
                    anchored()
                        .position_mode(AnchoredPositionMode::Local)
                        .attach(
                            Bounds::new(Point::default(), size(width, px(FIELD_HEIGHT))),
                            Anchor::BottomLeft,
                        )
                        .offset(point(px(0.), px(4.)))
                        .child(popup.child(if font {
                            choices.scrollable_with(&p.font_scroll).into_any_element()
                        } else {
                            choices.into_any_element()
                        })),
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

    fn settings_card(&self, rows: impl IntoIterator<Item = impl IntoElement>) -> Div {
        let t = self.theme;
        let mut card = column()
            .flex_shrink_0()
            .rounded(px(CARD_RADIUS))
            .bg(rgb(t.page))
            .border_1()
            .border_color(rgb(t.line))
            .shadow_xs();
        for (i, row) in rows.into_iter().enumerate() {
            if i > 0 {
                card = card.child(div().h(px(1.)).flex_shrink_0().bg(rgb(t.line)));
            }
            card = card.child(row);
        }
        card
    }

    fn group_title(&self, key: Key) -> Div {
        div()
            .pl_1()
            .text_size(px(14.))
            .line_height(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.t(key))
    }

    fn setting_label(&self, item: Setting, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let key = item.label();
        let disabled =
            matches!(item, Setting::Browser(i) if i > 0 && !cx.global::<General>().browser_use);
        let title = bar()
            .text_size(px(14.))
            .line_height(px(20.))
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

    fn general_row(
        &self,
        item: Setting,
        spacing: Pixels,
        w: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let g = cx.global::<General>();
        let row = bar()
            .px(px(ROW_INSET))
            .py(spacing)
            .gap_3()
            .child(self.setting_label(item, cx));
        match item {
            Setting::Menu(menu) => row.child(match menu {
                Dropdown::Mode => self.dropdown(
                    menu,
                    std::iter::once(self.t(Key::AutoMode).to_owned())
                        .chain(
                            self.preference_modes()
                                .iter()
                                .map(|&m| super::composer::mode_info(m).0),
                        )
                        .collect::<Vec<_>>(),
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
                Dropdown::Font => self.dropdown(menu, [self.t(Key::System).to_owned()], w, cx),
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
                    .rounded_b(px(CARD_RADIUS))
                    .min_h(px(FIELD_HEIGHT) + spacing * 2.)
                    .px(px(ROW_INSET - 1.))
                    .cursor_pointer()
                    .hover(move |b| b.bg(rgb(t.hover)))
                    .child(
                        self.preference_switch(g.restore_window)
                            .debug_selector(|| "restore-switch".into()),
                    );
                return self
                    .general_button(toggle, GeneralControl::RestoreWindow, cx)
                    .into_any_element();
            }
            Setting::Appearance => row.child(self.appearance_control(g, cx)),
            Setting::Size => row.child(self.font_size_control(g, cx)),
            _ => unreachable!("unexpected general setting"),
        }
        .into_any_element()
    }

    fn font_size_control(&self, g: &General, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut size = t.segmented().debug_selector(|| "size-control".into());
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
                .size(px(28.))
                .px_0()
                .text_size(px(18.));
            size = size.child(self.general_button(button, GeneralControl::Size(delta), cx));
            if delta < 0 {
                size = size.child(
                    div()
                        .w(px(60.))
                        .text_center()
                        .text_size(px(14.))
                        .child(format!("{} px", g.font_size)),
                );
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
        let (track, thumb) = self.theme.switch_colors(enabled);
        bar()
            .flex_shrink_0()
            .w(px(34.))
            .h(px(20.))
            .px(px(2.))
            .rounded_full()
            .bg(rgb(track))
            .when(enabled, |track| track.justify_end())
            .child(
                div()
                    .size(px(16.))
                    .rounded_full()
                    .bg(rgb(thumb))
                    .shadow_sm(),
            )
    }

    fn browser_preferences(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let g = cx.global::<General>();
        let values = browser_values(g);
        let row = |i: usize| {
            let checked = values[i];
            let enabled = i == 0 || g.browser_use;
            bar()
                .id(("browser-setting", i))
                .px(px(ROW_INSET - 1.))
                .py_3()
                .gap_3()
                .when(i <= 1, |b| b.rounded_t(px(CARD_RADIUS)))
                .when(i == 0 || i == values.len() - 1, |b| {
                    b.rounded_b(px(CARD_RADIUS))
                })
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
                )
        };
        column()
            .gap_3()
            .child(self.settings_hint(Key::BrowserHint))
            .child(self.settings_card([row(0)]))
            .child(self.group_title(Key::BrowserAccess).mt_3())
            .when(!g.browser_use, |p| {
                p.child(self.settings_hint(Key::BrowserPaused))
            })
            .child(self.settings_card((1..values.len()).map(row)))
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
        let rows = plugins.iter().enumerate().map(|(i, plugin)| {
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
            let inspect_id = plugin.id.clone();
            let inspect = t
                .button(("inspect-plugin", i), self.t(Key::InspectPlugin), false)
                .debug_selector(|| "inspect-plugin".into())
                .on_click(cx.listener(move |s, _, _, cx| {
                    if s.active == Some(id) {
                        s.close_settings(cx);
                        s.run_plugin_command(id, format!("inspect {inspect_id}"), cx);
                    }
                }));
            bar()
                .px(px(ROW_INSET))
                .py_3()
                .child(summary)
                .child(inspect)
                .child(toggle)
        });
        content.child(self.settings_card(rows))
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

    fn title_model(&self, field: &Entity<Field>, w: &Window, cx: &Context<Self>) -> Div {
        use oven_app::config::{AppConfig, NATIVE_TITLE, NO_TITLE};
        let t = self.theme;
        let current = field.read(cx).text.trim();
        let mut choices = bar().flex_wrap().gap_1();
        let offer = |id: &'static str, value: &str, label: String| {
            let selected = current == value;
            let value = value.to_owned();
            let field = field.clone();
            let button = t
                .button(id, label, false)
                .aria_selected(selected)
                .max_w_full()
                .bg(rgb(if selected { t.selected } else { t.faint }))
                .child(t.menu_check(selected))
                .on_click(move |_, _, cx| field.update(cx, |f, cx| f.set(value.clone(), cx)));
            self.config_button(id, button, cx)
        };
        choices = choices
            .child(offer(
                "title-native",
                NATIVE_TITLE,
                self.t(Key::NativeTitle).into(),
            ))
            .child(offer("title-off", NO_TITLE, self.t(Key::NoTitle).into()));
        if let Some(session) = self.active_session() {
            let levels = &session.frame.levels;
            let models = std::iter::once(&levels.model)
                .chain(
                    levels
                        .models
                        .iter()
                        .map(|m| &m.id)
                        .filter(|id| *id != &levels.model),
                )
                .filter(|id| AppConfig::valid_title_model(id) && id.contains('/'));
            for (id, model) in ["title-model-0", "title-model-1", "title-model-2"]
                .into_iter()
                .zip(models)
            {
                choices = choices.child(offer(id, model, model.clone()));
            }
        }
        self.settings_card([column()
            .p(px(ROW_INSET))
            .gap_2()
            .child(self.setting_label(Setting::Config(runtime::settings::TITLE_FIELD), cx))
            .child(
                t.field(field, w, cx)
                    .debug_selector(|| "title-model-input".into()),
            )
            .child(choices)])
    }

    fn config_preferences(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let p = &self.preferences;
        let mut config = column()
            .gap_2()
            .children(self.project_environment_settings(cx));
        if let Some(form) = &p.config
            && !p.busy
        {
            let row = |i: usize| {
                let item = Setting::Config(i);
                let field = &form.fields[i];
                let input = t
                    .field(field, w, cx)
                    .debug_selector(move || format!("config-field-{i}"))
                    .when(
                        item.label() == Key::CompactThreshold
                            && !field.read(cx).text.trim_end().ends_with(['%', '％']),
                        |field| {
                            field.relative().pr(px(32.)).child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .right_3()
                                    .flex()
                                    .items_center()
                                    .debug_selector(|| "threshold-unit".into())
                                    .text_color(rgb(t.muted))
                                    .child("%"),
                            )
                        },
                    );
                bar()
                    .px(px(ROW_INSET))
                    .py_3()
                    .gap_3()
                    .child(self.setting_label(item, cx))
                    .child(div().w(px(115.)).flex_shrink_0().child(input.shadow_xs()))
            };
            config = config
                .child(self.group_title(Key::RequestGroup))
                .child(self.settings_card([row(0), row(1)]))
                .child(self.group_title(Key::ExecutionGroup).mt_4())
                .child(self.settings_card((2..runtime::settings::TITLE_FIELD).map(row)))
                .child(self.permission_defaults(form.permissions, cx))
                .child(self.ptc_settings(form, cx))
                .child(self.title_model(&form.fields[runtime::settings::TITLE_FIELD], w, cx));
        }
        if let Some(status) = p.status {
            let status = if status == Key::ConfigChanged {
                Key::ConfigReloadWarning
            } else {
                status
            };
            config = config.child(self.settings_hint(status).text_color(rgb(
                if matches!(status, Key::ConfigSaved | Key::PtcSaved) {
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
                    .child(
                        self.config_button(
                            "open-config",
                            t.button("open-config", self.t(Key::EditConfig), false),
                            cx,
                        )
                        .on_click(cx.listener(|s, _, _, cx| s.open_config(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        self.config_button(
                            "reload-config",
                            t.button("reload-config", self.t(Key::Reload), false),
                            cx,
                        )
                        .on_click(cx.listener(|s, _, _, cx| s.config_task(false, cx))),
                    )
                    .when(p.config.is_some(), |b| {
                        b.child(
                            self.config_button(
                                "save-config",
                                t.button("save-config", self.t(Key::Save), true),
                                cx,
                            )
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
            content = content.child(t.muted(self.t(key)).when(
                !matches!(key, Key::ConfigSaved | Key::MarketInstalled),
                |d| d.text_color(rgb(t.bad)),
            ));
        }
        if !mcp && ext.editing {
            for (field, label) in
                ext.fields
                    .iter()
                    .zip([Key::SkillName, Key::NoteSummary, Key::SkillBody])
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
        buttons = buttons.child(
            t.button("skill-market", self.t(Key::SkillMarket), false)
                .debug_selector(|| "skill-market".into())
                .bg(rgb(t.surface))
                .when(self.preferences.cursor == Some(0), |button| {
                    t.focused_row(button)
                })
                .on_click(cx.listener(|s, _, _, cx| s.open_market(cx))),
        );
        content = content.child(buttons).child(t.muted(format!(
            "{} · {}",
            self.t(section.title()),
            ext.catalog.rows.len()
        )));
        let rows = ext
            .catalog
            .rows
            .iter()
            .enumerate()
            .map(|(i, (name, path))| {
                let file = path.clone();
                let reveal = path.clone();
                bar()
                    .id(("extension-row", i))
                    .px(px(ROW_INSET))
                    .py_3()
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
                    )
            });
        content.when(!ext.catalog.rows.is_empty(), |c| {
            c.child(self.settings_card(rows))
        })
    }
}
