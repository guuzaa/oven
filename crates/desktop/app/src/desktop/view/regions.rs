//! Cache fixed-layout siblings independently. GPUI tracks bounds, hover,
//! opacity and child notifications. Keys cover data read from the controller.
//! Cached roots lay out independently. Give them explicit full dimensions
//! on axes where an ordinary flex child would stretch to fill its parent.
use super::*;

pub(in crate::desktop) struct Regions {
    pub(super) workspace: Region<WorkspaceKey>,
    pub(super) usage: Region<UsageKey>,
    pub(super) controls: Region<ControlsKey>,
    pub(super) modes: Region<ModesKey>,
    pub(super) sidebar: Region<SidebarKey>,
    pub(super) header: Region<HeaderKey>,
    pub(super) agent_messages: Region<AgentMessagesKey>,
    pub(super) general: Region<GeneralKey>,
    pub(super) outline: Region<OutlineKey>,
    pub(super) notes: Region<NotesKey>,
}

impl Regions {
    pub(in crate::desktop) fn new(cx: &mut Context<Desktop>) -> Self {
        Self {
            modes: Region::new(cx, |s, w, cx| {
                s.modes(w, s.active_session().unwrap(), cx)
                    .into_any_element()
            }),
            workspace: Region::new(cx, |s, _, cx| s.workspace_picker(cx).into_any_element()),
            usage: Region::new(cx, |s, _, cx| s.usage_bar(cx).into_any_element()),
            controls: Region::new(cx, |s, w, cx| {
                s.composer_controls(w, s.active_session().unwrap(), cx)
                    .into_any_element()
            }),
            sidebar: Region::new(cx, |s, w, cx| s.sidebar(w, cx).into_any_element()),
            agent_messages: Region::new(cx, |s, _, _| {
                s.child_messages(s.active_session().unwrap())
                    .into_any_element()
            }),
            header: Region::new(cx, |s, w, cx| {
                s.header(w, s.active_session().unwrap(), cx)
                    .into_any_element()
            }),
            general: Region::new(cx, |s, w, cx| s.preferences_view(w, cx).into_any_element()),
            outline: Region::new(cx, |s, _, cx| s.turn_rail(cx).into_any_element()),
            notes: Region::new(cx, |s, w, cx| s.preferences_view(w, cx).into_any_element()),
        }
    }
}

pub(super) trait Snapshot: PartialEq + 'static {
    fn capture(s: &Desktop, w: &Window, _: &App) -> Self;
}

#[derive(PartialEq)]
pub(super) struct WorkspaceKey {
    session: Option<LocalSessionId>,
    theme: Theme,
    lang: Locale,
}

impl Snapshot for WorkspaceKey {
    fn capture(s: &Desktop, _: &Window, _: &App) -> Self {
        Self {
            session: s.active,
            theme: s.theme,
            lang: s.lang,
        }
    }
}

#[derive(PartialEq)]
pub(super) struct UsageKey {
    theme: Theme,
    lang: Locale,
    escape_stops_draft: bool,
    branch: Option<String>,
    metrics: crate::model::ResponseMetrics,
    window: Option<u32>,
}

impl Snapshot for UsageKey {
    fn capture(s: &Desktop, _: &Window, cx: &App) -> Self {
        let id = s.active.unwrap();
        let frame = &s.sessions[&id].frame;
        Self {
            theme: s.theme,
            lang: s.lang,
            escape_stops_draft: s.escape_stops_draft(id, cx),
            branch: s.git_branch.clone(),
            metrics: frame.metrics(),
            window: frame.levels.context_window,
        }
    }
}

#[derive(PartialEq)]
pub(super) struct ModesKey {
    session: LocalSessionId,
    theme: Theme,
    lang: Locale,
    modes: Arc<Vec<AgentMode>>,
    current: AgentMode,
    keyboard: bool,
    cursor: Option<usize>,
    width: Pixels,
    height: Pixels,
    offset: Point<Pixels>,
}

impl Snapshot for ModesKey {
    fn capture(s: &Desktop, w: &Window, _: &App) -> Self {
        let session = s.active.unwrap();
        let c = &s.sessions[&session];
        Self {
            session,
            theme: s.theme,
            lang: s.lang,
            modes: c.frame.modes.clone(),
            current: c.frame.levels.mode,
            keyboard: w.last_input_was_keyboard(),
            cursor: c.mode_cursor,
            width: s.session_width(w),
            height: s.picker_height(w),
            offset: c.mode_scroll.offset(),
        }
    }
}

impl Region<ModesKey> {
    pub(super) fn menu(
        &self,
        s: &Desktop,
        w: &Window,
        cx: &App,
        scroll: &ScrollHandle,
    ) -> AnyElement {
        // Descriptions can wrap. Measure naturally on open, then reuse the
        // measured height while the viewport, content and scroll stay fixed.
        let height = scroll.bounds().size.height;
        if height <= px(0.) || self.0.read(cx).last.is_none() {
            return self.0.clone().into_any_element();
        }
        self.element(s, w, cx, div().w_full().h(height))
    }
}

// The model picker and pending prompts are rendered outside this cache.
// Keep the editable field independent so IME and caret updates stay live.
#[derive(PartialEq)]
pub(super) struct ControlsKey {
    session: LocalSessionId,
    theme: Theme,
    lang: Locale,
    phase: oven_app::AppPhase,
    read_only: bool,
    action: Option<(Key, bool)>,
    mode: AgentMode,
    expanded: bool,
    permissions: oven_app::PermissionState,
    permission_open: bool,
    compact: bool,
    ask: bool,
    planning: bool,
    effort: Option<oven_llm::ReasoningEffort>,
    support: oven_llm::EffortSupport,
    model: Option<String>,
}

impl Snapshot for ControlsKey {
    fn capture(s: &Desktop, w: &Window, cx: &App) -> Self {
        let session = s.active.unwrap();
        let c = &s.sessions[&session];
        let levels = &c.frame.levels;
        Self {
            session,
            theme: s.theme,
            lang: s.lang,
            phase: levels.phase.clone(),
            read_only: c.read_only(),
            action: c.message_action(false, cx),
            mode: levels.mode,
            expanded: c.mode_cursor.is_some(),
            permissions: levels.permissions.clone(),
            permission_open: c.permission_menu.is_some(),
            compact: s.compact_controls(w),
            ask: levels.ask_restricted,
            planning: levels.planning,
            effort: levels.reasoning_effort,
            support: levels.effort_support(),
            model: c.active_model().map(str::to_owned),
        }
    }
}

#[derive(PartialEq)]
pub(super) struct SidebarKey {
    active: Option<LocalSessionId>,
    theme: Theme,
    lang: Locale,
    content: SidebarContent,
}

#[derive(PartialEq)]
enum SidebarContent {
    Workspaces {
        skills: bool,
        update: Option<semver::Version>,
        download: Option<u8>,
        revision: u64,
        status: Vec<(LocalSessionId, bool, bool)>,
        offset: Point<Pixels>,
    },
    Settings {
        query: String,
        search_focus: bool,
        search_cursor: Option<usize>,
        section: Option<Section>,
        cursor: Option<usize>,
    },
}

impl Snapshot for SidebarKey {
    fn capture(s: &Desktop, w: &Window, cx: &App) -> Self {
        Self {
            active: s.active,
            theme: s.sidebar_theme(),
            lang: s.lang,
            content: if s.in_settings() {
                SidebarContent::Settings {
                    query: s.preferences.query(cx).to_owned(),
                    search_focus: s
                        .preferences
                        .search
                        .as_ref()
                        .is_some_and(|field| field.read(cx).focus.is_focused(w)),
                    search_cursor: s.preferences.search_cursor,
                    section: s.preferences.section,
                    cursor: s
                        .preferences
                        .cursor
                        .filter(|_| s.preferences.section.is_none()),
                }
            } else {
                SidebarContent::Workspaces {
                    skills: s.skills.is_some(),
                    update: s.preferences.update.ready_version().cloned(),
                    download: s.preferences.update.download_percent(),
                    revision: s.sidebar.revision,
                    status: s
                        .sessions
                        .iter()
                        .map(|(&id, c)| {
                            (id, c.pending().is_some(), c.frame.levels.phase.is_active())
                        })
                        .collect(),
                    offset: s.sidebar.tree_scroll.offset(),
                }
            },
        }
    }
}

#[derive(PartialEq)]
pub(super) struct HeaderKey {
    agents: subagents::Counts,
    menu_open: bool,
    style: TranscriptContext,
    sidebar: Pixels,
    fullscreen: bool,
    settings: bool,
    width: Pixels,
    title: Option<String>,
    files: usize,
    dock: bool,
}

impl Snapshot for HeaderKey {
    fn capture(s: &Desktop, w: &Window, _: &App) -> Self {
        let session = s.active.unwrap();
        let c = &s.sessions[&session];
        Self {
            style: TranscriptContext {
                session,
                panel: c.background_panel(),
                theme: s.theme,
                lang: s.lang,
            },
            sidebar: s.visible_sidebar(w),
            menu_open: s.header_menu_open(),
            fullscreen: w.is_fullscreen(),
            settings: s.in_settings(),
            width: w.viewport_size().width,
            title: (!c.is_new_session()).then(|| c.title(s.lang)),
            files: c.frame.history.files.len(),
            agents: subagents::Counts::new(c),
            dock: c.dock.open,
        }
    }
}

#[derive(PartialEq)]
pub(super) struct AgentMessagesKey {
    field: EntityId,
    theme: Theme,
    lang: Locale,
    revision: u64,
    offset: Point<Pixels>,
}

impl Snapshot for AgentMessagesKey {
    fn capture(s: &Desktop, _: &Window, _: &App) -> Self {
        let view = s.active_session().unwrap().dock.agents.current().unwrap();
        Self {
            field: view.draft.entity_id(),
            theme: s.theme,
            lang: s.lang,
            revision: view.revision,
            offset: view.scroll.offset(),
        }
    }
}

#[derive(PartialEq)]
pub(super) struct NotesKey {
    session: LocalSessionId,
    search_focused: bool,
    can_compact: bool,
    rows: usize,
    theme: Theme,
    lang: Locale,
    revision: u64,
    cursor: Option<usize>,
    offset: Point<Pixels>,
}

impl Snapshot for NotesKey {
    fn capture(s: &Desktop, w: &Window, cx: &App) -> Self {
        let session = s.active.unwrap();
        let c = &s.sessions[&session];
        let n = &c.notes;
        Self {
            session,
            search_focused: n.search.read(cx).focus.is_focused(w),
            can_compact: c.can_compact_notes(),
            rows: n.rows.len(),
            theme: s.theme,
            lang: s.lang,
            revision: n.results.revision,
            cursor: n.results.cursor,
            offset: n.scroll.0.borrow().base_handle.offset(),
        }
    }
}

#[derive(PartialEq)]
pub(super) struct GeneralKey {
    theme: Theme,
    lang: Locale,
    settings: runtime::preferences::General,
    cursor: Option<usize>,
}

impl Snapshot for GeneralKey {
    fn capture(s: &Desktop, _: &Window, cx: &App) -> Self {
        Self {
            theme: s.theme,
            lang: s.lang,
            settings: cx.global::<runtime::preferences::General>().clone(),
            cursor: s.preferences.section.and(s.preferences.cursor),
        }
    }
}

#[derive(PartialEq)]
pub(super) struct OutlineKey {
    theme: Theme,
    lang: Locale,
    current: Option<(LocalSessionId, usize)>,
    visible: (usize, usize),
    hovered: Option<(LocalSessionId, usize)>,
    count: usize,
    offset: Point<Pixels>,
}

impl Snapshot for OutlineKey {
    fn capture(s: &Desktop, _: &Window, _: &App) -> Self {
        Self {
            theme: s.theme,
            lang: s.lang,
            current: s.session_layout.current.get(),
            visible: s.session_layout.visible_turns.get(),
            hovered: s.session_layout.hovered_turn,
            count: s.active_session().unwrap().activity.turns.len(),
            offset: s.session_layout.scroll.0.borrow().base_handle.offset(),
        }
    }
}

type Draw = fn(&Desktop, &Window, &Context<Desktop>) -> AnyElement;

pub(super) struct Region<K: 'static>(Entity<RegionView<K>>);
struct RegionView<K> {
    owner: WeakEntity<Desktop>,
    draw: Draw,
    last: Option<K>,
}

impl<K: Snapshot> Region<K> {
    fn new(cx: &mut Context<Desktop>, draw: Draw) -> Self {
        let owner = cx.weak_entity();
        Self(cx.new(|_| RegionView {
            owner,
            draw,
            last: None,
        }))
    }

    pub(super) fn element(&self, s: &Desktop, w: &Window, cx: &App, mut layout: Div) -> AnyElement {
        // GPUI replays paint commands but not accessibility nodes. Keep the
        // settings sidebar and form in the tree even when only one changes.
        if w.is_a11y_active() && s.in_settings() {
            return self.0.clone().into_any_element();
        }
        // A fresh region has no stale paint commands. Populate its cache on
        // the first frame so that the next animation frame can reuse it.
        if self
            .0
            .read(cx)
            .last
            .as_ref()
            .is_none_or(|last| *last == K::capture(s, w, cx))
        {
            self.0
                .clone()
                .cached(layout.style().clone())
                .into_any_element()
        } else {
            self.0.clone().into_any_element()
        }
    }
}

impl<K: Snapshot> Render for RegionView<K> {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.owner
            .update(cx, |s, cx| {
                self.last = Some(K::capture(s, w, cx));
                (self.draw)(s, w, cx)
            })
            .unwrap()
    }
}
