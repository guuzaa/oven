mod archive;
mod follow;
use super::*;
pub(in crate::desktop) use follow::ReplyFollow;
use unicode_segmentation::UnicodeSegmentation;

const SHOW_LATEST_DISTANCE: f32 = 120.;
const HIDE_LATEST_DISTANCE: f32 = 48.;

impl Session {
    pub(in crate::desktop) fn remeasure_transcript(&self) {
        // Preserve the header gap in pixels. GPUI's proportional remeasure
        // clamps negative offsets to zero.
        if self.list.logical_scroll_top().offset_in_item < px(0.) {
            self.list.remeasure_items(0..self.list.item_count());
        } else {
            self.list.remeasure();
        }
    }

    pub(in crate::desktop) fn scroll_transcript_by(&self, distance: Pixels) {
        self.pause_reply_follow();
        ui::scroll_list_by(&self.list, distance);
    }
}

// A composer edit, blinking caret or settings change need not lay out the
// session again. GPUI also invalidates cached views on bounds and hover
// changes. Each session retains only the key for its last rendered transcript.
#[derive(PartialEq)]
struct Snapshot {
    style: TranscriptContext,
    activity: u64,
    reading: u64,
    can_branch: bool,
    latest: bool,
    // While following, the top offset is an output of layout. Comparing it
    // with the previous frame forces a second layout after every append.
    offset: Option<ListOffset>,
}

impl Snapshot {
    fn new(desktop: &Desktop, c: &Session, session: LocalSessionId) -> Self {
        Self {
            style: TranscriptContext {
                session,
                panel: c.panel(),
                theme: desktop.theme,
                lang: desktop.lang,
            },
            activity: c.activity.revision,
            reading: c.reading.revision,
            can_branch: desktop.active == Some(session) && desktop.can_branch(c),
            latest: c.reading.glass.latest.get().is_some(),
            offset: (!c.list.is_following_tail() && !c.reply_follow.active(&c.list))
                .then(|| c.list.logical_scroll_top()),
        }
    }
}

pub(in crate::desktop) struct Transcript {
    pub(super) session: LocalSessionId,
    owner: WeakEntity<Desktop>,
    last: Option<Snapshot>,
}

impl Transcript {
    pub(in crate::desktop) fn new(
        session: LocalSessionId,
        cx: &mut Context<Desktop>,
    ) -> Entity<Self> {
        let owner = cx.weak_entity();
        cx.new(|_| Self {
            session,
            owner,
            last: None,
        })
    }

    fn hide_popup(&mut self, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |s, cx| {
            if let Some(session) = s.sessions.get_mut(&self.session)
                && session.reading.hide_popup()
            {
                cx.notify();
            }
        });
    }

    pub(in crate::desktop) fn refresh_from(
        &mut self,
        first_changed: usize,
        list: &ListState,
        cx: &mut Context<Self>,
    ) {
        let Some(last) = &self.last else { return };
        // Earlier slices of a live reply can be replayed just like history.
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
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let transcript = cx.weak_entity();
        let view = self.owner.clone();
        let owner = view.upgrade().unwrap();
        let desktop = owner.read(cx);
        let c = &desktop.sessions[&self.session];
        let side = desktop.active != Some(self.session);
        let snapshot = Snapshot::new(desktop, c, self.session);
        let style = snapshot.style;
        let can_branch = snapshot.can_branch;
        self.last = Some(snapshot);
        let width = if side {
            super::side_chat::width(w)
        } else {
            desktop.session_width(w)
        };
        let parent = owner.entity_id();
        let reader = cx.weak_entity();
        let state = c.list.clone();
        let glass = c.reading.glass.clone();
        let first_waiting = c.activity.response_len();
        let reply = c.reply_follow.clone();
        let scroll = reply.clone();
        let waiting = !c.frame.outbox.waiting.is_empty();
        let render_item = move |index: usize, w: &mut Window, cx: &mut App| {
            let Some(entity) = view.upgrade() else {
                return div().into_any_element();
            };
            let Some(c) = entity.read(cx).sessions.get(&style.session) else {
                return div().into_any_element();
            };
            let listener = transcript.clone();
            let archived =
                index == 0 && c.frame.levels.session.archive.is_some() && c.saved_id().is_some();
            let load = archived && !c.archive.attempted;
            let item = div()
                .w_full()
                .when(index == 0 && !side, |b| b.pt(px(ui::HEADER)))
                .when(archived, |b| b.child(archive::navigation(c, &view, style)))
                .on_scroll(move |_, _, cx| {
                    let _ = listener.update(cx, |view, cx| view.hide_popup(cx));
                })
                .child(transcript_item(
                    c, index, &view, style, can_branch, w, width,
                ))
                .into_any_element();
            if let Some(turn) = c.requested_manifest(index) {
                load_manifest(&view, style, index, turn, cx);
            }
            if load {
                archive::load_visible(&view, style, cx);
            }
            item
        };
        // Flex layout gives us the space above the composer. Paint to the panel edge,
        // reserving the covered height as scroll padding so the last message clears it.
        canvas(
            move |bounds, w, cx| {
                let panel = w.content_mask().bounds;
                let overlap = (panel.bottom() - bounds.bottom()).max(px(0.));
                let size = size(bounds.size.width, bounds.size.height + overlap);
                // Popups have no overlay header. Also discard a gap that fills
                // the viewport before GPUI captures the anchor for native scroll.
                let mut top = state.logical_scroll_top();
                if top.offset_in_item < px(0.) && (side || -top.offset_in_item >= size.height) {
                    top.offset_in_item = px(0.);
                    state.scroll_to(top);
                }
                let following = waiting && first_waiting > 0 && reply.active(&state);
                let mut measured = Vec::new();
                if following {
                    let header = if side { px(0.) } else { px(ui::HEADER) };
                    let top = follow::anchor(&state, first_waiting, bounds.size, header, |i| {
                        let space =
                            gpui::size(bounds.size.width.into(), AvailableSpace::MinContent);
                        let mut row = render_item(i, w, cx);
                        let height = row.layout_as_root(space, w, cx).height;
                        measured.push((i, row));
                        height
                    });
                    state.scroll_to(top);
                }
                // The anchor walks backward and the list lays out forward.
                // Reuse the same elements for this paint, including the live Markdown tail.
                let mut messages = list(state.clone(), move |i, w, cx| {
                    measured
                        .pop_if(|(index, _)| *index == i)
                        .map_or_else(|| render_item(i, w, cx), |(_, row)| row)
                })
                .pb(overlap)
                .size_full()
                .into_any_element();
                messages.prepaint_as_root(bounds.origin, size.into(), w, cx);
                if following {
                    reply.remember(&state);
                }
                // Measure against the visible edge above the composer. The list
                // extends behind it and may have unmeasured rows far from the end.
                let threshold = if glass.show_latest.get() {
                    HIDE_LATEST_DISTANCE
                } else {
                    SHOW_LATEST_DISTANCE
                };
                let hidden = if following {
                    follow::hidden_count(&state, first_waiting, bounds.bottom())
                } else {
                    0
                };
                let show = hidden > 0
                    || !side
                        && !state.is_following_tail()
                        && state.item_count() > 0
                        && state
                            .bounds_for_item(state.item_count() - 1)
                            .is_none_or(|last| last.bottom() - bounds.bottom() > px(threshold));
                let count_changed = glass.hidden_waiting.replace(hidden) != hidden;
                if glass.show_latest.replace(show) != show || count_changed {
                    w.on_next_frame(move |_, cx| cx.notify(parent));
                }
                let mut track = bounds;
                if !side {
                    track.origin.y += px(ui::HEADER);
                    track.size.height -= px(ui::HEADER);
                    // The transcript column is centered, but its scrollbar belongs to the panel.
                    track.size.width = panel.right() - track.left();
                    if panel.right() < w.viewport_size().width {
                        track.size.width -= px(layout::RESIZE_INSET);
                    }
                }
                let scrollbar = ui::Scrollbar::list("transcript".into(), track, &state, w);
                (messages, state, scrollbar)
            },
            move |_, (mut messages, state, scrollbar), w, cx| {
                messages.paint(w, cx);
                scrollbar.paint_list(state, w, cx, move |cx| {
                    if waiting {
                        scroll.pause();
                    }
                    let _ = reader.update(cx, |s, cx| s.hide_popup(cx));
                    cx.notify(parent);
                });
            },
        )
        .flex_1()
        .size_full()
    }
}

impl Desktop {
    pub(super) fn welcome(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let shortcut = bindings::current(cx).primary(Shortcut::Open);
        column()
            .flex_1()
            .items_center()
            .justify_center()
            .px_6()
            .gap_3()
            .child(Icon::Oven.draw(36.).text_color(rgb(t.ink)))
            .child(heading(self.t(Key::WorkspaceRequired)).text_center())
            .child(
                t.muted(self.t(Key::ChooseHint))
                    .text_size(px(ui::LABEL))
                    .max_w(px(380.))
                    .text_center(),
            )
            .child(
                t.base_control("session-workspace", t.pressed)
                    .debug_selector(|| "open-workspace".into())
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

    pub(super) fn workspace_picker(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let root = &self.active_session().unwrap().root;
        let workspace = crate::desktop::sidebar::name(root);
        bar().w_full().child(HoverMenu {
            open: false,
            theme: t,
            hover_group: None,
            button: bar()
                .id("session-workspace")
                .h(px(ui::CONTROL))
                .aria_label(format!("{} · {workspace}", self.t(Key::Open)))
                .px_2()
                .max_w(relative(0.9))
                .text_size(px(14.))
                .child(
                    div()
                        .id("workspace-path")
                        .flex_shrink_0()
                        .tooltip(ui::hint(t, oven_host::display_path(root)))
                        .child(Icon::FolderOpen.draw(17.).text_color(rgb(t.muted))),
                )
                .child(div().min_w_0().truncate().child(t.marquee(workspace)))
                .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
        })
    }

    pub(super) fn empty_session(&self, session: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let workspace = crate::desktop::sidebar::name(&session.root);
        let intro = column()
            .debug_selector(|| "intro".into())
            .w_full()
            .px_6()
            .items_center()
            .gap_6()
            .child(Icon::Oven.draw(48.).text_color(rgb(t.muted).opacity(0.46)))
            .child(
                div()
                    .w_full()
                    .text_center()
                    .text_size(px(28.))
                    .line_height(px(38.))
                    .font_weight(FontWeight::NORMAL)
                    .line_clamp(2)
                    .child(self.t(Key::Start).replace("{workspace}", &workspace)),
            )
            .when_some(
                match session.frame.levels.permissions.settings.profile {
                    oven_app::PermissionProfile::Workspace
                    | oven_app::PermissionProfile::Limited
                    | oven_app::PermissionProfile::FilesOnly => Some(format!(
                        "{} {}",
                        self.t(crate::desktop::permissions::workspace_hint(
                            &session.frame.levels
                        )),
                        self.t(Key::PermissionPrivacy)
                    )),
                    oven_app::PermissionProfile::ReadOnly => Some(format!(
                        "{} {}",
                        self.t(Key::PermissionReadHint),
                        self.t(Key::PermissionPrivacy)
                    )),
                    oven_app::PermissionProfile::FullAccess => {
                        Some(self.t(Key::PermissionFullHint).to_owned())
                    }
                    oven_app::PermissionProfile::Native => Some(
                        self.t(crate::desktop::permissions::native_hint(
                            &session.frame.levels,
                        ))
                        .to_owned(),
                    ),
                    oven_app::PermissionProfile::Legacy => None,
                },
                |panel, notice| {
                    panel.child(
                        t.muted(notice)
                            .text_size(px(ui::LABEL))
                            .max_w(px(440.))
                            .text_center(),
                    )
                },
            );
        column().flex_1().justify_center().overflow_hidden().when(
            session.composer.draft.read(cx).items.is_empty()
                && session.frame.plugin_review.is_none()
                && session.command_suggestions(self.lang, cx).is_empty(),
            |b| b.child(ui::reveal(intro, "intro")),
        )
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

    pub(super) fn messages(&self, c: &Session, cx: &Context<Self>) -> AnyElement {
        self.transcript_view(c, c.background_panel() == Panel::Files, cx)
    }

    pub(super) fn transcript_view(
        &self,
        c: &Session,
        files: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let state = if files {
            c.files.state.clone()
        } else {
            c.list.clone()
        };
        if files && state.item_count() == 0 {
            if let Some(panel) = &c.workspace_changes {
                let label = if panel.loading {
                    Key::ChangesLoading
                } else {
                    Key::MissingDetails
                };
                return column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(t.muted(self.t(label)))
                    .into_any_element();
            }
            return self
                .empty_panel(Icon::Files, Key::NoSessionChanges, Key::ChangesHint)
                .into_any_element();
        }
        if !files {
            let transcript = c.transcript.clone();
            if transcript
                .read(cx)
                .last
                .as_ref()
                .is_none_or(|last| *last == Snapshot::new(self, c, transcript.read(cx).session))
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
            session: i,
            panel: Panel::Files,
            theme: t,
            lang: self.lang,
        };
        let rows = list(state.clone(), move |index, _, cx| {
            let Some(entity) = view.upgrade() else {
                return div().into_any_element();
            };
            let Some(c) = entity.read(cx).sessions.get(&i) else {
                return div().into_any_element();
            };
            c.files
                .render(index, c.shown_files(), &c.changes, view.clone(), style)
        })
        .flex_1()
        .w_full();
        ui::list_with_scrollbar("file-changes", rows, state).into_any_element()
    }
}

fn process_title(title: String, first: usize, theme: Theme, active: bool) -> AnyElement {
    let text = div().min_w_0().truncate();
    if !active {
        return text
            .debug_selector(|| format!("process-title-{title}"))
            .child(theme.marquee(title))
            .into_any_element();
    }
    text.debug_selector(|| "process-shimmer".into())
        .with_animation(
            ("process-sweep", first),
            Animation::new(Duration::from_millis(1800))
                .repeat_synced()
                .with_max_fps(30.),
            move |el, phase| {
                let width = title.graphemes(true).count().max(1) as f32;
                let center = phase * 1.6 - 0.3;
                let spans =
                    title
                        .grapheme_indices(true)
                        .enumerate()
                        .filter_map(|(i, (start, glyph))| {
                            let distance = ((i as f32 + 0.5) / width - center).abs() / 0.3;
                            if distance >= 1. {
                                return None;
                            }
                            let strength = (1. - distance * distance).powi(2);
                            let color = rgb(theme.muted).blend(rgb(theme.ink).opacity(strength));
                            Some((
                                start..start + glyph.len(),
                                HighlightStyle {
                                    color: Some(color.into()),
                                    ..Default::default()
                                },
                            ))
                        });
                el.child(StyledText::new(title.clone()).with_highlights(spans))
            },
        )
        .into_any_element()
}

// Each virtual list item draws its own segment, anchored to its first line
// even when the tool output below that line is expanded.
fn activity_child(
    content: AnyElement,
    branch: Option<activity::Branch>,
    row: &Block,
    first_slice: bool,
    t: Theme,
) -> AnyElement {
    let Some(branch) = branch else { return content };
    let last = branch == activity::Branch::Last;
    let (inset, center) = match row.kind {
        BlockKind::Thinking(_) if row.running => (8., 20.),
        BlockKind::Thinking(_) | BlockKind::Tool(_) => (8., ui::CONTROL / 2.),
        _ => (24., 8. + (t.session_size + 10.) / 2.),
    };
    div()
        .w_full()
        .pl(px(inset))
        .when(first_slice || !last, |el| {
            el.child(
                tree_guide(
                    t,
                    false,
                    last,
                    first_slice.then(|| px(center).into()),
                    "activity-tree-end",
                )
                .left(px(31.))
                .debug_selector(|| "activity-guide".into()),
            )
        })
        .child(content)
        .into_any_element()
}

// GPUI only requests visible items and a small overdraw region. Keep the
// outline excerpt out of selection, clipboard and edit actions.
fn loading_history(c: &Session, index: usize, style: TranscriptContext) -> AnyElement {
    if let Some(viewport) = &c.viewport {
        viewport.send_replace(index);
    }
    div()
        .h(px(64.))
        .px_4()
        .text_color(rgb(style.theme.muted))
        .child(style.lang.get(Key::LoadingSession))
        .into_any_element()
}

fn status(index: usize, style: TranscriptContext, waiting: bool) -> AnyElement {
    let t = style.theme;
    let (id, label) = if waiting {
        ("waiting-for-reply", style.lang.get(Key::AwaitingReply))
    } else {
        ("compacting", style.lang.get(Key::Compacting))
    };
    transcript::activity_preview()
        .when_else(
            waiting,
            |b| b.child(hover_toggle::cycle(t.muted, 1.)),
            |b| b.child(div().size(px(6.)).rounded_full().bg(rgb(t.accent))),
        )
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Status)
        .aria_label(label)
        .text_size(px(ui::LABEL))
        .text_color(rgb(t.muted))
        .child(process_title(label.to_owned(), index, t, true))
        .into_any_element()
}

fn process_label(
    single_tool: Option<&Block>,
    failed: usize,
    duration_ms: Option<u64>,
    lang: Locale,
    label: &str,
) -> String {
    if duration_ms.is_some() || failed > 0 || single_tool.is_some_and(|row| row.failed) {
        return Activity::title(duration_ms, lang);
    }
    match single_tool {
        Some(Block {
            kind: BlockKind::Tool(name),
            tool_status: Some(status),
            ..
        }) => {
            format!(
                "{} · {}",
                lang.get(*status),
                Activity::tool_label(name, lang)
            )
        }
        Some(Block {
            kind: BlockKind::Tool(name),
            ..
        }) => Activity::tool_label(name, lang),
        _ => label.to_owned(),
    }
}

fn load_manifest(
    view: &WeakEntity<Desktop>,
    style: TranscriptContext,
    position: usize,
    turn: std::sync::Arc<crate::model::WorkspaceChanges>,
    cx: &mut gpui::App,
) {
    let target = view.clone();
    cx.defer(move |cx| {
        let _ = target.update(cx, |app, cx| {
            if style.current(app).is_some() {
                app.read_manifest(style.session, position, turn, cx);
            }
        });
    });
}

fn transcript_item(
    c: &Session,
    index: usize,
    view: &WeakEntity<Desktop>,
    style: TranscriptContext,
    can_branch: bool,
    w: &Window,
    width: Pixels,
) -> AnyElement {
    let t = style.theme;
    let item = c.activity.item(index);
    match item {
        Item::Compacting | Item::Waiting => status(index, style, item == Item::Waiting),
        Item::Decision(raw) => decision_row(c, raw, view, style),
        Item::Block(raw) | Item::Slice(raw, _) => {
            let Some(row) = Activity::block(&c.frame, raw) else {
                return div().into_any_element();
            };
            if row.summary {
                return archive::summary(c, row, raw, index, view, style);
            }
            if let Some(index) = c.frame.history.deferred_message(raw) {
                return loading_history(c, index, style);
            }
            let branch = c.activity.branch(raw);
            if row.running && matches!(row.kind, BlockKind::Thinking(_)) {
                return activity_child(
                    transcript::thinking_preview(&row.body, style),
                    branch,
                    row,
                    true,
                    t,
                );
            }
            let slice = match item {
                Item::Slice(_, slice) => slice,
                _ if matches!(row.kind, BlockKind::User | BlockKind::Reply) => {
                    c.reading.user_slice(raw, row, t, w, width)
                }
                _ => activity::RenderSlice::whole(row),
            };
            let target = view.clone();
            let clear = view.clone();
            let content = div()
                .id(("reply-slice", index))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = clear.update(cx, |app, cx| {
                        if let Some(session) = style.current(app)
                            && session.reading.has_anchor()
                        {
                            session.reading.clear_selection();
                            cx.notify();
                        }
                    });
                })
                .w_full()
                .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                    let _ = target.update(cx, |s, cx| {
                        let Some(session) = style.current(s) else {
                            return;
                        };
                        session.reading.clear_selection();
                        s.show_menu(ev.position, menu::Subject::Message(raw));
                        cx.notify();
                    });
                })
                .child(c.transcript_row(raw, row, (index, slice), view.clone(), style, can_branch))
                .into_any_element();
            activity_child(content, branch, row, slice.start == 0, t)
        }
        Item::Summary { .. } => summary_row(c, item, view, style),
    }
}

fn decision_row(
    c: &Session,
    raw: usize,
    view: &WeakEntity<Desktop>,
    style: TranscriptContext,
) -> AnyElement {
    use crate::model::session_title;
    let t = style.theme;
    let rows = &c.frame.history.blocks;
    let reply = &rows[raw];
    let question = raw.checked_sub(1).and_then(|i| match &rows[i].kind {
        BlockKind::Question(options) => Some((&rows[i].body, options)),
        _ => None,
    });
    let skipped = reply.kind == BlockKind::Skipped;
    let icon = if skipped { Icon::Forward } else { Icon::Check };
    let mut label = if skipped {
        style.lang.get(Key::Skipped).to_owned()
    } else {
        let selected = question.is_some_and(|(_, opts)| opts.iter().any(|o| o.label == reply.body));
        let key = if selected {
            Key::AnswerSelected
        } else {
            Key::Answered
        };
        let preview = session_title(&reply.body);
        let more = if preview == reply.body.trim() {
            ""
        } else {
            "…"
        };
        format!("{} {preview}{more}", style.lang.get(key))
    };
    if let Some((text, _)) = question {
        let title = session_title(text);
        if !title.is_empty() {
            label.push_str(" · ");
            label.push_str(&title);
        }
    }
    let target = view.clone();
    div()
        .px_6()
        .child(
            t.control(("decision", raw))
                .debug_selector(move || format!("decision-{raw}"))
                .aria_label(label.clone())
                .aria_expanded(false)
                .justify_start()
                .w_full()
                .gap_2()
                .child(icon.draw(14.).text_color(rgb(t.muted)))
                .child(div().min_w_0().truncate().child(t.marquee(label)))
                .on_click(move |_, _, cx| {
                    let _ = target.update(cx, |app, cx| {
                        if let Some(session) = style.current(app)
                            && let Some(index) = session.activity.reveal_slice(
                                raw,
                                0,
                                &session.frame.history.blocks,
                                &session.list,
                            )
                        {
                            session.list.pause_following_tail();
                            session.list.scroll_to_reveal_item(index);
                            cx.notify();
                        }
                    });
                }),
        )
        .into_any_element()
}

fn summary_row(
    c: &Session,
    item: Item,
    view: &WeakEntity<Desktop>,
    style: TranscriptContext,
) -> AnyElement {
    let t = style.theme;
    let Item::Summary {
        first,
        duration_ms,
        thoughts,
        messages,
        tools,
        failed,
        open,
    } = item
    else {
        unreachable!()
    };
    let live = first >= c.frame.history.blocks.len();
    let single_tool = Activity::block(&c.frame, first).filter(|_| tools == 1 && messages == 0);
    let mut label = Caption::Process(thoughts, tools, messages, failed).render(style.lang);
    if let Some(status) = single_tool
        .filter(|row| row.failed)
        .and_then(|row| row.tool_status)
    {
        label = format!("{label} · {}", style.lang.get(status));
    }
    let title = process_label(single_tool, failed, duration_ms, style.lang, &label);
    let active = live
        && !matches!(c.frame.levels.phase, oven_app::AppPhase::Compacting { .. })
        && c.frame.levels.phase.is_active()
        && c.frame.pending.is_none()
        && first + thoughts + tools == c.frame.history.blocks.len() + c.frame.live.len();
    let toggle = view.clone();
    let button = bar()
        .id(("process", first))
        .debug_selector(|| "process-toggle".into())
        .h(px(32.))
        .w_full()
        .text_color(rgb(t.muted))
        .aria_label(if title != label {
            format!("{title} · {label}")
        } else {
            label.clone()
        })
        .when(title != label, |b| b.tooltip(ui::hint(t, label)))
        .on_click(move |_, _, cx| {
            let _ = toggle.update(cx, |app, cx| {
                let Some(session) = style.current(app) else {
                    return;
                };
                // Grow the group below the pointer instead of lifting it to follow the tail.
                if !open {
                    session.list.pause_following_tail();
                }
                if live {
                    session
                        .activity
                        .refresh_live(&session.frame, &session.list, Some(first));
                } else {
                    session
                        .activity
                        .toggle(first, &session.frame.history.blocks, &session.list);
                }
                cx.notify();
            });
        });
    let container = div().px_6().h(px(40.)).flex().items_center();
    if !live && duration_ms.is_some() {
        return container
            .child(
                button
                    .role(Role::Button)
                    .cursor_pointer()
                    .aria_expanded(open)
                    .text_size(px(ui::LABEL))
                    .gap_1()
                    .hover(move |b| b.text_color(rgb(t.ink)))
                    .child(process_title(title, first, t, false))
                    .child(branch_arrow(t.muted, 13., open)),
            )
            .into_any_element();
    }
    container
        .child(HoverToggle {
            button,
            title: process_title(title, first, t, active),
            icon: if active {
                ToggleIcon::Cycle
            } else {
                ToggleIcon::Activity(Icon::Layers)
            },
            expanded: open,
            theme: t,
        })
        .into_any_element()
}
