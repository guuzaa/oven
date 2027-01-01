mod actions;
mod branch;
mod connection;
mod editor;
mod navigation;
mod notifications;
mod open;
mod side;
pub(super) mod sidebar;

use super::{Desktop, Field, Key, runtime};
use crate::i18n::error::describe;
use actions::Pins;
pub(super) use editor::Editor;
use gpui::{App, Context, SharedString, Window};
pub(super) use open::OpenRequest;
use std::{cmp::Reverse, collections::HashMap, path::PathBuf, rc::Rc, time::SystemTime};
use tokio::sync::oneshot;

const MAX_LIVE_CHATS: usize = 5;
const INACTIVE_HISTORY_BYTES: usize = 8 * 1024 * 1024;
// Allow one direct parent to carry a small amount of message metadata
// beyond the shared budget while the user is reading its side chat.
const PARENT_HEADROOM: usize = 1024 * 1024;

fn history_charge(bytes: usize, direct_parent: bool) -> usize {
    if direct_parent && bytes <= INACTIVE_HISTORY_BYTES + PARENT_HEADROOM {
        bytes.min(INACTIVE_HISTORY_BYTES)
    } else {
        bytes
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct LocalSessionId(u64);

#[derive(Default)]
pub(super) struct Navigation {
    pub(in crate::desktop) popup: Option<side::Popup>,
    next: u64,
    // Oldest first. This order is independent of sidebar modification times.
    usage: Vec<LocalSessionId>,
    closing: HashMap<String, oneshot::Receiver<()>>,
    pending: Option<LocalSessionId>,
    waiting: Option<Box<(LocalSessionId, OpenRequest)>>,
    pub starting: bool,
    // Reuse in-flight opens for the same saved session (one writer per session).
    opening: HashMap<String, LocalSessionId>,
}

impl Navigation {
    pub fn touch(&mut self, id: LocalSessionId) {
        self.usage.retain(|entry| *entry != id);
        self.usage.push(id);
    }

    pub fn most_recent(
        &self,
        mut matches: impl FnMut(LocalSessionId) -> bool,
    ) -> Option<LocalSessionId> {
        self.usage.iter().rev().copied().find(|id| matches(*id))
    }

    fn evict(
        &mut self,
        mut eligible: impl FnMut(LocalSessionId) -> Option<usize>,
    ) -> Option<LocalSessionId> {
        // Protected sessions cannot be reclaimed. Charging them to the budget
        // would evict every small composer while a large draft remains open.
        let (_, inactive) = self.usage.split_last()?;
        let mut bytes = 0usize;
        let mut oldest = None;
        for (index, &id) in inactive.iter().enumerate() {
            let Some(cost) = eligible(id) else { continue };
            if self.usage.len() > MAX_LIVE_CHATS {
                return Some(self.usage.remove(index));
            }
            if cost > 0 {
                oldest.get_or_insert(index);
                bytes = bytes.saturating_add(cost);
            }
        }
        if bytes <= INACTIVE_HISTORY_BYTES {
            return None;
        }
        Some(self.usage.remove(oldest?))
    }

    pub fn track_shutdown(&mut self, saved: Option<String>, done: oneshot::Receiver<()>) {
        self.closing
            .retain(|_, rx| matches!(rx.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
        if let Some(id) = saved {
            self.closing.insert(id, done);
        }
    }

    pub fn take_shutdown(&mut self, saved: Option<&str>) -> Option<oneshot::Receiver<()>> {
        self.closing.remove(saved?)
    }

    pub fn begin_startup(&mut self) -> LocalSessionId {
        let id = self.begin(None).unwrap();
        self.starting = true;
        id
    }

    pub fn begin(&mut self, saved: Option<&str>) -> Option<LocalSessionId> {
        self.waiting = None;
        self.starting = false;
        if let Some(&id) = saved.and_then(|key| self.opening.get(key)) {
            self.pending = Some(id);
            return None;
        }
        self.next += 1;
        let id = LocalSessionId(self.next);
        self.pending = Some(id);
        if let Some(key) = saved {
            self.opening.insert(key.to_owned(), id);
        }
        Some(id)
    }
    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }
    pub fn cancel(&mut self) {
        self.waiting = None;
        self.pending = None;
        self.starting = false;
    }
    pub fn finish(&mut self, id: LocalSessionId, saved: Option<&str>) -> bool {
        if let Some(key) = saved
            && self.opening.get(key) == Some(&id)
        {
            self.opening.remove(key);
        }
        if self.pending != Some(id) {
            return false;
        }
        self.cancel();
        true
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Target {
    Live(LocalSessionId),
    Saved(PathBuf, String),
}

impl Target {
    pub(super) fn saved_id<'a, 'b: 'a>(
        &'a self,
        live_id: impl FnOnce(LocalSessionId) -> Option<&'b str>,
    ) -> Option<&'a str> {
        match self {
            Self::Saved(_, id) => Some(id),
            Self::Live(id) => live_id(*id),
        }
    }
}

pub(super) struct Item {
    pub target: Target,
    pub title: SharedString,
    pub pinned: bool,
    pub modified: Option<SystemTime>,
}
pub(super) struct Group {
    pub root: PathBuf,
    pub name: SharedString,
    pub expanded: bool,
    pub sessions: Vec<Rc<Item>>,
}

// Use the persistent ID to break timestamp ties so opening a saved item
// cannot move it relative to another session with the same modification time.
fn sort_sessions<'a>(items: &mut [Rc<Item>], saved_id: impl Fn(LocalSessionId) -> Option<&'a str>) {
    items.sort_by(|a, b| {
        Reverse((a.pinned, a.modified))
            .cmp(&Reverse((b.pinned, b.modified)))
            .then_with(|| {
                a.target
                    .saved_id(&saved_id)
                    .cmp(&b.target.saved_id(&saved_id))
            })
    });
}

impl Desktop {
    // A live session may already have an ID before its first write.
    fn live_session_id(&self, saved: &str) -> Option<LocalSessionId> {
        self.sessions.iter().find_map(|(&id, session)| {
            (session.frame.levels.session.id.as_deref() == Some(saved)).then_some(id)
        })
    }

    pub(super) fn trim_sessions(&mut self, cx: &App) {
        // Keep other workspaces available for workspace navigation and deletion fallback.
        // Retry on frame updates in case a startup command was still pending.
        let side = self.side_id();
        let waiting = self.navigation.waiting.as_ref().map(|w| w.0);
        self.navigation.usage.retain(|&id| {
            if self.active == Some(id) || side == Some(id) || waiting == Some(id) {
                return true;
            }
            let session = &self.sessions[&id];
            if self
                .active
                .is_none_or(|current| self.sessions[&current].root != session.root)
                || self.sidebar.draft_pinned(id)
                || !self.sidebar.unused_composer(session, cx)
            {
                return true;
            }
            self.sidebar.remove_session(id);
            self.sessions.remove(&id);
            false
        });

        let parent = self
            .active
            .and_then(|active| self.sidebar.parent(&Target::Live(active), &self.sessions))
            .and_then(|key| self.live_session_id(key));
        while let Some(id) = self.navigation.evict(|id| {
            let session = &self.sessions[&id];
            (self.active != Some(id)
                && side != Some(id)
                && waiting != Some(id)
                && !self.sidebar.draft_pinned(id)
                && self.sidebar.can_evict(session, cx))
            .then_some(history_charge(
                session.frame.history.cache_bytes,
                parent == Some(id),
            ))
        }) {
            let session = self.sessions.remove(&id).unwrap();
            self.sidebar.remove_session(id);
            let saved = session.saved_id().map(str::to_owned);
            // Keep the sidebar entry available even during asynchronous shutdown.
            if let (Some(key), Some(modified)) = (&saved, session.modified)
                && !session.frame.history.blocks.is_empty()
            {
                self.sidebar.remember(
                    session.root.clone(),
                    key.clone(),
                    runtime::SavedSession {
                        modified,
                        title: session.default_title(self.lang),
                        custom_title: session.frame.levels.session.title.clone(),
                    },
                );
            }
            drop(session.tx);
            self.navigation.track_shutdown(saved, session.done);
        }
    }

    pub(super) fn load_history(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        if roots.is_empty() {
            return;
        }
        let scan = self.sidebar.begin_scan();
        let task = self
            .workers
            .rt
            .spawn(async move { runtime::saved(&roots).await });
        Self::on_result(task, cx, move |s, result, cx| match result {
            Ok(entries) => {
                s.sidebar.finish_scan(scan, entries);
                s.sync_saved_sessions(cx);
            }
            Err(e) => s.error = Some(describe(Key::HistoryFailed, e).into()),
        });
    }
    // A new overlay replaces transient controls, but may itself be opened
    // from search (e.g. renaming a result should return to the same query).
    pub(super) fn dismiss_transient_controls(&mut self) {
        self.app_menu = None;
        self.menu = None;
        self.dismiss_side(None);
        if let Some(session) = self.active_session_mut() {
            session.close_pickers();
            session.reading.hide_popup();
        }
    }

    pub(super) fn show_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_transient_controls();
        self.remember_workbench_focus(w, cx);
        self.navigation.cancel();
        self.sidebar.filtering = true;
        self.sidebar.open = true;
        self.refocus = false;
        self.sidebar.search.read(cx).focus.clone().focus(w, cx);
        cx.notify()
    }
    pub(super) fn set_search_scope(&mut self, scope: Key, cx: &mut Context<Self>) {
        self.sidebar.reset_results();
        if self.sidebar.scope == scope {
            return;
        }
        self.sidebar.scope = scope;
        let hint = match scope {
            Key::MenuSession => Key::SearchTitles,
            Key::QuickActions => Key::SearchActions,
            Key::Attention => Key::SearchAttention,
            _ => Key::SearchAll,
        };
        self.sidebar.search.update(cx, |f, cx| f.set_hint(hint, cx));
        cx.notify();
    }

    pub(super) fn clear_search(&mut self, cx: &mut Context<Self>) {
        if self.sidebar.filtering {
            self.sidebar.open = cx.global::<runtime::preferences::Layout>().sidebar_open;
        }
        self.sidebar.filtering = false;
        self.set_search_scope(Key::NoteAll, cx);
        if !self.sidebar.search.read(cx).text.is_empty() {
            self.sidebar.search.update(cx, Field::clear);
        }
    }
    pub(super) fn dismiss_search(&mut self, w: &Window, cx: &mut Context<Self>) {
        if !self.sidebar.filtering {
            return;
        }
        if self.sidebar.search.read(cx).focus.is_focused(w) {
            self.refocus = true;
        } else {
            // Search can stay visible while the user moves to another field.
            self.workbench_return = None;
        }
        self.clear_search(cx);
        cx.notify();
    }
    pub(super) fn sync_search_target(&mut self, cx: &App) {
        use sidebar::SearchTarget;
        if !self.sidebar.filtering || self.sidebar.search_target.is_some() {
            return;
        }
        let field = self.sidebar.search.read(cx);
        if field.text.trim().is_empty() || field.composing() {
            return;
        }
        // Keep Enter bound to the row we show even if a background reply reorders the list.
        self.sidebar.search_target = self
            .search_actions(cx)
            .first()
            .copied()
            .map(SearchTarget::Action)
            .or_else(|| {
                self.sidebar
                    .results(&self.sessions, self.lang, cx)
                    .first()
                    .map(|group| group.result_target(0))
            });
    }

    pub(super) fn search_actions(&self, cx: &App) -> Vec<Key> {
        let query = self.sidebar.search.read(cx).text.trim().to_lowercase();
        [Key::New, Key::Open]
            .into_iter()
            .filter(|key| {
                matches!(self.sidebar.scope, Key::NoteAll | Key::QuickActions)
                    && (*key != Key::New || self.active.is_some())
                    && {
                        let label = self.lang.get(*key).to_lowercase();
                        query.split_whitespace().all(|word| label.contains(word))
                    }
            })
            .collect()
    }
    pub(super) fn run_search_action(&mut self, key: Key, w: &Window, cx: &mut Context<Self>) {
        self.dismiss_search(w, cx);
        if key == Key::New
            && let Some(id) = self.active
        {
            self.open(self.sessions[&id].root.clone(), None, cx);
        } else {
            self.choose(cx);
        }
    }

    pub(super) fn groups(&self, cx: &App) -> &[Group] {
        self.sidebar.groups(&self.sessions, self.lang, cx)
    }

    pub(super) fn select_session(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Live(i) => self.open_live(i, cx),
            Target::Saved(path, id) => self.open(path, Some(id), cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Item, LocalSessionId, Navigation, Target, sort_sessions};
    use std::{
        rc::Rc,
        time::{Duration, SystemTime},
    };

    #[test]
    fn least_recently_used_is_evicted_across_projects() {
        let mut nav = Navigation::default();
        for n in 1..=5 {
            nav.touch(LocalSessionId(n));
        }
        assert_eq!(nav.evict(|_| Some(0)), None);
        nav.touch(LocalSessionId(1));
        nav.touch(LocalSessionId(6));
        assert_eq!(nav.evict(|_| Some(0)), Some(LocalSessionId(2)));
        assert_eq!(nav.most_recent(|id| id.0 <= 3), Some(LocalSessionId(1)));
        assert_eq!(nav.evict(|_| Some(0)), None);
    }

    #[test]
    fn eviction_skips_protected_sessions_and_retries_when_idle() {
        let mut nav = Navigation::default();
        for n in 1..=7 {
            nav.touch(LocalSessionId(n));
        }
        assert_eq!(
            nav.evict(|id| (id.0 == 7).then_some(0)),
            None,
            "active session stays open"
        );
        assert_eq!(
            nav.evict(|id| (id.0 >= 3).then_some(0)),
            Some(LocalSessionId(3))
        );
        assert_eq!(nav.evict(|_| Some(0)), Some(LocalSessionId(1)));
        assert_eq!(nav.evict(|_| Some(0)), None);
    }

    #[test]
    fn only_an_active_side_chats_parent_gets_bounded_headroom() {
        use super::{INACTIVE_HISTORY_BYTES, PARENT_HEADROOM, history_charge};
        let mut nav = Navigation::default();
        let parent = LocalSessionId(1);
        let child = LocalSessionId(2);
        nav.touch(parent);
        nav.touch(child);
        let limit = INACTIVE_HISTORY_BYTES + PARENT_HEADROOM;
        assert_eq!(nav.evict(|_| Some(history_charge(limit, true))), None);
        assert_eq!(
            nav.evict(|_| Some(history_charge(limit, false))),
            Some(parent)
        );
        nav.touch(parent);
        nav.touch(child);
        assert_eq!(
            nav.evict(|_| Some(history_charge(limit + 1, true))),
            Some(parent)
        );
        assert_eq!(history_charge(1024, true), 1024);
    }

    #[test]
    fn inactive_history_budget_reclaims_only_eligible_lru_rows() {
        let mut nav = Navigation::default();
        for n in 1..=5 {
            nav.touch(LocalSessionId(n));
        }
        let cost = |id: LocalSessionId| match id.0 {
            1 => None, // pinned or unsaved draft
            2 => Some(0),
            3 => Some(1),
            4 => Some(super::INACTIVE_HISTORY_BYTES),
            _ => panic!("never evict the active session"),
        };
        assert_eq!(nav.evict(cost), Some(LocalSessionId(3)));
        assert_eq!(nav.evict(cost), None);
        assert_eq!(
            nav.usage,
            [
                LocalSessionId(1),
                LocalSessionId(2),
                LocalSessionId(4),
                LocalSessionId(5)
            ]
        );
        assert_eq!(
            nav.evict(|id| (id.0 == 1).then_some(usize::MAX)),
            Some(LocalSessionId(1))
        );
    }

    #[test]
    fn pins_group_live_and_saved_sessions_without_changing_dates() {
        let mut rows =
            [("live", true, 2), ("old", true, 1), ("new", false, 3)].map(|(id, pinned, secs)| {
                Rc::new(Item {
                    target: if id == "live" {
                        Target::Live(LocalSessionId(1))
                    } else {
                        Target::Saved(Default::default(), id.into())
                    },
                    title: id.into(),
                    pinned,
                    modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
                })
            });
        sort_sessions(&mut rows, |_| Some("live"));
        assert_eq!(
            rows.each_ref().map(|r| r.title.as_str()),
            ["live", "old", "new"]
        );
        Rc::get_mut(&mut rows[0]).unwrap().pinned = false;
        sort_sessions(&mut rows, |_| Some("live"));
        assert_eq!(
            rows.each_ref().map(|r| r.title.as_str()),
            ["old", "new", "live"]
        );
    }

    #[test]
    fn opening_an_old_session_preserves_order_even_with_equal_times() {
        let item = |target, title: &'static str, secs| {
            Rc::new(Item {
                target,
                pinned: false,
                title: title.into(),
                modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
            })
        };
        let saved = |id: &str| Target::Saved(Default::default(), id.into());
        let live = Target::Live(LocalSessionId(1));
        for target in [saved("b"), live.clone()] {
            let mut rows = vec![
                item(target, "b", 10),
                item(saved("a"), "a", 10),
                item(saved("c"), "c", 20),
            ];
            sort_sessions(&mut rows, |_| Some("b"));
            assert_eq!(
                rows.iter()
                    .map(|row| row.title.as_str())
                    .collect::<Vec<_>>(),
                ["c", "a", "b"]
            );
        }
        let mut rows = vec![item(saved("c"), "c", 20), item(live, "b", 30)];
        sort_sessions(&mut rows, |_| Some("b"));
        assert_eq!(rows[0].title.as_str(), "b");
    }

    #[test]
    fn immediate_reopen_waits_for_the_matching_writer() {
        let mut nav = Navigation::default();
        let (tx, done) = tokio::sync::oneshot::channel();
        nav.track_shutdown(Some("a".into()), done);
        assert!(nav.take_shutdown(Some("b")).is_none());
        let mut prior = nav.take_shutdown(Some("a")).unwrap();
        assert!(matches!(
            prior.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        tx.send(()).unwrap();
        assert_eq!(prior.try_recv(), Ok(()));
        assert!(nav.take_shutdown(Some("a")).is_none());
    }

    #[test]
    fn latest_navigation_wins_in_either_completion_order() {
        for newer_first in [true, false] {
            let mut nav = Navigation::default();
            let a = nav.begin(Some("a")).unwrap();
            let b = nav.begin(Some("b")).unwrap();
            if newer_first {
                assert!(nav.finish(b, Some("b")));
                assert!(!nav.finish(a, Some("a")));
            } else {
                assert!(!nav.finish(a, Some("a")));
                assert!(nav.loading());
                assert!(nav.finish(b, Some("b")));
            }
            assert!(!nav.loading());
            assert!(nav.opening.is_empty());
        }
    }

    #[test]
    fn cancelled_open_cannot_reactivate_or_reuse_a_session_id() {
        let mut nav = Navigation::default();
        let first = nav.begin(None).unwrap();
        nav.cancel();
        assert!(!nav.finish(first, None));
        let next = nav.begin(None).unwrap();
        assert_ne!(first, next);
        assert!(nav.finish(next, None));
    }

    #[test]
    fn reselecting_in_flight_session_reuses_its_writer() {
        let mut nav = Navigation::default();
        let a = nav.begin(Some("a")).unwrap();
        let b = nav.begin(None).unwrap();
        assert_eq!(nav.begin(Some("a")), None);
        assert!(!nav.finish(b, None));
        assert!(nav.finish(a, Some("a")));
        assert_ne!(nav.begin(Some("a")).unwrap(), a);
    }
}
