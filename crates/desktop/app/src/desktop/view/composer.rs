mod effort;
mod permissions;
pub(super) use effort::label as effort_label;
mod model_menu;
mod model_picker;
mod model_preview;
mod request;
mod suggestions;
mod usage;

use super::*;
mod inline;
pub(in crate::desktop) use inline::TextPreview;

const USAGE_HEIGHT: f32 = 21.;
const FOOTER_FADE_HEIGHT: f32 = 96.;
const TOOLBAR_HEIGHT: f32 = 45.;
const ACTION_SIZE: f32 = 32.;
const PICKER_WIDTH: f32 = 400.;
const MODEL_CONTROLS: &str = "model-controls";

fn ptc_hint(modes: &[AgentMode], supported: bool, windows: bool) -> Option<Key> {
    if modes.contains(&AgentMode::Ptc) {
        None
    } else if windows {
        Some(Key::PtcWindows)
    } else if supported {
        // The service does not identify which workspace rule excluded PTC.
        Some(Key::PtcSessionUnavailable)
    } else {
        Some(Key::PtcUnsupported)
    }
}

pub(in crate::desktop) fn mode_info(mode: AgentMode) -> (String, Icon, Key) {
    match mode {
        AgentMode::Ptc => ("PTC".into(), Icon::Layers, Key::PtcHelp),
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
            .composer_bounds
            .get()
            .map(|bounds| bounds.top())
            .map_or(height, |top| height.min((top - px(16.)).max(px(0.))))
    }

    pub(super) fn modes(&self, w: &Window, c: &Session, cx: &Context<Self>) -> ui::ScrollArea {
        let t = self.theme;
        let session = self.active;
        let mut rows = t.menu_surface(column());
        for (i, mode) in c.frame.modes.iter().copied().enumerate() {
            let (name, icon, help) = mode_info(mode);
            let help = match (mode, c.frame.levels.ptc_isolation) {
                (AgentMode::Ptc, Some(oven_app::PtcIsolation::System)) => Key::PtcSystemHelp,
                (AgentMode::Ptc, Some(oven_app::PtcIsolation::Process)) => Key::PtcProcessHelp,
                _ => help,
            };
            let current = c.frame.levels.mode == mode;
            let focused = c.mode_cursor == Some(i) && (!current || w.last_input_was_keyboard());
            rows = rows.child(
                t.menu_item(("mode", i), current, focused)
                    .debug_selector(move || format!("mode-option-{}", mode.label()))
                    .aria_label(name.clone())
                    .aria_description(self.t(help))
                    .h_auto()
                    .py_1()
                    .child(icon.draw(16.).text_color(rgb(t.muted)))
                    .child(
                        column()
                            .flex_1()
                            .child(div().truncate().child(t.marquee(name)))
                            .child(t.muted(self.t(help)).line_height(px(17.))),
                    )
                    .child(t.menu_check(current))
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
        // Keep the explanatory text out of the selectable modes and their indices.
        if let Some(key) = ptc_hint(&c.frame.modes, oven_app::PTC_SUPPORTED, cfg!(windows)) {
            rows = rows.child(
                t.muted(self.t(key))
                    .debug_selector(|| "ptc-unavailable".into())
                    .px_2()
                    .py_1()
                    .line_height(px(17.)),
            );
        }
        rows.debug_selector(|| "mode-menu".into())
            .id("mode-list")
            .w_full()
            .max_h(self.picker_height(w))
            .scrollable_with(&c.mode_scroll)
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
            .scrollable()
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

    fn composer_footer(&self, c: &Session, has_popup: bool, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let pending = c.pending();
        c.reading.glass.latest.set(None);
        let gap = if c.background_panel() == Panel::Session {
            TRANSCRIPT_GAP
        } else {
            8.
        };
        let mut footer = column().pb_3().pt(px(gap)).gap_2().flex_shrink_0();
        if c.access_changed {
            return footer.child(self.changed_project(self.active.unwrap(), c, cx));
        }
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
        if !has_popup && !c.composer.expanded && self.session_layout.editor.fraction() == 0. {
            footer = footer.children(self.sandbox_recovery(c, cx));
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
        if !c.composer.expanded
            && self.session_layout.editor.fraction() == 0.
            && !c.list.is_following_tail()
            && c.reading.glass.show_latest.get()
            && pending.is_none()
            && !has_popup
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
            footer = footer.child(self.queued_messages(self.active.unwrap(), c, cx));
        }
        footer
    }

    pub(super) fn changed_project(
        &self,
        id: LocalSessionId,
        c: &Session,
        cx: &Context<Self>,
    ) -> Div {
        column()
            .debug_selector(|| "project-access-changed".into())
            .flex_shrink_0()
            .child(
                self.theme
                    .muted(self.t(Key::ProjectStop))
                    .text_color(rgb(self.theme.bad))
                    .whitespace_normal(),
            )
            .when(!c.frame.queued_inputs.is_empty(), |b| {
                b.child(self.queued_messages(id, c, cx))
            })
    }

    fn queued_messages(
        &self,
        id: LocalSessionId,
        c: &Session,
        cx: &Context<Self>,
    ) -> ui::ScrollArea {
        let t = self.theme;
        let mut queue = column()
            .id(("queue", c.composer.draft.entity_id()))
            .max_h(px(104.))
            .scrollable();
        let deferred = c
            .frame
            .queued_inputs
            .iter()
            .filter(|q| q.deferred || c.access_changed);
        let total = deferred.clone().count();
        for (i, input) in deferred.enumerate() {
            let input_id = input.id;
            let row = bar().flex_shrink_0().gap_2().child(t.muted(format!(
                "{} {}/{total}",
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
                .when(!c.read_only(), |row| {
                    row.child(
                        t.icon_button(("unqueue", i), self.t(Key::Unqueue), Icon::Close.draw(15.))
                            .debug_selector(move || format!("unqueue-{i}"))
                            .px_2()
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.withdraw_queued(id, input_id, cx);
                            })),
                    )
                }),
            );
        }
        queue
    }

    fn withdraw_queued(
        &mut self,
        id: LocalSessionId,
        input_id: oven_app::InputId,
        cx: &mut Context<Self>,
    ) {
        if self.reading_id() == Some(id)
            && let Some(session) = self.sessions.get_mut(&id)
            && !session.read_only()
            && session
                .frame
                .queued_inputs
                .iter()
                .any(|q| (q.deferred || session.access_changed) && q.id == input_id)
        {
            session.command(oven_app::Command::Withdraw { id: input_id });
            cx.notify();
        }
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

    fn send_button(&self, id: &'static str, label: Key, enabled: bool) -> Stateful<Div> {
        let t = self.theme;
        let stop = label == Key::Stop;
        let icon = if stop { Icon::Stop } else { Icon::Send };
        let (background, hover) = if stop {
            (t.primary, t.pressed)
        } else if enabled {
            (t.send, t.send_hover)
        } else {
            (t.selected, t.selected)
        };
        t.base_control(id, hover)
            .debug_selector(move || id.into())
            .size(px(ACTION_SIZE))
            .flex_shrink_0()
            .rounded_full()
            .aria_label(self.t(label))
            .bg(rgb(background))
            .child(
                icon.draw(18.)
                    .text_color(rgb(if enabled { t.page } else { t.muted })),
            )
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
        let (id, label, hint) = if c.read_only() {
            ("send", Key::Send, Key::ReadOnlySession)
        } else if stop {
            ("cancel", Key::Stop, Key::Stop)
        } else {
            ("send", Key::Send, Key::Keys)
        };
        let button = self.send_button(id, label, enabled).tooltip(ui::hint(
            t,
            if hint == Key::Keys && c.pending().is_none() {
                self.editor_keys(c.composer.expanded, cx)
            } else {
                self.t(hint).to_owned()
            },
        ));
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

    fn picker_pill(&self, group: &'static str) -> Div {
        let background = self.theme.faint;
        bar()
            .group(group)
            .gap_0()
            .rounded_full()
            .hover(move |bar| bar.bg(rgb(background)))
    }

    pub(super) fn compact_controls(&self, w: &Window) -> bool {
        self.session_width(w) < px(620.)
    }

    pub(super) fn composer_controls(&self, w: &Window, c: &Session, cx: &Context<Self>) -> Div {
        let compact = self.compact_controls(w);
        let t = self.theme;
        let phase = &c.frame.levels.phase;
        let pending = c.pending();
        let mut controls = bar().w_full().gap_1();
        if pending.is_none() {
            controls = controls
                .child(
                    t.attachment_button(self.lang)
                        .on_click(cx.listener(|s, _, _, cx| s.choose_attachments(cx))),
                )
                .child(self.mode_and_permissions(c, compact, cx))
                .child(div().flex_1().min_w_0())
                .child(self.model_controls(c, compact, cx));
        } else {
            controls = controls.child(div().flex_1());
        }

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
    fn popup_bottom(c: &Session) -> Length {
        if c.composer.expanded {
            px(ui::CONTROL + 8.).into()
        } else {
            relative(1.).into()
        }
    }

    fn edit_controls(&self, w: &Window, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let session = self.active;
        let cancel = t
            .icon_button(
                "back-message-edit",
                self.t(Key::CancelEdit),
                Icon::Close.draw(14.).text_color(rgb(t.brand)),
            )
            .debug_selector(|| "back-message-edit".into())
            .size(px(26.))
            .rounded_full()
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.active == session {
                    s.cancel_message_edit(cx);
                }
            }));
        let status = bar()
            .debug_selector(|| "editing-message".into())
            .h(px(ACTION_SIZE))
            .rounded_full()
            .pl_3()
            .pr(px(3.))
            .gap_1()
            .bg(rgb(t.brand).opacity(0.09))
            .text_color(rgb(t.brand))
            .text_size(px(ui::LABEL))
            .child(Icon::New.draw(15.).text_color(rgb(t.brand)))
            .child(self.t(Key::EditingMessage))
            .child(cancel);
        let enabled = self.can_confirm_edit(c, cx);
        let confirm = self
            .send_button("confirm-message-edit", Key::ConfirmEdit, enabled)
            .aria_description(self.t(Key::EditHint))
            .tooltip(ui::hint(t, self.t(Key::ConfirmEdit)));
        let confirm = if enabled {
            confirm.on_click(cx.listener(move |s, _, _, cx| {
                if s.active == session {
                    s.confirm_message_edit(cx);
                }
            }))
        } else {
            confirm.cursor_default()
        };
        bar()
            .w_full()
            .h(px(ui::CONTROL))
            .gap_1()
            .child(status)
            .child(div().flex_1().min_w_0())
            .child(self.model_controls(c, self.compact_controls(w), cx))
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
        let growth = (panel_body_height(w) - compact) * progress;
        let footer = if progress > 0. {
            // Keep the usage row and controls anchored. The text may have
            // wrapped differently since opening, especially after a resize.
            footer.h(compact + growth)
        } else {
            footer
        };
        let workspace = c.background_panel() == Panel::Session && c.show_empty_session();
        let workspace_height = self.session_layout.workspace_composer_height.clone();
        let reserved = workspace_height.get().unwrap_or(compact + px(ui::CONTROL));
        let content = column()
            .w_full()
            .flex_shrink_0()
            .max_w(px(ui::READING_WIDTH))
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
                if workspace
                    && progress == 0.
                    && let [picker, footer] = children.as_slice()
                {
                    workspace_height.set(Some(footer.bottom() - picker.top()));
                }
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
            .when(workspace && progress > 0., |b| {
                // Reserve the compact footprint and let the editor grow over the intro.
                b.h(reserved).justify_end()
            })
            .when(!workspace && c.background_panel() == Panel::Session, |b| {
                // Expanding the editor overlays the session without moving the reading position.
                let page = rgb(self.theme.page);
                b.mt(-growth).relative().child(
                    // Fade the transcript behind the card so its shadow stays continuous.
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(FOOTER_FADE_HEIGHT))
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(page.opacity(0.), 0.),
                            linear_color_stop(page, 0.66),
                        )),
                )
            })
            .items_center()
            .child(content)
    }

    pub(super) fn composer(&self, w: &Window, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let session = self.active.unwrap();
        let pending = c.pending();
        let suggestions = self.suggestion_popup(w, c, cx);
        let has_popup = c.picker_open() || suggestions.is_some();
        let footer = self.composer_footer(c, has_popup, cx);
        let progress = self.session_layout.editor.fraction();
        let expanded = progress > 0.;
        let editing = c.composer.edit.is_some() && pending.is_none();
        let controls = if editing {
            self.edit_controls(w, c, cx).into_any_element()
        } else if expanded || c.composer.expanded || c.picker_open() || pending.is_some() {
            self.composer_controls(w, c, cx).into_any_element()
        } else {
            self.regions
                .controls
                .element(self, w, cx, div().h(px(ui::CONTROL)).flex_shrink_0())
        };
        let input = c.composer_field();
        let focused = pending.is_none_or(|p| p.free) && input.read(cx).focus.is_focused(w);
        let bounds = self.session_layout.composer_bounds.clone();
        let footer = footer
            .on_children_prepainted(move |children, w, _| {
                // The composer sits immediately before the usage bar. Its position
                // changes with wrapping, attachments, and window resizing.
                if let [.., card, _] = children.as_slice()
                    && bounds.replace(Some(*card)) != Some(*card)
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
                    .children(
                        self.side_source(c, session, cx)
                            .map(|row| row.pr(px(ACTION_SIZE))),
                    )
                    .when_some(pending, |card, p| card.child(self.request(c, p, w, cx)))
                    .id("attachment-drop")
                    .group("composer")
                    .debug_selector(|| "composer".into())
                    .when(c.showing_draft(), |card| {
                        card.on_drop(cx.listener(move |s, paths, w, cx| {
                            s.drop_attachments(session, paths, w, cx)
                        }))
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
                    .when(
                        c.image_model_mismatch(cx) && !c.draft_needs_setup(cx),
                        |card| {
                            card.child(
                                t.muted(self.t(Key::VisionUnavailable))
                                    .debug_selector(|| "draft-vision-warning".into())
                                    .text_color(rgb(t.bad))
                                    .flex_shrink_0(),
                            )
                        },
                    )
                    .child(controls)
                    .when(pending.is_none_or(|p| p.free), |card| {
                        card.child(
                            self.expand_button(c, cx)
                                .when(
                                    !expanded && input.read(cx).compact_height() <= px(24.),
                                    |b| b.opacity(0.).group_hover("composer", |b| b.opacity(1.)),
                                )
                                .absolute()
                                .right_3()
                                .top_2()
                                .occlude(),
                        )
                    })
                    .children(suggestions)
                    .when(c.picker_open(), |card| {
                        card.child(self.composer_picker(w, c, cx))
                    }),
            );
        self.composer_column(footer, c, input, w, cx)
    }

    fn composer_picker(&self, w: &Window, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let session = self.active.unwrap();
        let popup = div()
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
        let (popup, animation) = if let Some(menu) = &c.permission_menu {
            (
                popup
                    .w_full()
                    .max_w(px(PICKER_WIDTH))
                    .right_auto()
                    .child(self.permission_menu(w, c, menu, cx)),
                "permissions-enter",
            )
        } else if let Some(cursor) = c.effort_cursor {
            (
                popup
                    .left(self.effort_menu_left())
                    .right_auto()
                    .child(self.effort_menu(w, c, cursor, cx)),
                "effort-enter",
            )
        } else if c.model_menu {
            (
                popup
                    .w_full()
                    .max_w(self.model_menu_width())
                    .left_auto()
                    .child(self.model_menu(w, c, cx)),
                "model-enter",
            )
        } else {
            let menu = self.regions.modes.menu(self, w, cx, &c.mode_scroll);
            (
                popup
                    .w_full()
                    .max_w(px(PICKER_WIDTH))
                    .right_auto()
                    .child(menu),
                "mode-enter",
            )
        };
        popup.when(!cx.reduce_motion(), |popup| {
            popup.child(ui::fade_overlay(animation, t.page, ui::PANEL_RADIUS))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{AgentMode, Key, ptc_hint};

    #[test]
    fn ptc_hint_never_overrides_advertised_modes() {
        let modes = [AgentMode::Agent, AgentMode::Ptc];
        for (supported, windows, hint) in [
            (true, false, Key::PtcSessionUnavailable),
            (false, false, Key::PtcUnsupported),
            (false, true, Key::PtcWindows),
        ] {
            assert!(ptc_hint(&modes, supported, windows).is_none());
            assert_eq!(ptc_hint(&modes[..1], supported, windows), Some(hint));
        }
    }
}
