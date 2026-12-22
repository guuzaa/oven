mod model_menu;
mod model_picker;
mod request;
mod usage;

use super::*;
use crate::desktop::chat::attachments::FileAttachment;

const USAGE_HEIGHT: f32 = 21.;
const MAX_EDITOR_HEIGHT: f32 = 640.;

fn expanded_height(w: &Window) -> Pixels {
    let height = w.viewport_size().height;
    #[cfg(windows)]
    let height = height - px(app_menu::TITLE_HEIGHT);
    (height * 0.75).min(px(MAX_EDITOR_HEIGHT))
}

fn expanded_editor(footer: Div, w: &Window) -> Div {
    column()
        .relative()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .px_6()
        .when(cfg!(target_os = "macos") && !w.is_fullscreen(), |page| {
            page.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(ui::HEADER))
                    .on_mouse_down(MouseButton::Left, ui::drag_titlebar),
            )
        })
        .child(
            footer
                .w_full()
                .max_w(px(ui::CONTENT))
                .h(expanded_height(w))
                .py_0(),
        )
}

fn file_tile(
    t: Theme,
    i: usize,
    file: &FileAttachment,
    root: &std::path::Path,
    lang: Locale,
) -> Stateful<Div> {
    let path = file.path.clone();
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let size = match file.bytes {
        0..1024 => format!("{} B", file.bytes),
        1024..1_048_576 => format!("{:.1} KiB", file.bytes as f64 / 1024.),
        _ => format!("{:.1} MiB", file.bytes as f64 / 1_048_576.),
    };
    let reference = file.reference(root);
    let label = lang.get(if reference.is_absolute() {
        Key::ExternalReference
    } else {
        Key::FileReference
    });
    let detail = format!("{label} · {size}");
    t.control(("attachment-file", i))
        .debug_selector(move || format!("attachment-file-{i}"))
        .aria_label(format!("{name} · {detail}"))
        .tooltip(ui::hint(t, format!("{label}\n{}", reference.display())))
        .h(px(64.))
        .max_w(px(204.))
        .px_3()
        .child(Icon::Files.draw(22.).text_color(rgb(t.muted)))
        .child(
            column()
                .gap_1()
                .child(div().truncate().text_color(rgb(t.ink)).child(name))
                .child(t.muted(detail).truncate()),
        )
        .on_click(move |_, _, cx| cx.open_with_system(&path))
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
        if self.active_chat().is_some_and(|c| c.composer.expanded) {
            return height;
        }
        // Leave room for the gap above the composer and the window edge.
        self.chat_layout
            .composer_top
            .get()
            .map_or(height, |top| height.min((top - px(16.)).max(px(0.))))
    }

    pub(super) fn modes(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Stateful<Div> {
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
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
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
                        s.chats.get_mut(&i).unwrap().select_mode(mode);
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

    fn mention_list(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let id = self.active.unwrap();
        let m = &c.composer.mentions;
        let mut menu = column()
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

    fn attachment_strip(&self, c: &Chat, cx: &Context<Self>) -> Stateful<Div> {
        let id = self.active.unwrap();
        let t = self.theme;
        let attachments = &c.composer.attachments;
        let images = attachments
            .images
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, image)| {
                let tile = images::image_thumbnail(
                    ("preview", i),
                    images::Thumbnail::Draft,
                    image,
                    size(px(64.), px(64.)),
                    self.lang,
                    id,
                    cx.weak_entity(),
                )
                .debug_selector(move || format!("preview-image-{i}"));
                (i, true, tile)
            });
        let files = attachments
            .files
            .iter()
            .enumerate()
            .map(|(i, file)| (i, false, file_tile(t, i, file, &c.root, self.lang)));
        bar()
            .id(("attachments", c.composer.draft.entity_id()))
            .w_full()
            .overflow_x_scroll()
            .gap_3()
            .py_2()
            .pr_2()
            .children(images.chain(files).map(|(i, image, tile)| {
                let key = if image { "remove-image" } else { "remove-file" };
                let remove = t
                    .icon_button(
                        (key, i),
                        self.t(Key::RemoveAttachment),
                        Icon::Close.draw(14.).text_color(rgb(t.ink)),
                    )
                    .debug_selector(move || format!("{key}-{i}"))
                    .absolute()
                    .top(px(-6.))
                    .right(px(-6.))
                    .size(px(24.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.page))
                    .occlude()
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let Some(chat) = s.chats.get_mut(&id) else {
                            return;
                        };
                        let attachments = &mut chat.composer.attachments;
                        if image && i < attachments.images.len() {
                            attachments.images.remove(i);
                        } else if !image && i < attachments.files.len() {
                            attachments.files.remove(i);
                        }
                        cx.notify();
                    }));
                div()
                    .relative()
                    .flex_shrink_0()
                    .child(
                        tile.bg(rgb(t.page))
                            .border_1()
                            .border_color(rgb(t.line))
                            .rounded(px(ui::RADIUS))
                            .overflow_hidden(),
                    )
                    .child(remove)
            }))
    }

    fn plugin_review(
        &self,
        footer: Div,
        c: &Chat,
        review: &oven_app::PluginReview,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let mut buttons = bar().gap_2().child(self.action(
            "plugins-close",
            self.t(Key::Dismiss),
            false,
            cx,
            |chat, _| {
                chat.slash("plugins", "close".into());
            },
        ));
        if let Some(action) = review.action.clone() {
            let label = if action.starts_with("enable ") {
                self.t(Key::EnablePlugin)
            } else {
                self.t(Key::DisablePlugin)
            };
            buttons =
                buttons.child(
                    self.action("plugins-confirm", label, true, cx, move |chat, _| {
                        chat.slash("plugins", action.clone());
                    }),
                );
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
                    move |chat, _| {
                        chat.slash("plugins", format!("inspect {id}"));
                    },
                ));
            }
        }
        footer
            .child(panel.child(div().text_sm().child(review.text.clone())))
            .child(buttons)
    }

    fn composer_footer(&self, c: &Chat, cx: &Context<Self>) -> Div {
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
                    .child(oven_app::workflow_label(&c.frame.plugin_status)),
            );
        }
        if !self.in_settings()
            && pending.is_none()
            && c.composer.attachments.is_empty()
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
                        .child(t.muted(hint.to_owned()).flex_1().min_w_0().truncate())
                        .on_click(
                            cx.listener(move |s, _, w, cx| s.fill_command(id, &chosen, w, cx)),
                        ),
                );
            }
            footer = footer.child(t.muted(self.t(Key::CommandKeys)));
        }
        if !c.composer.expanded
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

    fn queued_messages(&self, c: &Chat, cx: &Context<Self>) -> Stateful<Div> {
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
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(input.label.clone()),
                )
                .child(
                    t.icon_button(("unqueue", i), self.t(Key::Unqueue), Icon::Close.draw(15.))
                        .debug_selector(move || format!("unqueue-{i}"))
                        .px_2()
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(chat) = s.chats.get_mut(&id) {
                                chat.command(oven_app::Command::Withdraw { id: input_id });
                                cx.notify();
                            }
                        })),
                ),
            );
        }
        queue
    }

    fn send_draft(chat: &mut Chat, cx: &mut App) {
        if chat.pending().is_some() {
            return;
        }
        if matches!(chat.panel(), Panel::Files | Panel::Trace) {
            chat.switch_panel(Panel::Chat);
        }
        if chat.panel() == Panel::Chat {
            chat.send(cx);
        }
    }

    fn composer_action(&self, c: &Chat, stop: bool, cx: &Context<Self>) -> Stateful<Div> {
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
            .size(px(32.))
            .flex_shrink_0()
            .rounded_full()
            .aria_label(self.t(label))
            .tooltip(ui::hint(t, self.t(hint)))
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
            s.chat_action(i, cx, |chat, cx| {
                if stop {
                    chat.cancel();
                } else {
                    Self::send_draft(chat, cx);
                }
            });
            cx.notify();
        }))
    }
    fn expand_button(&self, c: &Chat, cx: &Context<Self>) -> Stateful<Div> {
        let expanded = c.composer.expanded;
        let session = self.active;
        let (label, icon) = if expanded {
            (Key::CollapseComposer, Icon::Restore)
        } else {
            (Key::ExpandComposer, Icon::Maximize)
        };
        self.theme
            .panel_toggle("expand-composer", self.t(label), icon, expanded)
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.active == session
                    && let Some(chat) = s.active_chat_mut()
                {
                    chat.switch_panel(Panel::Chat);
                    chat.composer.expanded = !expanded;
                    s.refocus = true;
                    cx.notify();
                }
            }))
    }

    pub(super) fn composer_controls(&self, c: &Chat, cx: &Context<Self>) -> Div {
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
                .child(
                    t.control("mode")
                        .debug_selector(|| "mode".into())
                        .aria_label(mode.clone())
                        .tooltip(ui::hint(t, format!("{mode} · {}", self.t(help))))
                        .aria_expanded(open)
                        .max_w(px(124.))
                        .px_2()
                        .gap_1()
                        .text_color(rgb(t.muted))
                        .when(open, |b| b.bg(rgb(t.selected)))
                        .child(div().min_w_0().truncate().child(mode))
                        .child(if open { Icon::Up } else { Icon::Down }.draw(13.))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, _, _, cx| {
                                if open || s.active != session {
                                    return;
                                }
                                let Some(i) = session else { return };
                                let c = s.chats.get_mut(&i).unwrap();
                                if c.read_only() {
                                    return;
                                }
                                if matches!(c.panel(), Panel::Files | Panel::Trace) {
                                    c.switch_panel(Panel::Chat);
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
                )
                .child(self.model_trigger(c, cx));
        }
        controls = controls.child(div().flex_1());
        if pending.is_none_or(|p| p.free) {
            controls = controls.child(self.expand_button(c, cx));
        }
        if let Some(request) = pending.filter(|p| p.free).map(|p| p.id) {
            controls = controls.child(
                self.action("answer", self.t(Key::Answer), true, cx, move |c, cx| {
                    if c.panel() == Panel::Chat && c.pending().is_some_and(|p| p.id == request) {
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
    fn mention_popup(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Div {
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

    fn popup_bottom(c: &Chat) -> Length {
        if c.composer.expanded {
            px(ui::CONTROL + 8.).into()
        } else {
            relative(1.).into()
        }
    }

    fn edit_controls(&self, c: &Chat, cx: &Context<Self>) -> Div {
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
            .child(self.expand_button(c, cx))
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

    pub(super) fn composer(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let pending = c.pending();
        let footer = self.composer_footer(c, cx);
        let expanded = c.composer.expanded;
        let session = self.active.unwrap();
        let editing = c.composer.edit.is_some() && pending.is_none();
        let controls = if editing {
            self.edit_controls(c, cx).into_any_element()
        } else if expanded || c.model_menu || pending.is_some() {
            self.composer_controls(c, cx).into_any_element()
        } else {
            self.regions
                .controls
                .element(self, w, cx, div().h(px(ui::CONTROL)).flex_shrink_0())
        };
        let input = if pending.is_some() {
            &c.prompt.answer
        } else {
            c.composer.input()
        };
        let focused = pending.is_none_or(|p| p.free) && input.read(cx).focus.is_focused(w);
        let top = self.chat_layout.composer_top.clone();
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
                    .when(expanded, |card| card.flex_1())
                    .when_some(pending, |card, p| card.child(self.request(c, p, w, cx)))
                    .id("attachment-drop")
                    .debug_selector(|| "composer".into())
                    .when(c.showing_draft(), |card| {
                        card.on_drop(cx.listener(|s, paths: &ExternalPaths, _, cx| {
                            s.attach_paths(paths.paths().to_vec(), cx)
                        }))
                        .when(c.composer.importing, |card| {
                            card.child(self.t(Key::Importing))
                        })
                        .when(!c.composer.attachments.is_empty(), |card| {
                            card.child(self.attachment_strip(c, cx))
                        })
                    })
                    .when(pending.is_none_or(|p| p.free), |card| {
                        let field = div().px_1().when(expanded, |f| f.flex_1().min_h_0());
                        #[cfg(test)]
                        let field = scenarios::observation::track_draft(field, cx);
                        let field = field
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|s, _, _, cx| {
                                    let Some(i) = s.active else {
                                        return;
                                    };
                                    if matches!(s.chats[&i].panel(), Panel::Files | Panel::Trace) {
                                        s.open_panel(Panel::Chat, cx);
                                    }
                                }),
                            )
                            .child(Field::composer_input(
                                input,
                                (!expanded
                                    && pending.is_none()
                                    && c.background_panel() == Panel::Chat)
                                    .then(|| self.chat_width(w)),
                                expanded,
                                w,
                                cx,
                            ));
                        if !cx.reduce_motion() && c.showing_restored_draft(cx) {
                            card.child(ui::reveal(field, "restore-draft"))
                        } else {
                            card.child(field)
                        }
                    })
                    .child(controls)
                    .when(
                        c.showing_draft()
                            && c.mode_cursor.is_none()
                            && !c.model_menu
                            && c.composer.mentions.open(),
                        |card| card.child(self.mention_popup(w, c, cx)),
                    )
                    .when(c.model_menu || c.mode_cursor.is_some(), |card| {
                        let popup = div()
                            .absolute()
                            .bottom(Self::popup_bottom(c))
                            .left_0()
                            .right_0()
                            .mb_2()
                            .on_mouse_down_out(cx.listener(move |s, _, _, cx| {
                                if s.active == Some(session) {
                                    s.chats.get_mut(&session).unwrap().close_pickers();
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
        if expanded {
            return expanded_editor(footer, w);
        }
        let footer = footer.child(self.regions.usage.element(
            self,
            w,
            cx,
            div().h(px(USAGE_HEIGHT)).flex_shrink_0(),
        ));
        column().flex_shrink_0().px_6().items_center().child(
            column()
                .w_full()
                .max_w(px(ui::CONTENT))
                .when(
                    c.background_panel() == Panel::Chat && c.show_empty_chat(),
                    |b| {
                        b.child(self.regions.project.element(
                            self,
                            w,
                            cx,
                            div().h(px(ui::CONTROL)).flex_shrink_0(),
                        ))
                    },
                )
                .child(footer),
        )
    }
}
