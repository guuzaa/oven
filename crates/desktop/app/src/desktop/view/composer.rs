mod model_menu;
mod model_picker;
mod request;
mod usage;

use super::*;
mod inline;
pub(in crate::desktop) use inline::TextPreview;

// Give the last message the same clearance as the negative footer margin.
pub(super) const OVERLAP: f32 = 112.;
const USAGE_HEIGHT: f32 = 21.;
const TOOLBAR_HEIGHT: f32 = 45.;
const ACTION_SIZE: f32 = 32.;

fn expanded_height(w: &Window) -> Pixels {
    let height = w.viewport_size().height;
    #[cfg(windows)]
    let height = height - px(app_menu::TITLE_HEIGHT);
    height - px(ui::HEADER)
}

pub(super) fn mode_info(mode: AgentMode) -> (String, Icon, Key) {
    match mode {
        AgentMode::Agent => ("Agent".into(), Icon::Agent, Key::AgentHelp),
        AgentMode::Plan => ("Plan".into(), Icon::Plan, Key::PlanHelp),
        AgentMode::Custom(_) => (mode.label().to_owned(), Icon::Agent, Key::AgentHelp),
        AgentMode::Ask => ("Ask".into(), Icon::Ask, Key::AskHelp),
    }
}

impl Desktop {
    pub(super) fn picker_height(&self, w: &Window) -> Pixels {
        let height = (w.viewport_size().height * 0.4).min(px(368.));
        if self.active_session().is_some_and(|c| c.composer.expanded) {
            return height;
        }
        // Leave room for the gap above the composer and the window edge.
        self.session_layout
            .composer_top
            .get()
            .map_or(height, |top| height.min((top - px(16.)).max(px(0.))))
    }

    pub(super) fn modes(&self, w: &Window, c: &Session, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let session = self.active;
        let mut rows = column()
            .gap_1()
            .p_2()
            .bg(rgb(t.page))
            .rounded(px(ui::PANEL_RADIUS))
            .border_1()
            .border_color(rgb(t.line));
        for (i, mode) in c.frame.modes.iter().copied().enumerate() {
            let (name, icon, help) = mode_info(mode);
            let current = c.frame.levels.mode == mode;
            let selected = c.mode_cursor == Some(i);
            rows = rows.child(
                bar()
                    .id(("mode", i))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .aria_description(self.t(help))
                    .aria_selected(current)
                    .rounded(px(ui::RADIUS))
                    .px_3()
                    .py_2()
                    .gap_3()
                    .cursor_pointer()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .when(current, |b| b.bg(rgb(t.selected)))
                    .when(selected, |b| b.border_color(rgb(t.accent)))
                    .when(!current, |b| b.hover(move |b| b.bg(rgb(t.hover))))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(34.))
                            .rounded(px(ui::RADIUS))
                            .bg(rgb(if current { t.primary } else { t.surface }))
                            .child(icon.draw(19.).text_color(rgb(if current {
                                t.page
                            } else {
                                t.muted
                            }))),
                    )
                    .child(
                        column()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(t.marquee(name)),
                            )
                            .child(
                                t.muted(self.t(help))
                                    .text_size(px(ui::LABEL))
                                    .line_height(px(18.)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(16.))
                            .text_color(rgb(t.accent))
                            .when(current, |b| {
                                b.child(Icon::Check.draw(16.).text_color(rgb(t.accent)))
                            }),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.active != session {
                            return;
                        }
                        let Some(i) = session else { return };
                        s.sessions.get_mut(&i).unwrap().select_mode(mode);
                        s.refocus = true;
                        cx.notify();
                    })),
            );
        }
        rows.id("mode-list")
            .w_full()
            .max_h(self.picker_height(w))
            .overflow_y_scroll()
            .track_scroll(&c.mode_scroll)
            .shadow_sm()
            .occlude()
    }

    fn mention_list(&self, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let id = self.active.unwrap();
        let m = &c.composer.mentions;
        let mut menu = column()
            .text_color(rgb(t.ink))
            .p_1()
            .bg(rgb(t.page))
            .border_1()
            .border_color(rgb(t.line))
            .rounded(px(ui::RADIUS))
            .shadow_sm();
        if m.matches.is_empty() {
            return menu.child(
                t.muted(self.t(if m.loading {
                    Key::FindingFiles
                } else {
                    Key::NoFiles
                }))
                .px_2()
                .py_1(),
            );
        }
        for (i, path) in m.matches.iter().enumerate() {
            let chosen = path.clone();
            let icon = if path.ends_with('/') {
                Icon::Folder
            } else {
                Icon::Files
            };
            menu = menu.child(
                t.choice_row(t.nav(("mention", i), icon, path.clone()), m.selected == i)
                    .flex_shrink_0()
                    .on_click(cx.listener(move |s, _, w, cx| s.fill_mention(id, &chosen, w, cx))),
            );
        }
        menu.child(t.muted(self.t(Key::MentionKeys)).px_2().py_1())
    }

    fn plugin_review(
        &self,
        footer: Div,
        c: &Session,
        review: &oven_app::PluginReview,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let mut buttons = bar().gap_2().child(self.action(
            "plugins-close",
            self.t(Key::Dismiss),
            false,
            cx,
            |session, _| {
                session.slash("plugins", "close".into());
            },
        ));
        if let Some(action) = review.action.clone() {
            let label = if action.starts_with("enable ") {
                self.t(Key::EnablePlugin)
            } else {
                self.t(Key::DisablePlugin)
            };
            buttons = buttons.child(self.action(
                "plugins-confirm",
                label,
                true,
                cx,
                move |session, _| {
                    session.slash("plugins", action.clone());
                },
            ));
        }
        let mut panel = column()
            .id("plugin-inspector")
            .debug_selector(|| "plugin-inspector".into())
            .max_h(px(240.))
            .overflow_y_scroll()
            .gap_1()
            .p_2()
            .bg(rgb(t.page));
        if !review.display_only && review.action.is_none() {
            for (i, plugin) in c.frame.plugins.iter().enumerate() {
                let id = plugin.id.clone();
                panel = panel.child(self.action(
                    ("plugin-inspect", i),
                    format!("{} {id}", self.t(Key::InspectPlugin)),
                    false,
                    cx,
                    move |session, _| {
                        session.slash("plugins", format!("inspect {id}"));
                    },
                ));
            }
        }
        footer
            .child(panel.child(div().text_sm().child(review.text.clone())))
            .child(buttons)
    }

    fn composer_footer(&self, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let pending = c.pending();
        c.reading.glass.latest.set(None);
        let mut footer = column().pb_3().pt_2().gap_2().flex_shrink_0();
        if c.read_only() {
            footer = footer.child(
                bar()
                    .debug_selector(|| "read-only-session".into())
                    .child(
                        t.muted(self.t(Key::ReadOnlySession))
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.accent)),
                    )
                    .child(t.muted(self.t(Key::ReadOnlyDraftHint)).flex_1().min_w_0()),
            );
        }
        if (c.composer.edit.is_some() && pending.is_none())
            || matches!(c.background_panel(), Panel::Files | Panel::Trace)
        {
            return footer;
        }
        if !c.frame.plugin_status.is_empty() {
            footer = footer.child(
                div()
                    .text_sm()
                    .truncate()
                    .child(t.marquee(oven_app::workflow_label(&c.frame.plugin_status))),
            );
        }
        if !self.in_settings()
            && pending.is_none()
            && c.composer.draft.read(cx).items.is_empty()
            && let Some(review) = &c.frame.plugin_review
        {
            footer = self.plugin_review(footer, c, review, cx);
        }
        let commands = c.command_suggestions(self.lang, cx);
        let has_commands = !commands.is_empty();
        if has_commands {
            let id = self.active.unwrap();
            for (i, (name, hint)) in commands.into_iter().enumerate() {
                let chosen = name.to_owned();
                let selected = c.composer.command_cursor == Some(i);
                footer = footer.child(
                    t.button(("plugin-command", i), format!("/{name}"), false)
                        .debug_selector(move || format!("command-{i}"))
                        .justify_start()
                        .aria_selected(selected)
                        .when(selected, |b| b.bg(rgb(t.selected)))
                        .child(
                            t.muted_marquee(hint.to_owned())
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .on_click(
                            cx.listener(move |s, _, w, cx| s.fill_command(id, &chosen, w, cx)),
                        ),
                );
            }
            footer = footer.child(t.muted(self.t(Key::CommandKeys)));
        }
        if !c.composer.expanded
            && self.session_layout.editor.fraction() == 0.
            && !c.list.is_following_tail()
            && c.list.item_count() > 0
            && pending.is_none()
            && !c.model_menu
            && c.mode_cursor.is_none()
            && !c.composer.mentions.open()
            && !has_commands
        {
            let label = self.t(Key::Latest);
            let glass = c.reading.glass.clone();
            // Reserve the mask before the transcript cache key is computed.
            glass.latest.set(Some(Bounds::default()));
            let surface = div()
                .relative()
                .rounded_full()
                .shadow_md()
                .on_children_prepainted(move |children, _, _| {
                    glass.latest.set(children.first().copied());
                });
            let button = t
                .control("latest")
                .aria_label(label)
                .debug_selector(|| "jump-latest".into())
                .rounded_full()
                .gap_2()
                .px_3()
                .occlude()
                .border_1()
                .border_color(rgb(t.line))
                .bg(self.control_tint())
                .child(Icon::Down.draw(15.))
                .child(label);
            footer =
                footer.relative().child(
                    bar()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(relative(1.))
                        .mb_2()
                        .justify_center()
                        .child(surface.child(self.bind_action(button, cx, |c, _| {
                            c.list.set_follow_mode(FollowMode::Tail)
                        }))),
                );
        }
        if pending.is_none() && c.frame.queued_inputs.iter().any(|q| q.deferred) {
            footer = footer.child(self.queued_messages(c, cx));
        }
        footer
    }

    fn queued_messages(&self, c: &Session, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let id = self.active.unwrap();
        let mut queue = column()
            .id(("queue", c.composer.draft.entity_id()))
            .max_h(px(104.))
            .overflow_y_scroll();
        for (i, input) in c
            .frame
            .queued_inputs
            .iter()
            .filter(|q| q.deferred)
            .enumerate()
        {
            let input_id = input.id;
            let row = bar().flex_shrink_0().gap_2().child(t.muted(format!(
                "{} {}",
                self.t(Key::Queued),
                i + 1
            )));
            queue = queue.child(
                row.child(
                    div()
                        .id(("queued-label", i))
                        .debug_selector(move || format!("queued-label-{i}"))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(t.marquee(input.label.clone())),
                )
                .child(
                    t.icon_button(("unqueue", i), self.t(Key::Unqueue), Icon::Close.draw(15.))
                        .debug_selector(move || format!("unqueue-{i}"))
                        .px_2()
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(session) = s.sessions.get_mut(&id) {
                                session.command(oven_app::Command::Withdraw { id: input_id });
                                cx.notify();
                            }
                        })),
                ),
            );
        }
        queue
    }

    fn send_draft(session: &mut Session, cx: &mut App) {
        if session.pending().is_some() {
            return;
        }
        if matches!(session.panel(), Panel::Files | Panel::Trace) {
            session.switch_panel(Panel::Session);
        }
        if session.panel() == Panel::Session {
            session.send(cx);
        }
    }

    fn composer_action(&self, c: &Session, stop: bool, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let session = self.active;
        if !c.read_only() && !stop && c.draft_needs_setup(cx) {
            return self
                .action("send", self.t(Key::Providers), true, cx, Self::send_draft)
                .debug_selector(|| "choose-provider".into());
        }
        let enabled = !c.read_only() && (stop || c.can_submit_message(cx));
        let (id, label, hint, icon) = if c.read_only() {
            ("send", Key::Send, Key::ReadOnlySession, Icon::Send)
        } else if stop {
            ("cancel", Key::Stop, Key::Stop, Icon::Stop)
        } else {
            ("send", Key::Send, Key::Keys, Icon::Send)
        };
        let (background, hover) = if stop {
            (t.primary, t.pressed)
        } else if enabled {
            (t.send, t.send_hover)
        } else {
            (t.selected, t.selected)
        };
        let button = t
            .base_control(id, hover)
            .debug_selector(move || id.into())
            .size(px(ACTION_SIZE))
            .flex_shrink_0()
            .rounded_full()
            .aria_label(self.t(label))
            .tooltip(ui::hint(
                t,
                if hint == Key::Keys && c.pending().is_none() {
                    self.editor_keys(c.composer.expanded, cx)
                } else {
                    self.t(hint).to_owned()
                },
            ))
            .bg(rgb(background))
            .child(
                icon.draw(18.)
                    .text_color(rgb(if enabled { t.page } else { t.muted })),
            );
        if !enabled {
            return button.cursor_default();
        }
        button.on_click(cx.listener(move |s, _, _, cx| {
            let Some(i) = session.filter(|&id| s.active == Some(id)) else {
                return;
            };
            s.session_action(i, cx, |session, cx| {
                if stop {
                    session.cancel();
                } else {
                    Self::send_draft(session, cx);
                }
            });
            cx.notify();
        }))
    }
    fn editor_keys(&self, expanded: bool, cx: &App) -> String {
        let map = bindings::current(cx);
        let (send, newline) = if expanded {
            (Shortcut::ExpandedSend, Shortcut::ExpandedBreak)
        } else {
            (Shortcut::CompactSend, Shortcut::CompactBreak)
        };
        [(send, Key::Send), (newline, Key::ShortcutNewline)]
            .into_iter()
            .filter_map(|(id, label)| {
                map.keys(id)
                    .first()
                    .map(|k| format!("{} {}", k.label(), self.t(label)))
            })
            .collect::<Vec<_>>()
            .join("   ·   ")
    }

    fn editor_toolbar(&self, c: &Session, cx: &App) -> Div {
        let t = self.theme;
        let field = c.composer.input();
        field
            .read(cx)
            .format_bar(field, t, self.lang, cx)
            .child(Field::source_toggle(field, t, self.lang, cx))
            .pr(px(ACTION_SIZE))
            .w_full()
            .pb_2()
            .border_b_1()
            .border_color(rgb(t.line))
            .when(c.showing_draft(), |bar| {
                bar.child(div().flex_1()).child(
                    t.muted_marquee(self.editor_keys(true, cx))
                        .min_w_0()
                        .truncate()
                        .pr_1(),
                )
            })
    }

    fn expand_button(&self, c: &Session, cx: &Context<Self>) -> Stateful<Div> {
        let expanded = c.composer.expanded;
        let session = self.active;
        let (label, icon) = if expanded {
            (Key::CollapseComposer, Icon::Restore)
        } else {
            (Key::ExpandComposer, Icon::Maximize)
        };
        self.theme
            .icon_button(
                "expand-composer",
                self.t(label),
                icon.draw(16.).text_color(rgb(self.theme.muted)),
            )
            .debug_selector(|| "expand-composer".into())
            .aria_expanded(expanded)
            .size(px(ACTION_SIZE))
            .rounded_full()
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.active == session
                    && let Some(session) = s.active_session_mut()
                {
                    session.switch_panel(Panel::Session);
                    session.composer.expanded = !expanded;
                    s.refocus = true;
                    cx.notify();
                }
            }))
    }

    pub(super) fn composer_controls(&self, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let session = self.active;
        let levels = &c.frame.levels;
        let phase = &levels.phase;
        let pending = c.pending();
        let (mode, _, help) = mode_info(c.frame.levels.mode);
        let open = c.mode_cursor.is_some();
        let mut controls = bar().w_full().gap_1();
        if pending.is_none() {
            controls = controls.child(
                t.attachment_button(self.lang)
                    .on_click(cx.listener(|s, _, _, cx| s.choose_attachments(cx))),
            );
        }
        if pending.is_none() {
            controls = controls
                .child(HoverMenu {
                    open,
                    theme: t,
                    button: bar()
                        .id("mode")
                        .h(px(ui::CONTROL))
                        .text_size(px(ui::LABEL))
                        .debug_selector(|| "mode".into())
                        .aria_label(mode.clone())
                        .tooltip(ui::hint(t, format!("{mode} · {}", self.t(help))))
                        .aria_expanded(open)
                        .max_w(px(124.))
                        .px_2()
                        .gap_1()
                        .text_color(rgb(t.muted))
                        .child(div().min_w_0().truncate().child(t.marquee(mode)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, _, _, cx| {
                                if open || s.active != session {
                                    return;
                                }
                                let Some(i) = session else { return };
                                let c = s.sessions.get_mut(&i).unwrap();
                                if c.read_only() {
                                    return;
                                }
                                if matches!(c.panel(), Panel::Files | Panel::Trace) {
                                    c.switch_panel(Panel::Session);
                                }
                                c.mode_scroll = ScrollHandle::new();
                                c.mode_cursor =
                                    c.frame.modes.iter().position(|m| m == &c.frame.levels.mode);
                                if let Some(index) = c.mode_cursor {
                                    c.mode_scroll.scroll_to_item(index);
                                }
                                s.refocus = true;
                                cx.notify()
                            }),
                        ),
                })
                .child(self.model_trigger(c, cx));
        }
        controls = controls.child(div().flex_1());

        if let Some(request) = pending.filter(|p| p.free).map(|p| p.id) {
            controls = controls.child(
                self.action("answer", self.t(Key::Answer), true, cx, move |c, cx| {
                    if c.panel() == Panel::Session && c.pending().is_some_and(|p| p.id == request) {
                        c.send(cx)
                    }
                })
                .child(Icon::Send.draw(16.).text_color(rgb(t.page))),
            );
        }
        if phase.is_idle() || phase.is_active() {
            let stop = !c.read_only()
                && phase.is_active()
                && (pending.is_some() || !c.can_submit_message(cx) || c.draft_needs_setup(cx));
            controls = controls.child(self.composer_action(c, stop, cx));
        }
        controls
    }
    fn mention_popup(&self, w: &Window, c: &Session, cx: &Context<Self>) -> Div {
        div()
            .absolute()
            .bottom(Self::popup_bottom(c))
            .left_0()
            .right_0()
            .mb_2()
            .child(ui::reveal(
                self.mention_list(c, cx)
                    .id("mention-list")
                    .debug_selector(|| "mention-list".into())
                    .occlude()
                    .max_h(self.picker_height(w))
                    .overflow_y_scroll()
                    .track_scroll(&c.composer.mentions.scroll),
                "mentions-enter",
            ))
    }

    fn popup_bottom(c: &Session) -> Length {
        if c.composer.expanded {
            px(ui::CONTROL + 8.).into()
        } else {
            relative(1.).into()
        }
    }

    fn edit_controls(&self, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let session = self.active;
        let enabled = self.can_confirm_edit(c, cx);
        let confirm = t
            .button("confirm-message-edit", self.t(Key::ConfirmEdit), true)
            .debug_selector(|| "confirm-message-edit".into())
            .flex_shrink_0();
        let confirm = if enabled {
            confirm.on_click(cx.listener(move |s, _, _, cx| {
                if s.active == session {
                    s.confirm_message_edit(cx);
                }
            }))
        } else {
            confirm.opacity(0.5).cursor_default()
        };
        bar()
            .w_full()
            .gap_2()
            .child(t.muted(self.t(Key::EditHint)).flex_1().min_w_0())
            .child(
                t.button("back-message-edit", self.t(Key::GoBack), false)
                    .debug_selector(|| "back-message-edit".into())
                    .flex_shrink_0()
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.active == session {
                            s.cancel_message_edit(cx);
                        }
                    })),
            )
            .child(confirm)
    }

    fn composer_column(
        &self,
        footer: Div,
        c: &Session,
        input: &Entity<Field>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let progress = self.session_layout.editor.fraction();
        let base = self.session_layout.footer_base.clone();
        let field = input.clone();
        let toolbar = c.pending().is_none();
        let footer = footer.child(self.regions.usage.element(
            self,
            w,
            cx,
            div().h(px(USAGE_HEIGHT)).flex_shrink_0(),
        ));
        let compact = base.get() + input.read(cx).compact_height();
        let growth = (expanded_height(w) - compact) * progress;
        let footer = if progress > 0. {
            // Keep the usage row and controls anchored. The text may have
            // wrapped differently since opening, especially after a resize.
            footer.h(compact + growth)
        } else {
            footer
        };
        let workspace = c.background_panel() == Panel::Session && c.show_empty_session();
        let content = column()
            .w_full()
            .max_w(px(ui::CONTENT))
            .when(workspace && progress < 1., |b| {
                let picker = self.regions.workspace.element(
                    self,
                    w,
                    cx,
                    div().h(px(ui::CONTROL)).flex_shrink_0(),
                );
                b.child(
                    column()
                        .h(px(ui::CONTROL) * (1. - progress))
                        .opacity(1. - progress)
                        .overflow_hidden()
                        .child(picker),
                )
            })
            .child(footer)
            .on_children_prepainted(move |children, _, cx| {
                // Sample only settled layouts so pixel rounding cannot feed
                // back into the spring during an interrupted transition.
                if (progress == 0. || (progress == 1. && toolbar))
                    && let Some(footer) = children.last()
                {
                    let field_height = field.read(cx).bounds().size.height;
                    base.set(footer.size.height - field_height - px(TOOLBAR_HEIGHT) * progress);
                }
            });
        column()
            .flex_shrink_0()
            .px_6()
            .when(!workspace && c.background_panel() == Panel::Session, |b| {
                b.mt(-px(OVERLAP) - growth)
            })
            .items_center()
            .child(content)
    }

    pub(super) fn composer(&self, w: &Window, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let pending = c.pending();
        let footer = self.composer_footer(c, cx);
        let progress = self.session_layout.editor.fraction();
        let expanded = progress > 0.;
        let session = self.active.unwrap();
        let editing = c.composer.edit.is_some() && pending.is_none();
        let controls = if editing {
            self.edit_controls(c, cx).into_any_element()
        } else if expanded || c.composer.expanded || c.model_menu || pending.is_some() {
            self.composer_controls(c, cx).into_any_element()
        } else {
            self.regions
                .controls
                .element(self, w, cx, div().h(px(ui::CONTROL)).flex_shrink_0())
        };
        let input = c.composer_field();
        let focused = pending.is_none_or(|p| p.free) && input.read(cx).focus.is_focused(w);
        let top = self.session_layout.composer_top.clone();
        let has_popup = c.model_menu || c.mode_cursor.is_some() || c.composer.mentions.open();
        let footer = footer
            .on_children_prepainted(move |children, w, _| {
                // The composer sits immediately before the usage bar. Its position
                // changes with wrapping, attachments, and window resizing.
                if !expanded
                    && let [.., card, _] = children.as_slice()
                    && top.replace(Some(card.top())) != Some(card.top())
                    && has_popup
                {
                    w.request_animation_frame();
                }
            })
            .child(
                t.composer_card(focused)
                    .relative()
                    .occlude()
                    .when(expanded, |card| card.flex_1())
                    .when_some(pending, |card, p| card.child(self.request(c, p, w, cx)))
                    .id("attachment-drop")
                    .debug_selector(|| "composer".into())
                    .when(c.showing_draft(), |card| {
                        card.on_drop(cx.listener(Self::drop_attachments))
                            .when(c.composer.draft.read(cx).importing(), |card| {
                                card.child(self.t(Key::Importing))
                            })
                    })
                    .when(pending.is_none_or(|p| p.free), |card| {
                        // Keep the card's horizontal padding inside the draft hitbox.
                        let field = div()
                            .when(pending.is_none(), |f| f.mx(rems(-0.75)))
                            .when(pending.is_some(), |f| f.px_1())
                            .when(!expanded && pending.is_none(), |f| f.pr(px(ACTION_SIZE)))
                            .when(expanded, |f| f.flex_1().min_h_0())
                            // On short windows let the question scroll before
                            // the expanded answer drops below two lines.
                            .when(expanded && pending.is_some(), |f| {
                                f.min_h(px(44.) * progress)
                            });
                        #[cfg(test)]
                        let field = scenarios::observation::track_draft(field, cx);
                        let field = field
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|s, _, _, cx| {
                                    let Some(i) = s.active else {
                                        return;
                                    };
                                    if matches!(s.sessions[&i].panel(), Panel::Files | Panel::Trace)
                                    {
                                        s.open_panel(Panel::Session, cx);
                                    }
                                }),
                            )
                            .child(Field::composer_input(
                                input,
                                (!expanded
                                    && pending.is_none()
                                    && c.background_panel() == Panel::Session)
                                    .then(|| self.session_width(w)),
                                c.composer.expanded,
                                progress,
                                w,
                                cx,
                            ));
                        if expanded && pending.is_none() {
                            let toolbar = column()
                                .flex_shrink_0()
                                .overflow_hidden()
                                .h(px(TOOLBAR_HEIGHT) * progress)
                                .opacity(progress)
                                .child(self.editor_toolbar(c, cx));
                            return card.child(column().flex_1().child(toolbar).child(field));
                        }
                        if !cx.reduce_motion() && c.showing_restored_draft(cx) {
                            card.child(ui::reveal(field, "restore-draft"))
                        } else {
                            card.child(field)
                        }
                    })
                    .child(controls)
                    .when(pending.is_none_or(|p| p.free), |card| {
                        card.child(
                            self.expand_button(c, cx)
                                .absolute()
                                .right_3()
                                .top_2()
                                .occlude(),
                        )
                    })
                    .when(
                        c.showing_draft()
                            && c.mode_cursor.is_none()
                            && !c.model_menu
                            && c.composer.mentions.open(),
                        |card| card.child(self.mention_popup(w, c, cx)),
                    )
                    .when(c.model_menu || c.mode_cursor.is_some(), |card| {
                        let popup = div()
                            .text_color(rgb(t.ink))
                            .absolute()
                            .bottom(Self::popup_bottom(c))
                            .left_0()
                            .right_0()
                            .mb_2()
                            .on_mouse_down_out(cx.listener(move |s, _, _, cx| {
                                if s.active == Some(session) {
                                    s.sessions.get_mut(&session).unwrap().close_pickers();
                                    s.refocus = true;
                                    cx.notify();
                                }
                            }));
                        if c.model_menu {
                            card.child(
                                popup
                                    .max_w(px(552.))
                                    .child(ui::reveal(self.model_menu(w, c, cx), "model-enter")),
                            )
                        } else {
                            let menu = self.regions.modes.menu(self, w, cx, &c.mode_scroll);
                            card.child(popup.child(menu).child(ui::fade_overlay(
                                "mode-enter",
                                t.page,
                                ui::PANEL_RADIUS,
                            )))
                        }
                    }),
            );
        self.composer_column(footer, c, input, w, cx)
    }
}
