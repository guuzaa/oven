use super::{Group, Item, LocalSessionId, Pins, Target, sort_sessions};
use crate::desktop::{Desktop, Field, Key, Locale, Session, runtime};
use gpui::{App, Context, Entity, ScrollHandle, UniformListScrollHandle};
use oven_client::{Summary, TurnEnd};
use std::{
    cell::OnceCell,
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::SystemTime,
};

pub(in crate::desktop) const SESSION_PAGE: usize = 6;
pub(in crate::desktop) const SEARCH_SCOPES: [Key; 4] = [
    Key::NoteAll,
    Key::MenuSession,
    Key::QuickActions,
    Key::Attention,
];

// History arrives newest first. Include one extra saved row for “Show more”
// and keep all live rows so running and selected sessions are always reachable.
// Search must still visit every match, even beyond the current page.
fn saved_rows<'a>(
    history: &'a runtime::SessionHistory,
    pins: &'a Pins,
    live: &'a HashSet<&str>,
    removed: &'a HashSet<String>,
    parents: &'a HashMap<String, String>,
    limit: Option<usize>,
) -> impl Iterator<Item = (&'a String, &'a runtime::SavedSession)> {
    let mut pinned = Vec::new();
    let mut remaining = limit.map(|n| n.saturating_add(1));
    if limit.is_some() {
        pinned.extend(pins.saved.iter().filter_map(|id| history.get_index_of(id)));
        pinned.sort_unstable();
    }
    pinned
        .into_iter()
        .filter_map(|i| history.get_index(i))
        .chain(
            history
                .iter()
                .filter(move |(id, _)| limit.is_none() || !pins.saved.contains(*id)),
        )
        .filter(move |(id, _)| !live.contains(id.as_str()) && !removed.contains(*id))
        .take_while(move |(id, _)| {
            let Some(left) = &mut remaining else {
                return true;
            };
            if *left == 0 {
                return false;
            }
            let nested = parents.get(*id).is_some_and(|parent| {
                !removed.contains(parent)
                    && (live.contains(parent.as_str()) || history.contains_key(parent))
            });
            if !nested {
                *left -= 1;
            }
            true
        })
}

#[derive(PartialEq, Eq)]
pub(in crate::desktop) enum SearchTarget {
    Action(Key),
    Session(Target),
    NewSession(PathBuf),
}

impl SearchTarget {
    pub fn matches(&self, target: &Target) -> bool {
        matches!(self, Self::Session(t) if t == target)
    }
}

impl Group {
    // An empty workspace uses its header plus button as the search result.
    pub fn row_count(&self) -> usize {
        1 + self.sessions.len()
    }

    pub fn result_count(&self) -> usize {
        self.sessions.len().max(1)
    }

    pub fn result_target(&self, index: usize) -> SearchTarget {
        match self.sessions.get(index) {
            Some(item) => SearchTarget::Session(item.target.clone()),
            None => SearchTarget::NewSession(self.root.clone()),
        }
    }

    pub fn result_position(&self, target: &SearchTarget) -> Option<usize> {
        match target {
            SearchTarget::Action(_) => None,
            SearchTarget::NewSession(path) => {
                (self.sessions.is_empty() && path == &self.root).then_some(0)
            }
            SearchTarget::Session(_) => self
                .sessions
                .iter()
                .position(|item| target.matches(&item.target)),
        }
    }
}

// Keyboard navigation skips headers unless the workspace has no matching sessions.
pub(in crate::desktop) fn result_at(
    groups: &[Group],
    index: usize,
) -> Option<(usize, &Group, usize)> {
    let mut local = index;
    let mut row = 0;
    for group in groups {
        if local < group.result_count() {
            return Some((
                row + usize::from(!group.sessions.is_empty()) + local,
                group,
                local,
            ));
        }
        row += group.row_count();
        local -= group.result_count();
    }
    None
}

struct Unread {
    root: PathBuf,
    status: Key,
    end: Option<TurnEnd>,
}

pub(in crate::desktop) struct Sidebar {
    pub revision: u64,
    pub parents: HashMap<String, String>,
    folded_sides: HashSet<String>,
    remote: Vec<Summary>,
    unread: HashMap<String, Unread>,
    waiting_notifications: HashMap<String, PathBuf>,
    last_outcome: HashMap<String, TurnEnd>,
    saved: runtime::WorkspaceHistory,
    scan: u64,
    last_scan: HashMap<PathBuf, u64>,
    // Hide deleted sessions even when an older history scan finishes later.
    removed: HashSet<String>,
    pub(in crate::desktop) recent: Arc<Vec<PathBuf>>,
    pub recent_cursor: Option<PathBuf>,
    pub loading_history: bool,
    expanded: HashSet<PathBuf>,
    pins: Pins,
    groups: OnceCell<Vec<Group>>,
    results: OnceCell<Vec<Group>>,
    attention: OnceCell<Vec<Group>>,
    pub scope: Key,
    session_limits: HashMap<PathBuf, usize>,
    pub search_target: Option<SearchTarget>,
    pub result_scroll: UniformListScrollHandle,
    pub tree_scroll: ScrollHandle,
    pub filtering: bool,
    pub search: Entity<Field>,
    pub open: bool,
}
pub(in crate::desktop) fn name(path: &Path) -> String {
    path.file_name().map_or_else(
        || oven_host::display_path(path),
        |name| name.to_string_lossy().into_owned(),
    )
}

impl Sidebar {
    pub fn new(saved: std::collections::BTreeSet<String>, cx: &mut Context<Desktop>) -> Self {
        let search = Field::new(Key::SearchAll, false, cx);
        let mut query = String::new();
        cx.observe(&search, move |s, field, cx| {
            // Moving the caret or selecting text must not discard a keyboard selection.
            let text = &field.read(cx).text;
            if *text != query {
                query.clone_from(text);
                s.sidebar.reset_results();
            }
            cx.notify()
        })
        .detach();
        Self {
            revision: 0,
            parents: HashMap::new(),
            folded_sides: HashSet::new(),
            search,
            open: cx.global::<runtime::preferences::Layout>().sidebar_open,
            filtering: false,
            recent: Default::default(),
            recent_cursor: None,
            loading_history: true,
            remote: Vec::new(),
            unread: HashMap::new(),
            waiting_notifications: HashMap::new(),
            last_outcome: HashMap::new(),
            saved: Default::default(),
            scan: 0,
            last_scan: HashMap::new(),
            removed: Default::default(),
            expanded: Default::default(),
            pins: Pins {
                saved,
                ..Default::default()
            },
            groups: Default::default(),
            results: Default::default(),
            attention: Default::default(),
            scope: Key::NoteAll,
            session_limits: Default::default(),
            search_target: None,
            result_scroll: UniformListScrollHandle::new(),
            tree_scroll: ScrollHandle::new(),
        }
    }
    pub fn invalidate(&mut self) {
        self.revision += 1;
        self.groups.take();
        self.attention.take();
        self.results.take();
    }
    pub fn reset_results(&mut self) {
        self.results.take();
        self.search_target = None;
        self.result_scroll = UniformListScrollHandle::new();
    }
    pub fn timestamps_visible(&self) -> bool {
        self.open && (!self.expanded.is_empty() || self.filtering)
    }
    pub(super) fn directory(
        &mut self,
        mut list: Vec<Summary>,
        cx: &App,
    ) -> (Vec<PathBuf>, Vec<(Summary, bool)>) {
        let mut roots = HashSet::new();
        let mut finished = Vec::new();
        self.waiting_notifications.retain(|id, _| {
            let waiting = list.iter().any(|s| s.id == *id && s.active && s.waiting);
            if !waiting {
                cx.dismiss_system_notification(id).detach();
            }
            waiting
        });
        for old in &self.remote {
            if !list
                .iter()
                .any(|new| new.root == old.root && new.id == old.id)
            {
                roots.insert(old.root.clone());
                if old.active {
                    // A disappeared worker has no outcome for its current turn.
                    let mut lost = old.clone();
                    lost.end = None;
                    finished.push((lost, true));
                }
            }
        }
        for new in &mut list {
            let old = self.remote_session(&new.root, &new.id);
            if new.active {
                // The server can report the outcome while it is still saving the turn.
                // Compare it with the last settled outcome when the session goes idle.
                new.end = old.and_then(|s| s.end);
                if !old.is_some_and(|s| s.active) {
                    self.mark_read(&new.id, cx);
                }
                continue;
            }
            // A short turn may finish before we see its active notification.
            let ended = old.is_some_and(|s| new.end.is_some() && new.end != s.end);
            let saved = new.persisted && !old.is_some_and(|s| s.persisted);
            if ended || saved || old.is_some_and(|s| s.active) {
                roots.insert(new.root.clone());
                if (ended || new.end.is_none() && old.is_some())
                    && !matches!(new.end, Some(TurnEnd::Cancelled(_)))
                {
                    finished.push((new.clone(), matches!(new.end, Some(TurnEnd::Failed(_)))));
                }
            }
        }
        self.merge_recent(
            list.iter()
                .filter(|s| s.active || s.persisted)
                .map(|s| s.root.clone())
                .collect(),
        );
        self.remote = list;
        (roots.into_iter().collect(), finished)
    }

    // Restore badges only for sessions still in history. Do not replay native alerts.
    pub(in crate::desktop) fn restore_scheduled_results(
        &mut self,
        runs: Vec<(String, bool)>,
        active: Option<&str>,
    ) {
        for (id, failed) in runs {
            if active == Some(&id) || self.removed(&id) || self.last_outcome.contains_key(&id) {
                continue;
            }
            if let Some(root) = self
                .saved
                .iter()
                .find_map(|(root, rows)| rows.contains_key(&id).then(|| root.clone()))
            {
                self.mark_finished(&root, &id, failed, None);
            }
        }
    }

    pub(super) fn mark_finished(
        &mut self,
        root: &Path,
        id: &str,
        failed: bool,
        end: Option<TurnEnd>,
    ) -> bool {
        let status = if failed { Key::Failed } else { Key::Unread };
        self.waiting_notifications.remove(id);
        if self
            .unread
            .get(id)
            .is_some_and(|old| old.status == status && (end.is_none() || old.end == end))
        {
            return false;
        }
        self.unread.insert(
            id.to_owned(),
            Unread {
                root: root.to_owned(),
                status,
                end,
            },
        );
        self.invalidate();
        true
    }

    pub(super) fn first_outcome(&mut self, id: &str, end: TurnEnd) -> bool {
        // Both the live stream and the directory can report the same turn,
        // even after the user has already read the first notification.
        self.last_outcome.insert(id.to_owned(), end) != Some(end)
    }

    pub(super) fn mark_waiting(&mut self, id: &str, root: &Path) {
        self.waiting_notifications
            .insert(id.to_owned(), root.to_owned());
    }

    // Windows dispatches toast clicks to the running process. Once it exits
    // these notifications would remain in Action Center with no click handler.
    #[cfg(windows)]
    pub(in crate::desktop) fn dismiss_notifications(
        &self,
        cx: &App,
    ) -> impl Future<Output = ()> + use<> {
        let pending: Vec<_> = self
            .unread
            .keys()
            .chain(self.waiting_notifications.keys())
            .map(|id| cx.dismiss_system_notification(id))
            .collect();
        async move {
            for task in pending {
                task.await;
            }
        }
    }

    pub(super) fn mark_read(&mut self, id: &str, cx: &App) {
        let waiting = self.waiting_notifications.remove(id).is_some();
        if self.unread.remove(id).is_some() || waiting {
            cx.dismiss_system_notification(id).detach();
            self.invalidate();
        }
    }

    pub(super) fn unread_root(&self, id: &str) -> Option<PathBuf> {
        self.unread
            .get(id)
            .map(|entry| entry.root.clone())
            .or_else(|| self.waiting_notifications.get(id).cloned())
    }

    pub(in crate::desktop) fn unread(
        &self,
        target: &Target,
        live: &BTreeMap<LocalSessionId, Session>,
    ) -> Option<Key> {
        let id = match target {
            Target::Saved(_, id) => id,
            Target::Live(i) => live[i].frame.levels.session.id.as_ref()?,
        };
        self.unread.get(id).map(|entry| entry.status)
    }
    // After detach the last frame is frozen. Only local operations and
    // the directory can tell us whether the session is still busy.
    pub(in crate::desktop) fn idle(&self, session: &Session) -> bool {
        if !session.detached() {
            return session.idle()
                && !session.frame.has_active_subagents()
                && session.frame.levels.watches.is_empty()
                && !session.pending_citations();
        }
        session.locally_idle()
            && session
                .frame
                .levels
                .session
                .id
                .as_deref()
                .is_none_or(|id| self.remote_status(&session.root, id).is_none())
    }

    pub(in crate::desktop) fn can_evict(&self, session: &Session, cx: &App) -> bool {
        self.idle(session) && session.can_drop_local_state(cx)
    }

    pub(super) fn workspace_draft(&self, session: &Session) -> bool {
        session.chat.origin.is_none()
            && !session.orphaned_side_draft()
            && session.unsent_draft()
            && session.submission().is_none()
            && !session.frame.awaiting_turn
            && session.frame.queued_inputs.is_empty()
            && session.frame.levels.session.id.as_deref().is_none_or(|id| {
                self.remote_session(&session.root, id)
                    .is_none_or(|s| !s.active && !s.persisted)
            })
    }

    pub(super) fn unused_composer(&self, session: &Session, cx: &App) -> bool {
        session.unsent_draft() && self.can_evict(session, cx)
    }

    pub(in crate::desktop) fn has_active_sessions(
        &self,
        live: &BTreeMap<LocalSessionId, Session>,
    ) -> bool {
        self.remote
            .iter()
            .any(|entry| entry.active || entry.waiting)
            || live.iter().any(|(&id, session)| {
                !self.idle(session) || self.status(&Target::Live(id), live).is_some()
            })
    }

    pub(in crate::desktop) fn project_busy(
        &self,
        root: &Path,
        live: &BTreeMap<LocalSessionId, Session>,
    ) -> bool {
        self.remote
            .iter()
            .any(|s| s.root == root && (s.active || s.waiting))
            || live.values().any(|s| {
                s.root == root
                    && (!self.idle(s)
                        || s.submission().is_some()
                        || s.pending().is_some()
                        || !s.frame.queued_inputs.is_empty())
            })
    }

    fn remote_session(&self, root: &Path, id: &str) -> Option<&Summary> {
        self.remote.iter().find(|s| s.root == root && s.id == id)
    }

    pub(in crate::desktop) fn remote_draft(&self, root: &Path, id: &str) -> bool {
        self.remote_session(root, id).is_some_and(|s| !s.persisted)
    }

    pub(in crate::desktop) fn remote_status(&self, root: &Path, id: &str) -> Option<Key> {
        self.remote_session(root, id).filter(|s| s.active).map(|s| {
            if s.waiting {
                Key::Waiting
            } else {
                Key::Running
            }
        })
    }
    pub(in crate::desktop) fn status(
        &self,
        target: &Target,
        live: &BTreeMap<LocalSessionId, Session>,
    ) -> Option<Key> {
        let session = match target {
            Target::Saved(root, id) => return self.remote_status(root, id),
            Target::Live(i) => &live[i],
        };
        if session.detached() {
            return self.remote_status(&session.root, session.frame.levels.session.id.as_deref()?);
        }
        if session.pending().is_some() {
            Some(Key::Waiting)
        } else if session.frame.levels.phase.is_active() || session.frame.has_active_subagents() {
            Some(Key::Running)
        } else if !session.frame.levels.watches.is_empty() {
            Some(Key::Watching)
        } else {
            None
        }
    }
    pub(in crate::desktop) fn session_status(
        &self,
        target: &Target,
        live: &BTreeMap<LocalSessionId, Session>,
    ) -> Option<Key> {
        match self.status(target, live) {
            status @ (None | Some(Key::Watching)) => self.unread(target, live).or(status),
            status => status,
        }
    }

    pub(in crate::desktop) fn workspace_status(
        &self,
        root: &Path,
        live: &BTreeMap<LocalSessionId, Session>,
    ) -> Option<Key> {
        // As in the expanded list, an attached session takes precedence
        // over a directory snapshot that may still be waiting for a reply.
        let attached = live.iter().filter(|(_, s)| s.root == root && !s.detached());
        let ids: HashSet<_> = attached
            .clone()
            .filter_map(|(_, s)| s.frame.levels.session.id.as_deref())
            .collect();
        let local = attached.filter_map(|(&id, _)| self.session_status(&Target::Live(id), live));
        let remote = self
            .remote
            .iter()
            .filter(|s| s.active && s.root == root && !ids.contains(s.id.as_str()))
            .map(|s| {
                if s.waiting {
                    Key::Waiting
                } else {
                    Key::Running
                }
            });
        let unread = self
            .unread
            .iter()
            .filter(|(id, s)| {
                s.root == root
                    && !ids.contains(id.as_str())
                    && self.remote_status(root, id).is_none()
            })
            .map(|(_, s)| s.status);
        local
            .chain(remote)
            .chain(unread)
            .max_by_key(|key| match key {
                Key::Waiting => 4,
                Key::Failed => 3,
                Key::Unread => 2,
                Key::Running => 1,
                _ => 0,
            })
    }

    pub fn merge_recent(&mut self, roots: Vec<PathBuf>) {
        self.invalidate();
        for root in roots {
            if !self.recent.contains(&root) {
                Arc::make_mut(&mut self.recent).push(root)
            }
        }
    }
    pub fn finish_startup_history(
        &mut self,
        result: anyhow::Result<runtime::WorkspaceHistory>,
    ) -> anyhow::Result<Vec<PathBuf>> {
        self.loading_history = false;
        self.update_history(result?);
        // A different workspace may have been opened while the scan was running.
        Ok(self
            .recent
            .iter()
            .filter(|root| !self.saved.contains_key(*root))
            .cloned()
            .collect())
    }
    pub fn activate(&mut self, root: &PathBuf) -> bool {
        self.recent_cursor = None;
        self.invalidate();
        self.expanded.insert(root.clone());
        if self.recent.contains(root) {
            return false;
        }
        Arc::make_mut(&mut self.recent).insert(0, root.clone());
        // The startup scan also covers an explicit command-line workspace.
        !self.loading_history && !self.saved.contains_key(root)
    }
    pub fn contains(&self, root: &PathBuf) -> bool {
        self.recent.contains(root)
    }
    pub fn toggle_folder(&mut self, root: &Path) -> bool {
        self.invalidate();
        if !self.expanded.remove(root) {
            self.expanded.insert(root.to_owned());
            true
        } else {
            false
        }
    }
    pub fn show_more(&mut self, root: PathBuf, shown: usize) {
        self.invalidate();
        self.session_limits.insert(root, shown + SESSION_PAGE);
    }
    pub fn sides_folded(&self, parent: &str) -> bool {
        self.folded_sides.contains(parent)
    }
    pub fn reveal_side(&mut self, id: LocalSessionId, live: &BTreeMap<LocalSessionId, Session>) {
        if !self.folded_sides.is_empty()
            && let Some(parent) = self.parent(&Target::Live(id), live).map(str::to_owned)
        {
            self.folded_sides.remove(&parent);
        }
    }
    pub fn toggle_sides(&mut self, parent: &str) {
        if !self.folded_sides.remove(parent) {
            self.folded_sides.insert(parent.to_owned());
        }
        self.revision += 1;
    }
    pub fn session_limit(&self, root: &Path) -> usize {
        self.session_limits
            .get(root)
            .copied()
            .unwrap_or(SESSION_PAGE)
    }
    pub fn history(&self, root: &Path) -> Option<&runtime::SessionHistory> {
        self.saved.get(root)
    }
    pub fn update_history(&mut self, entries: runtime::WorkspaceHistory) {
        self.finish_scan(0, entries);
    }
    pub fn begin_scan(&mut self) -> u64 {
        self.scan += 1;
        self.scan
    }
    pub fn finish_scan(&mut self, scan: u64, entries: runtime::WorkspaceHistory) {
        self.invalidate();
        // The startup scan (0) or an earlier refresh can finish out of order.
        for (root, rows) in entries {
            let last = self.last_scan.entry(root.clone()).or_default();
            if scan >= *last {
                *last = scan;
                self.saved.insert(root, rows);
            }
        }
    }
    pub fn remember(&mut self, root: PathBuf, id: String, item: runtime::SavedSession) {
        self.invalidate();
        let entries = self.saved.entry(root).or_default();
        entries.shift_remove(&id);
        entries.insert_sorted_by(id, item, runtime::SavedSession::newest_first);
    }
    pub fn removed(&self, id: &str) -> bool {
        self.removed.contains(id)
    }
    pub fn begin_delete(&mut self, id: String) -> bool {
        self.invalidate();
        self.removed.insert(id)
    }
    pub fn restore(&mut self, id: &str) {
        self.invalidate();
        self.removed.remove(id);
    }
    pub fn forget(&mut self, root: &Path, id: &str) -> bool {
        self.last_outcome.remove(id);
        self.folded_sides.remove(id);
        self.invalidate();
        if let Some(entries) = self.saved.get_mut(root) {
            entries.shift_remove(id);
        }
        self.pins.saved.remove(id)
    }
    pub fn forget_workspace(&mut self, root: &Path, ids: Vec<String>, cx: &App) {
        self.waiting_notifications.retain(|id, path| {
            if path.as_path() != root {
                return true;
            }
            cx.dismiss_system_notification(id).detach();
            false
        });
        self.unread.retain(|id, entry| {
            if entry.root != root {
                return true;
            }
            cx.dismiss_system_notification(id).detach();
            false
        });
        self.invalidate();
        self.saved.remove(root);
        self.expanded.remove(root);
        self.session_limits.remove(root);
        if self.recent_cursor.as_deref() == Some(root) {
            self.recent_cursor = None;
        }
        Arc::make_mut(&mut self.recent).retain(|p| p != root);
        for id in ids {
            self.last_outcome.remove(&id);
            self.parents.remove(&id);
            self.folded_sides.remove(&id);
            self.pins.saved.remove(&id);
            self.removed.insert(id);
        }
    }
    pub fn update_title(&mut self, id: &str, title: Option<String>) {
        for entries in self.saved.values_mut() {
            if let Some(item) = entries.get_mut(id) {
                item.custom_title.clone_from(&title);
            }
        }
        self.invalidate();
    }
    pub fn saved_pins(&self) -> runtime::Preference {
        runtime::Preference::Pins(self.pins.saved.clone())
    }
    pub(in crate::desktop) fn live_item(
        &self,
        id: LocalSessionId,
        session: &Session,
        lang: Locale,
    ) -> Item {
        Item {
            target: Target::Live(id),
            pinned: self.pinned(id, session),
            title: session.title(lang).into(),
            modified: session.modified.or_else(|| {
                let saved = self.history(&session.root)?.get(session.saved_id()?)?;
                Some(saved.modified)
            }),
        }
    }

    pub fn parent<'a>(
        &'a self,
        target: &Target,
        live: &'a BTreeMap<LocalSessionId, Session>,
    ) -> Option<&'a str> {
        let key = match target {
            Target::Live(id) => {
                let session = live.get(id)?;
                if let Some(origin) = &session.chat.origin {
                    return Some(&origin.session);
                }
                session.saved_id()?
            }
            Target::Saved(_, id) => id,
        };
        self.parents.get(key).map(String::as_str)
    }

    pub fn pinned(&self, id: LocalSessionId, c: &Session) -> bool {
        self.draft_pinned(id)
            || c.saved_id()
                .is_some_and(|key| self.pins.saved.contains(key))
    }
    pub fn draft_pinned(&self, id: LocalSessionId) -> bool {
        self.pins.drafts.contains(&id)
    }
    pub fn remove_session(&mut self, id: LocalSessionId) {
        self.invalidate();
        self.pins.drafts.remove(&id);
    }
    pub fn promote(&mut self, id: LocalSessionId, session: &mut Session) -> bool {
        // The last frame can precede the first commit. A short-lived
        // runtime may already have left the directory by the next scan.
        if !session.frame.levels.session.persisted
            && session.detached()
            && let Some(key) = session.frame.levels.session.id.as_deref()
        {
            session.frame.levels.session.persisted =
                self.remote_session(&session.root, key).map_or_else(
                    || {
                        self.history(&session.root)
                            .is_some_and(|rows| rows.contains_key(key))
                    },
                    |summary| summary.persisted,
                );
        }
        let changed = self.pins.promote(id, session.saved_id());
        if changed {
            self.invalidate();
        }
        changed
    }
    pub fn toggle_pin(
        &mut self,
        target: &Target,
        live: &BTreeMap<LocalSessionId, Session>,
    ) -> bool {
        self.invalidate();
        let id = match target {
            Target::Saved(root, key) => {
                if self.remote_draft(root, key) {
                    return false;
                }
                key.as_str()
            }
            Target::Live(session) => {
                let Some(c) = live.get(session) else {
                    return false;
                };
                let Some(key) = c.saved_id() else {
                    if !self.pins.drafts.remove(session) {
                        self.pins.drafts.insert(*session);
                    }
                    return false;
                };
                key
            }
        };
        if !self.pins.saved.remove(id) {
            self.pins.saved.insert(id.to_owned());
        }
        true
    }
    // Status, selection and relative timestamps are rendered from live state.
    // Streaming text alone does not change workspace membership or titles.
    pub(in crate::desktop) fn groups(
        &self,
        live: &BTreeMap<LocalSessionId, Session>,
        lang: Locale,
        _cx: &App,
    ) -> &[Group] {
        // Avoid briefly showing the restore order before timestamps arrive.
        if self.loading_history {
            return &[];
        }
        self.groups
            .get_or_init(|| self.build_groups(live, lang, None))
    }

    pub fn attention(&self, live: &BTreeMap<LocalSessionId, Session>, lang: Locale) -> &[Group] {
        if self.loading_history {
            return &[];
        }
        self.attention.get_or_init(|| {
            if !self.remote.iter().any(|s| s.active && s.waiting)
                && !self.unread.values().any(|s| s.status == Key::Failed)
                && !live.values().any(|s| s.pending().is_some())
            {
                return Vec::new();
            }
            self.build_groups(live, lang, Some(("", Key::Attention)))
        })
    }

    pub fn results(
        &self,
        live: &BTreeMap<LocalSessionId, Session>,
        lang: Locale,
        cx: &App,
    ) -> &[Group] {
        if self.loading_history || self.scope == Key::QuickActions {
            return &[];
        }
        let attention = self.scope == Key::Attention;
        let query = self.search.read(cx).text.trim();
        if attention && query.is_empty() {
            return self.attention(live, lang);
        }
        self.results.get_or_init(|| {
            self.build_groups(live, lang, Some((&query.to_lowercase(), self.scope)))
        })
    }

    fn workspace_modified(
        &self,
        root: &Path,
        live: &BTreeMap<LocalSessionId, Session>,
    ) -> Option<SystemTime> {
        // History is newest first, independent of pins, pagination and search.
        let saved = self.history(root).and_then(|rows| {
            rows.iter()
                .find(|(id, _)| !self.removed.contains(*id))
                .map(|(_, row)| row.modified)
        });
        let latest = live
            .values()
            .filter(|s| s.root == root && !self.workspace_draft(s))
            .filter_map(|s| s.modified)
            .max();
        saved.max(latest)
    }

    fn include_related(
        &self,
        sessions: &mut Vec<Rc<Item>>,
        live: &BTreeMap<LocalSessionId, Session>,
        root: &Path,
        history: &runtime::SessionHistory,
    ) {
        let mut included = sessions
            .iter()
            .filter_map(|item| item.target.saved_id(|id| live[&id].saved_id()))
            .collect::<HashSet<_>>();
        let mut extra = Vec::new();
        let mut add = |id: &str, saved: &runtime::SavedSession| {
            extra.push(Rc::new(Item {
                target: Target::Saved(root.to_owned(), id.to_owned()),
                pinned: self.pins.saved.contains(id),
                title: saved
                    .custom_title
                    .as_ref()
                    .unwrap_or(&saved.title)
                    .clone()
                    .into(),
                modified: Some(saved.modified),
            }));
        };
        for item in sessions.iter() {
            if let Some(parent) = self.parent(&item.target, live)
                && !self.removed(parent)
                && let Some(saved) = history.get(parent)
                && included.insert(parent)
            {
                add(parent, saved);
            }
        }
        // Older side chats of visible parents can lie beyond the page boundary.
        for (child, parent) in &self.parents {
            if included.contains(parent.as_str())
                && !included.contains(child.as_str())
                && !self.removed(child)
                && let Some(saved) = history.get(child)
            {
                add(child, saved);
            }
        }
        sessions.extend(extra);
    }

    fn build_groups(
        &self,
        live: &BTreeMap<LocalSessionId, Session>,
        lang: Locale,
        search: Option<(&str, Key)>,
    ) -> Vec<Group> {
        let (query, scope) = search.unwrap_or(("", Key::NoteAll));
        let attention = scope == Key::Attention;
        let titles_only = scope == Key::MenuSession;
        let mut counts = HashMap::new();
        let mut roots = Vec::with_capacity(self.recent.len());
        for path in self.recent.iter() {
            *counts.entry(path.file_name()).or_insert(0usize) += 1;
            roots.push((Reverse(self.workspace_modified(path, live)), path));
        }
        roots.sort_unstable();
        roots
            .into_iter()
            .filter_map(|(_, root)| {
                let mut label = name(root);
                if counts[&root.file_name()] > 1 {
                    label = oven_host::display_path(root);
                }
                let expanded = self.expanded.contains(root) || search.is_some();
                let folder = (!titles_only && !query.is_empty()).then(|| label.to_lowercase());
                let terms: Vec<_> = query
                    .split_whitespace()
                    .filter(|term| folder.as_ref().is_none_or(|name| !name.contains(term)))
                    .collect();
                let folder_match = !titles_only && terms.is_empty();
                let mut group = Group {
                    root: root.clone(),
                    name: label.into(),
                    expanded,
                    sessions: Vec::new(),
                };
                if !expanded {
                    return Some(group);
                }
                let sessions = &mut group.sessions;
                let matches = |title: &str| {
                    if terms.is_empty() {
                        return true;
                    }
                    let title = title.to_lowercase();
                    terms.iter().all(|term| title.contains(term))
                };
                let mut live_ids = HashSet::new();
                for (&i, c) in live.iter().rev().filter(|(_, c)| &c.root == root) {
                    if self.workspace_draft(c) {
                        continue;
                    }
                    if let Some(id) = c.frame.levels.session.id.as_deref() {
                        live_ids.insert(id);
                    }
                    let item = self.live_item(i, c, lang);
                    if matches(&item.title) {
                        sessions.push(Rc::new(item));
                    }
                }
                let mut add_saved = |id: &str, title: &str, modified| {
                    if matches(title) {
                        sessions.push(Rc::new(Item {
                            target: Target::Saved(root.clone(), id.to_owned()),
                            pinned: self.pins.saved.contains(id),
                            title: title.to_owned().into(),
                            modified: Some(modified),
                        }));
                    }
                };
                for remote in self.remote.iter().filter(|s| &s.root == root && s.active) {
                    if !live_ids.insert(&remote.id) {
                        continue;
                    }
                    add_saved(
                        &remote.id,
                        remote.title.as_deref().unwrap_or(&remote.id),
                        SystemTime::now(),
                    );
                }
                let limit = search.is_none().then(|| self.session_limit(root));
                // Unread sessions may be older than the first page, especially
                // when pinned sessions occupy every visible slot.
                for (id, unread) in &self.unread {
                    if (limit.is_some() || attention)
                        && &unread.root == root
                        && !self.removed.contains(id)
                        && let Some(item) = self.saved.get(root).and_then(|history| history.get(id))
                        && live_ids.insert(id)
                    {
                        add_saved(
                            id,
                            item.custom_title.as_ref().unwrap_or(&item.title),
                            item.modified,
                        );
                    }
                }
                // All actionable rows are already present, including failures
                // beyond the first page. Never scan the archive for a badge.
                if attention {
                    sessions.retain(|item| {
                        matches!(
                            self.session_status(&item.target, live),
                            Some(Key::Waiting | Key::Failed)
                        )
                    });
                    if sessions.is_empty() {
                        return None;
                    }
                    sort_sessions(sessions, |id| live[&id].saved_id());
                    sessions.sort_by_key(|item| {
                        self.session_status(&item.target, live) != Some(Key::Waiting)
                    });
                    return Some(group);
                }
                let saved = self.saved.get(root).into_iter().flat_map(|history| {
                    saved_rows(
                        history,
                        &self.pins,
                        &live_ids,
                        &self.removed,
                        &self.parents,
                        limit,
                    )
                });
                for (id, item) in saved {
                    add_saved(
                        id,
                        item.custom_title.as_ref().unwrap_or(&item.title),
                        item.modified,
                    );
                }
                // A recent child may have a parent far outside the current page.
                if search.is_none()
                    && let Some(history) = self.saved.get(root)
                {
                    self.include_related(sessions, live, root, history);
                }
                sort_sessions(sessions, |id| live[&id].saved_id());
                if sessions.is_empty() && !folder_match {
                    return None;
                }
                group.expanded &= !sessions.is_empty();
                Some(group)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Group, Item, Pins, SearchTarget, Target, result_at, runtime, saved_rows};
    use std::collections::HashSet;
    use std::time::{Duration, SystemTime};

    #[test]
    fn search_scroll_counts_headers_and_empty_workspace_actions() {
        let folder = |name: &'static str, ids: &[&'static str]| Group {
            name: name.into(),
            root: name.into(),
            expanded: true,
            sessions: ids
                .iter()
                .map(|&id| {
                    std::rc::Rc::new(Item {
                        target: Target::Saved(name.into(), id.into()),
                        title: id.into(),
                        pinned: false,
                        modified: None,
                    })
                })
                .collect(),
        };
        let groups = [
            folder("first", &["a", "b"]),
            folder("empty", &[]),
            folder("last", &["c"]),
        ];
        for (index, expected) in [1, 2, 3, 5].into_iter().enumerate() {
            let (row, group, local) = result_at(&groups, index).unwrap();
            assert_eq!(row, expected);
            let target = group.result_target(local);
            if index == 2 {
                assert!(target == SearchTarget::NewSession("empty".into()));
            }
            assert_eq!(group.result_position(&target), Some(local));
        }
        assert!(result_at(&groups, 4).is_none());
    }

    #[test]
    fn history_pages_keep_pins_and_skip_live_and_deleted_rows_before_counting() {
        let mut history =
            runtime::SessionHistory::from(["b", "c", "a", "d", "e", "f", "g", "h"].map(|id| {
                (
                    id.into(),
                    runtime::SavedSession {
                        custom_title: None,
                        title: id.into(),
                        modified: SystemTime::UNIX_EPOCH
                            + Duration::from_secs(u64::from(id == "c")),
                    },
                )
            }));
        history.sort_unstable_by(runtime::SavedSession::newest_first);
        let live = HashSet::from(["a"]);
        let removed = HashSet::from(["b".to_owned()]);
        let mut pins = Pins::default();
        pins.saved.extend(["a".into(), "h".into()]);
        let parents = Default::default();
        let ids = |pins: &Pins, limit| {
            saved_rows(&history, pins, &live, &removed, &parents, limit)
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>()
        };
        // Two visible rows plus a lookahead for the next page.
        assert_eq!(ids(&pins, Some(2)), ["h", "c", "d"]);
        assert_eq!(ids(&pins, Some(4)), ["h", "c", "d", "e", "f"]);
        assert_eq!(ids(&Pins::default(), Some(2)), ["c", "d", "e"]);
        // Search sees every candidate. It sorts the matches with live rows.
        assert_eq!(ids(&pins, None), ["c", "d", "e", "f", "g", "h"]);
        // Pin order follows history, including timestamp ties. Pins from
        // other workspaces and deleted sessions never consume page slots.
        pins.saved
            .extend(["e".into(), "b".into(), "c".into(), "other".into()]);
        assert_eq!(ids(&pins, Some(3)), ["c", "e", "h", "d"]);
    }
}
