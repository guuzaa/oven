mod actions;
use super::*;
pub(super) use actions::Pins;
use std::{cmp::Reverse, collections::HashMap, path::Path, time::SystemTime};
use tokio::sync::oneshot;

const MAX_LIVE_CHATS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ChatId(u64);

#[derive(Default)]
pub(super) struct Navigation {
    next: u64,
    // Hide deletes even if a history scan started before deletion finishes later.
    pub(super) removed: std::collections::HashSet<String>,
    // Oldest first. This order is independent of sidebar modification times.
    usage: Vec<ChatId>,
    closing: HashMap<String, oneshot::Receiver<()>>,
    pending: Option<ChatId>,
    // Reuse in-flight opens for the same saved session (one writer per session).
    opening: HashMap<String, ChatId>,
}

impl Navigation {
    pub fn touch(&mut self, id: ChatId) {
        self.usage.retain(|entry| *entry != id);
        self.usage.push(id);
    }

    pub fn most_recent(&self, mut matches: impl FnMut(ChatId) -> bool) -> Option<ChatId> {
        self.usage.iter().rev().copied().find(|id| matches(*id))
    }

    fn evict(&mut self, mut eligible: impl FnMut(ChatId) -> bool) -> Option<ChatId> {
        if self.usage.len() <= MAX_LIVE_CHATS {
            return None;
        }
        // The most recently activated chat is the current one.
        let inactive = &self.usage[..self.usage.len() - 1];
        let index = inactive.iter().position(|id| eligible(*id))?;
        Some(self.usage.remove(index))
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

    pub fn begin(&mut self, saved: Option<&str>) -> Option<ChatId> {
        if let Some(&id) = saved.and_then(|key| self.opening.get(key)) {
            self.pending = Some(id);
            return None;
        }
        self.next += 1;
        let id = ChatId(self.next);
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
        self.pending = None;
    }
    pub fn finish(&mut self, id: ChatId, saved: Option<&str>) -> bool {
        if let Some(key) = saved {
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
    Live(ChatId),
    Saved(PathBuf, String),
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
    pub chats: Vec<std::rc::Rc<Item>>,
}

// Use the persistent ID to break timestamp ties so opening a saved item
// cannot move it relative to another chat with the same modification time.
fn sort_chats<'a>(items: &mut [std::rc::Rc<Item>], saved_id: impl Fn(ChatId) -> Option<&'a str>) {
    fn key<'a, 'b: 'a>(
        item: &'a Item,
        saved_id: &impl Fn(ChatId) -> Option<&'b str>,
    ) -> Option<&'a str> {
        match &item.target {
            Target::Saved(_, id) => Some(id.as_str()),
            Target::Live(id) => saved_id(*id),
        }
    }
    items.sort_by(|a, b| {
        Reverse((a.pinned, a.modified))
            .cmp(&Reverse((b.pinned, b.modified)))
            .then_with(|| key(a, &saved_id).cmp(&key(b, &saved_id)))
    });
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl Desktop {
    pub(super) fn trim_chats(&mut self, cx: &App) {
        while let Some(id) = self
            .navigation
            .evict(|id| !self.pins.drafts.contains(&id) && self.chats[&id].can_evict(cx))
        {
            let chat = self.chats.remove(&id).unwrap();
            self.groups.take();
            let saved = chat.frame.levels.session.id.clone();
            // Keep the sidebar entry available even during asynchronous shutdown.
            if let (Some(key), Some(modified)) = (&saved, chat.modified)
                && !chat.frame.history.rows.is_empty()
            {
                let entries = self.saved.entry(chat.root.clone()).or_default();
                entries.retain(|item| item.id != *key);
                entries.push(runtime::SavedChat {
                    id: key.clone(),
                    modified,
                    title: chat.title(self.lang),
                });
            }
            drop(chat.tx);
            self.navigation.track_shutdown(saved, chat.done);
        }
    }

    pub(super) fn load_history(&self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        let task = self
            .workers
            .rt
            .spawn(async move { runtime::saved(&roots).await });
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = view.update(cx, |s, cx| {
                match result {
                    Ok(entries) => {
                        s.groups.take();
                        s.saved.extend(entries)
                    }
                    Err(e) => s.error = Some(e.to_string().into()),
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn show_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.active {
            self.chats.get_mut(&i).unwrap().mode_cursor = None;
        }
        self.navigation.cancel();
        self.filtering = true;
        self.sidebar_open = true;
        self.refocus = false;
        self.search.read(cx).focus.clone().focus(w, cx);
        cx.notify()
    }
    pub(super) fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.filtering = false;
        self.search_target = None;
        if !self.search.read(cx).text.is_empty() {
            self.search.update(cx, |f, cx| f.set(String::new(), cx));
        }
    }
    // Status, selection and relative timestamps are rendered from live state.
    // Streaming text alone does not change project membership or titles.
    pub(super) fn groups(&self, cx: &App) -> &[Group] {
        self.groups.get_or_init(|| self.build_groups(cx))
    }
    // Search reveals matches without modifying the user's expanded folders.
    fn build_groups(&self, cx: &App) -> Vec<Group> {
        let query = self.search.read(cx).text.trim().to_lowercase();
        let live_ids: std::collections::HashSet<_> = self
            .chats
            .values()
            .filter_map(|c| c.frame.levels.session.id.as_deref())
            .collect();
        self.recent
            .iter()
            .filter_map(|root| {
                let mut label = name(root);
                if self
                    .recent
                    .iter()
                    .any(|p| p != root && p.file_name() == root.file_name())
                {
                    label = root.display().to_string();
                }
                let expanded = self.expanded.contains(root) || !query.is_empty();
                let folder_match = query.is_empty() || label.to_lowercase().contains(&query);
                let mut chats = vec![];
                if expanded {
                    for (&i, c) in self.chats.iter().rev().filter(|(_, c)| &c.root == root) {
                        let title = c.title(self.lang);
                        if folder_match || title.to_lowercase().contains(&query) {
                            chats.push(std::rc::Rc::new(Item {
                                target: Target::Live(i),
                                pinned: self.pins.drafts.contains(&i)
                                    || c.frame
                                        .levels
                                        .session
                                        .id
                                        .as_ref()
                                        .is_some_and(|key| self.pins.saved.contains(key)),
                                title: title.into(),
                                modified: c.modified,
                            }))
                        }
                    }
                    for item in self.saved.get(root).into_iter().flatten() {
                        if !live_ids.contains(item.id.as_str())
                            && !self.navigation.removed.contains(&item.id)
                            && (folder_match || item.title.to_lowercase().contains(&query))
                        {
                            chats.push(std::rc::Rc::new(Item {
                                target: Target::Saved(root.clone(), item.id.clone()),
                                pinned: self.pins.saved.contains(&item.id),
                                title: item.title.clone().into(),
                                modified: Some(item.modified),
                            }))
                        }
                    }
                }
                sort_chats(&mut chats, |id| {
                    self.chats[&id].frame.levels.session.id.as_deref()
                });
                if !folder_match && chats.is_empty() {
                    return None;
                }
                Some(Group {
                    root: root.clone(),
                    name: label.into(),
                    expanded,
                    chats,
                })
            })
            .collect()
    }

    pub(super) fn select_session(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Live(i) => self.activate(i, cx),
            Target::Saved(path, id) => self.open(path, Some(id), cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ChatId, Item, Navigation, Target, sort_chats};
    use std::{
        rc::Rc,
        time::{Duration, SystemTime},
    };

    #[test]
    fn least_recently_used_is_evicted_across_projects() {
        let mut nav = Navigation::default();
        for n in 1..=5 {
            nav.touch(ChatId(n));
        }
        assert_eq!(nav.evict(|_| true), None);
        nav.touch(ChatId(1));
        nav.touch(ChatId(6));
        assert_eq!(nav.evict(|_| true), Some(ChatId(2)));
        assert_eq!(nav.most_recent(|id| id.0 <= 3), Some(ChatId(1)));
        assert_eq!(nav.evict(|_| true), None);
    }

    #[test]
    fn eviction_skips_protected_chats_and_retries_when_idle() {
        let mut nav = Navigation::default();
        for n in 1..=7 {
            nav.touch(ChatId(n));
        }
        assert_eq!(nav.evict(|id| id.0 == 7), None, "active chat stays open");
        assert_eq!(nav.evict(|id| id.0 >= 3), Some(ChatId(3)));
        assert_eq!(nav.evict(|_| true), Some(ChatId(1)));
        assert_eq!(nav.evict(|_| true), None);
    }

    #[test]
    fn pins_group_live_and_saved_chats_without_changing_dates() {
        let mut rows =
            [("live", true, 2), ("old", true, 1), ("new", false, 3)].map(|(id, pinned, secs)| {
                Rc::new(Item {
                    target: if id == "live" {
                        Target::Live(ChatId(1))
                    } else {
                        Target::Saved(Default::default(), id.into())
                    },
                    title: id.into(),
                    pinned,
                    modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
                })
            });
        sort_chats(&mut rows, |_| Some("live"));
        assert_eq!(
            rows.each_ref().map(|r| r.title.as_str()),
            ["live", "old", "new"]
        );
        Rc::get_mut(&mut rows[0]).unwrap().pinned = false;
        sort_chats(&mut rows, |_| Some("live"));
        assert_eq!(
            rows.each_ref().map(|r| r.title.as_str()),
            ["old", "new", "live"]
        );
    }

    #[test]
    fn opening_an_old_chat_preserves_order_even_with_equal_times() {
        let item = |target, title: &'static str, secs| {
            Rc::new(Item {
                target,
                pinned: false,
                title: title.into(),
                modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
            })
        };
        let saved = |id: &str| Target::Saved(Default::default(), id.into());
        let live = Target::Live(ChatId(1));
        for target in [saved("b"), live.clone()] {
            let mut rows = vec![
                item(target, "b", 10),
                item(saved("a"), "a", 10),
                item(saved("c"), "c", 20),
            ];
            sort_chats(&mut rows, |_| Some("b"));
            assert_eq!(
                rows.iter()
                    .map(|row| row.title.as_str())
                    .collect::<Vec<_>>(),
                ["c", "a", "b"]
            );
        }
        let mut rows = vec![item(saved("c"), "c", 20), item(live, "b", 30)];
        sort_chats(&mut rows, |_| Some("b"));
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
    fn cancelled_open_cannot_reactivate_or_reuse_a_chat_id() {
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
