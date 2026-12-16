use super::{
    sessions::{Group, Item, Pins, Target, sort_chats},
    *,
};
use std::{
    cell::OnceCell,
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

#[derive(PartialEq, Eq)]
pub(super) enum SearchTarget {
    Chat(Target),
    NewChat(PathBuf),
}

impl SearchTarget {
    pub fn matches(&self, target: &Target) -> bool {
        matches!(self, Self::Chat(t) if t == target)
    }
}

pub(super) struct Sidebar {
    saved: runtime::ProjectHistory,
    // Hide deleted sessions even when an older history scan finishes later.
    removed: HashSet<String>,
    recent: Vec<PathBuf>,
    expanded: HashSet<PathBuf>,
    pins: Pins,
    groups: OnceCell<Vec<Group>>,
    pub session_limits: HashMap<PathBuf, usize>,
    pub search_target: Option<SearchTarget>,
    pub tree_scroll: ScrollHandle,
    pub filtering: bool,
    pub search: Entity<Field>,
    pub open: bool,
}
pub(super) fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl Sidebar {
    pub fn new(cx: &mut Context<Desktop>) -> Self {
        let search = Field::new(Key::Search, false, cx);
        cx.observe(&search, |s, _, cx| {
            s.sidebar.invalidate();
            s.sidebar.search_target = None;
            s.sidebar.tree_scroll.set_offset(Point::default());
            cx.notify()
        })
        .detach();
        Self {
            search,
            open: true,
            filtering: false,
            recent: vec![],
            saved: Default::default(),
            removed: Default::default(),
            expanded: Default::default(),
            pins: Pins::load(),
            groups: Default::default(),
            session_limits: Default::default(),
            search_target: None,
            tree_scroll: ScrollHandle::new(),
        }
    }
    pub fn invalidate(&mut self) {
        self.groups.take();
    }
    pub fn timestamps_visible(&self) -> bool {
        self.open && (!self.expanded.is_empty() || self.filtering)
    }
    pub fn merge_recent(&mut self, roots: Vec<PathBuf>) -> Vec<PathBuf> {
        self.invalidate();
        for root in roots {
            if !self.recent.contains(&root) {
                self.recent.push(root)
            }
        }
        self.recent.clone()
    }
    pub fn activate(&mut self, root: &PathBuf) -> bool {
        self.invalidate();
        self.expanded.insert(root.clone());
        if self.recent.contains(root) {
            return false;
        }
        self.recent.insert(0, root.clone());
        true
    }
    pub fn contains(&self, root: &PathBuf) -> bool {
        self.recent.contains(root)
    }
    pub fn toggle_folder(&mut self, root: &Path, searching: bool) -> bool {
        self.invalidate();
        if searching || !self.expanded.remove(root) {
            self.expanded.insert(root.to_owned());
            true
        } else {
            self.session_limits.remove(root);
            false
        }
    }
    pub fn history(&self, root: &Path) -> Option<&Vec<runtime::SavedChat>> {
        self.saved.get(root)
    }
    pub fn update_history(&mut self, entries: runtime::ProjectHistory) {
        self.invalidate();
        self.saved.extend(entries);
    }
    pub fn remember(&mut self, root: PathBuf, item: runtime::SavedChat) {
        self.invalidate();
        let entries = self.saved.entry(root).or_default();
        entries.retain(|entry| entry.id != item.id);
        entries.push(item);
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
        self.invalidate();
        if let Some(entries) = self.saved.get_mut(root) {
            entries.retain(|e| e.id != id);
        }
        self.pins.saved.remove(id)
    }
    pub fn forget_project(&mut self, root: &Path, ids: Vec<String>) {
        self.invalidate();
        self.saved.remove(root);
        self.expanded.remove(root);
        self.session_limits.remove(root);
        self.recent.retain(|p| p != root);
        for id in ids {
            self.pins.saved.remove(&id);
            self.removed.insert(id);
        }
    }
    pub fn saved_pins(&self) -> runtime::Preference {
        runtime::Preference::Pins(self.pins.saved.clone())
    }
    pub fn draft_pinned(&self, id: ChatId) -> bool {
        self.pins.drafts.contains(&id)
    }
    pub fn remove_chat(&mut self, id: ChatId) {
        self.invalidate();
        self.pins.drafts.remove(&id);
    }
    pub fn promote(&mut self, id: ChatId, key: Option<&str>) -> bool {
        let changed = self.pins.promote(id, key);
        if changed {
            self.invalidate();
        }
        changed
    }
    pub fn toggle_pin(&mut self, target: &Target, live: &BTreeMap<ChatId, Chat>) -> bool {
        self.invalidate();
        let id = match target {
            Target::Saved(_, key) => key,
            Target::Live(chat) => {
                let Some(c) = live.get(chat) else {
                    return false;
                };
                let Some(key) = &c.frame.levels.session.id else {
                    if !self.pins.drafts.remove(chat) {
                        self.pins.drafts.insert(*chat);
                    }
                    return false;
                };
                key
            }
        };
        if !self.pins.saved.remove(id) {
            self.pins.saved.insert(id.clone());
        }
        true
    }
    // Status, selection and relative timestamps are rendered from live state.
    // Streaming text alone does not change project membership or titles.
    pub(super) fn groups(&self, live: &BTreeMap<ChatId, Chat>, lang: Locale, cx: &App) -> &[Group] {
        self.groups
            .get_or_init(|| self.build_groups(live, lang, cx))
    }
    // Search reveals matches without modifying the user's expanded folders.
    fn build_groups(&self, live: &BTreeMap<ChatId, Chat>, lang: Locale, cx: &App) -> Vec<Group> {
        let query = self.search.read(cx).text.trim().to_lowercase();
        let live_ids: std::collections::HashSet<_> = live
            .values()
            .filter_map(|c| c.frame.levels.session.id.as_deref())
            .collect();
        let mut counts = HashMap::new();
        for path in &self.recent {
            *counts.entry(path.file_name()).or_insert(0usize) += 1;
        }
        self.recent
            .iter()
            .filter_map(|root| {
                let mut label = name(root);
                if counts[&root.file_name()] > 1 {
                    label = root.display().to_string();
                }
                let expanded = self.expanded.contains(root) || !query.is_empty();
                let folder_match = query.is_empty() || label.to_lowercase().contains(&query);
                let mut chats = vec![];
                if expanded {
                    for (&i, c) in live.iter().rev().filter(|(_, c)| &c.root == root) {
                        let title = c.title(lang);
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
                            && !self.removed.contains(&item.id)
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
                    live[&id].frame.levels.session.id.as_deref()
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
}
