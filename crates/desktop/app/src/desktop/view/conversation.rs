use super::*;

// A composer edit, blinking caret or settings change need not lay out the
// conversation again. GPUI also invalidates cached views on bounds and hover
// changes. Each chat retains only the key for its last rendered transcript.
#[derive(PartialEq)]
struct Snapshot {
    style: TranscriptContext,
    activity: u64,
    reading: u64,
    can_branch: bool,
    // While following, the top offset is an output of layout. Comparing it
    // with the previous frame forces a second layout after every append.
    offset: Option<ListOffset>,
}

impl Snapshot {
    fn new(desktop: &Desktop, c: &Chat) -> Self {
        Self {
            style: TranscriptContext {
                chat: desktop.active.unwrap(),
                panel: c.panel(),
                theme: desktop.theme,
                lang: desktop.lang,
            },
            activity: c.activity.revision,
            reading: c.reading.revision,
            can_branch: desktop.can_branch(c),
            offset: (!c.list.is_following_tail()).then(|| c.list.logical_scroll_top()),
        }
    }
}

pub(in crate::desktop) struct Transcript {
    owner: WeakEntity<Desktop>,
    last: Option<Snapshot>,
}

impl Transcript {
    pub(in crate::desktop) fn new(cx: &mut Context<Desktop>) -> Entity<Self> {
        let owner = cx.weak_entity();
        cx.new(|_| Self { owner, last: None })
    }

    pub(in crate::desktop) fn refresh_from(
        &mut self,
        first_changed: usize,
        list: &ListState,
        cx: &mut Context<Self>,
    ) {
        let Some(last) = &self.last else { return };
        // Earlier pages of a live reply can be replayed just like history.
        // Only trust contiguous measurements from the last rendered offset.
        if !list.is_following_tail()
            && let Some(offset) = last.offset
            && offset == list.logical_scroll_top()
        {
            let bottom = list.viewport_bounds().bottom();
            for i in offset.item_ix..first_changed {
                let Some(bounds) = list.bounds_for_item(i) else {
                    break;
                };
                if bounds.bottom() >= bottom {
                    return;
                }
            }
        }

        // Invalidate before layout so the new frame also populates the
        // cache. An uncached draw would require a second draw to fill it.
        self.last = None;
        cx.notify();
    }
}

impl Render for Transcript {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.owner.clone();
        let owner = view.upgrade().unwrap();
        let desktop = owner.read(cx);
        let c = &desktop.chats[&desktop.active.unwrap()];
        let snapshot = Snapshot::new(desktop, c);
        let style = snapshot.style;
        let can_branch = snapshot.can_branch;
        self.last = Some(snapshot);
        list(c.list.clone(), move |index, _, cx| {
            let Some(entity) = view.upgrade() else {
                return div().into_any_element();
            };
            let Some(c) = entity.read(cx).chats.get(&style.chat) else {
                return div().into_any_element();
            };
            transcript_item(c, index, &view, style, can_branch)
        })
        .flex_1()
        .size_full()
    }
}

impl Desktop {
    pub(super) fn welcome(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let shortcut = if cfg!(target_os = "macos") {
            "⌘ O"
        } else {
            "Ctrl O"
        };
        column()
            .flex_1()
            .items_center()
            .justify_center()
            .px_6()
            .gap_3()
            .child(Icon::Oven.draw(36.).text_color(rgb(t.ink)))
            .child(heading(self.t(Key::ProjectRequired)).text_center())
            .child(
                t.muted(self.t(Key::ChooseHint))
                    .text_size(px(ui::LABEL))
                    .max_w(px(380.))
                    .text_center(),
            )
            .child(
                t.base_control("chat-project", t.pressed)
                    .debug_selector(|| "open-project".into())
                    .aria_label(self.t(Key::Open))
                    .aria_description(self.t(Key::ChooseHint))
                    .mt_2()
                    .h(px(38.))
                    .px_4()
                    .bg(rgb(t.primary))
                    .text_color(rgb(t.page))
                    .font_weight(FontWeight::MEDIUM)
                    .child(Icon::FolderOpen.draw(17.).text_color(rgb(t.page)))
                    .child(self.t(Key::Open))
                    .child(div().text_size(px(12.)).opacity(0.8).child(shortcut))
                    .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
            )
    }

    pub(super) fn project_picker(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let root = &self.chats[&self.active.unwrap()].root;
        let project = crate::desktop::sidebar::name(root);
        bar().w_full().px_6().child(
            t.control("chat-project")
                .aria_label(format!("{} · {project}", self.t(Key::Open)))
                .px_2()
                .max_w(relative(0.9))
                .text_size(px(14.))
                .tooltip(ui::hint(t, root.display().to_string()))
                .child(Icon::FolderOpen.draw(17.).text_color(rgb(t.muted)))
                .child(div().min_w_0().truncate().child(project))
                .child(Icon::Down.draw(14.).text_color(rgb(t.muted)))
                .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
        )
    }

    pub(super) fn empty_chat(&self, w: &Window, chat: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let intro = column()
            .debug_selector(|| "intro".into())
            .items_center()
            .gap_2()
            .pb_4()
            .child(Icon::Oven.draw(32.).text_color(rgb(t.ink)))
            .child(heading(self.t(Key::Start)).text_center())
            .child(t.muted(self.t(Key::StartHint)));
        column()
            .flex_1()
            .child(div().flex_1())
            .when(
                chat.composer.attachments.is_empty()
                    && chat.frame.plugin_review.is_none()
                    && chat.command_suggestions(self.lang, cx).is_empty(),
                |b| b.child(ui::reveal(intro, "intro")),
            )
            .child(self.regions.project.element(
                self,
                w,
                cx,
                div().h(px(ui::CONTROL)).flex_shrink_0(),
            ))
            .child(self.composer(w, chat, cx))
            .child(div().flex_1())
    }

    pub(super) fn empty_panel(&self, icon: Icon, title: Key, hint: Key) -> Div {
        let t = self.theme;
        column()
            .flex_1()
            .items_center()
            .justify_center()
            .text_center()
            .gap_2()
            .child(icon.draw(28.).text_color(rgb(t.muted)))
            .child(heading(self.t(title)))
            .child(t.muted(self.t(hint)))
    }

    pub(super) fn messages(&self, c: &Chat, cx: &Context<Self>) -> AnyElement {
        self.transcript_view(c, c.background_panel() == Panel::Files, cx)
    }

    pub(super) fn transcript_view(&self, c: &Chat, files: bool, cx: &Context<Self>) -> AnyElement {
        let t = self.theme;
        let state = if files {
            c.files.state.clone()
        } else {
            c.list.clone()
        };
        if files && state.item_count() == 0 {
            return self
                .empty_panel(Icon::Files, Key::NoChanges, Key::ChangesHint)
                .into_any_element();
        }
        if !files {
            let transcript = c.transcript.clone();
            if transcript
                .read(cx)
                .last
                .as_ref()
                .is_none_or(|last| *last == Snapshot::new(self, c))
            {
                return transcript
                    .cached(StyleRefinement {
                        flex_grow: Some(1.),
                        flex_shrink: Some(1.),
                        flex_basis: Some(relative(0.).into()),
                        ..Default::default()
                    })
                    .into_any_element();
            }
            return transcript.into_any_element();
        }
        let view = cx.weak_entity();
        let i = self.active.unwrap();
        let style = TranscriptContext {
            chat: i,
            panel: Panel::Files,
            theme: t,
            lang: self.lang,
        };
        list(state.clone(), move |index, _, cx| {
            let Some(entity) = view.upgrade() else {
                return div().into_any_element();
            };
            let Some(c) = entity.read(cx).chats.get(&i) else {
                return div().into_any_element();
            };
            c.files.render(
                index,
                &c.frame.history.files,
                &c.changes,
                view.clone(),
                style,
            )
        })
        .flex_1()
        .w_full()
        .into_any_element()
    }
}

fn transcript_item(
    c: &Chat,
    index: usize,
    view: &WeakEntity<Desktop>,
    style: TranscriptContext,
    can_branch: bool,
) -> AnyElement {
    let t = style.theme;
    let item = c.activity.item(index);
    match item {
        Item::Row(raw) | Item::Page(raw, _) => {
            let Some(row) = Activity::row(&c.frame, raw) else {
                return div().into_any_element();
            };
            if row.running && matches!(row.kind, RowKind::Thinking(_)) {
                return transcript::thinking_preview(&row.body, style);
            }
            let page = match item {
                Item::Page(_, page) => page,
                _ => activity::Page::whole(row),
            };
            let target = view.clone();
            div()
                .id(("reply-page", index))
                .w_full()
                .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                    let _ = target.update(cx, |s, cx| {
                        let Some(chat) = style.current(s) else { return };
                        chat.reading.clear_selection();
                        s.show_menu(ev.position, menu::Subject::Message(raw));
                        cx.notify();
                    });
                })
                .child(
                    c.reading
                        .row(raw, row, (index, page), view.clone(), style, can_branch),
                )
                .into_any_element()
        }
        Item::Summary {
            first,
            duration_ms,
            thoughts,
            messages,
            tools,
            failed,
            open,
        } => {
            let label = Caption::Process(thoughts, tools, messages, failed).render(style.lang);
            let toggle = view.clone();
            div()
                .px_6()
                .py_1()
                .child(
                    t.control(("process", first))
                        .justify_start()
                        .w_full()
                        .gap_1()
                        .text_size(px(ui::LABEL))
                        .text_color(rgb(t.muted))
                        .aria_label(label.clone())
                        .tooltip(ui::hint(t, label))
                        .child(if failed > 0 {
                            Icon::Close.draw(14.).text_color(rgb(t.bad))
                        } else {
                            Icon::Check.draw(14.).text_color(rgb(t.good))
                        })
                        .aria_expanded(open)
                        .child(Activity::title(duration_ms, style.lang))
                        .child(if open { Icon::Down } else { Icon::Forward }.draw(16.))
                        .on_click(move |_, _, cx| {
                            let _ = toggle.update(cx, |app, cx| {
                                let Some(chat) = style.current(app) else {
                                    return;
                                };
                                chat.activity
                                    .toggle(first, &chat.frame.history.rows, &chat.list);
                                cx.notify();
                            });
                        }),
                )
                .into_any_element()
        }
    }
}
