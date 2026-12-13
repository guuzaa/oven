use super::*;
use std::{path::Path, time::SystemTime};

#[derive(Clone)]
pub(super) enum Target {
    Live(usize),
    Saved(PathBuf, String),
}

pub(super) struct Item {
    pub target: Target,
    pub title: String,
    pub modified: Option<SystemTime>,
}
pub(super) struct Group {
    pub root: PathBuf,
    pub name: String,
    pub expanded: bool,
    pub chats: Vec<Item>,
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl Desktop {
    pub(super) fn load_history(&self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        let task = self
            .workers
            .rt
            .spawn(async move { runtime::saved(&roots).await });
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = view.update(cx, |s, cx| {
                match result {
                    Ok(entries) => s.saved.extend(entries),
                    Err(e) => s.error = Some(e.to_string().into()),
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn show_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.active {
            self.chats[i].mode_cursor = None;
        }
        self.filtering = true;
        self.sidebar_open = true;
        self.refocus = false;
        self.search.read(cx).focus.clone().focus(w, cx);
        cx.notify()
    }
    pub(super) fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.filtering = false;
        if !self.search.read(cx).text.is_empty() {
            self.search.update(cx, |f, cx| f.set(String::new(), cx));
        }
    }
    // Search reveals matches without modifying the user's expanded folders.
    pub(super) fn groups(&self, cx: &App) -> Vec<Group> {
        let query = self.search.read(cx).text.trim().to_lowercase();
        let live_ids: std::collections::HashSet<_> = self
            .chats
            .iter()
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
                    for (i, c) in self
                        .chats
                        .iter()
                        .enumerate()
                        .rev()
                        .filter(|(_, c)| &c.root == root)
                    {
                        let title = c.title(self.lang);
                        if folder_match || title.to_lowercase().contains(&query) {
                            chats.push(Item {
                                target: Target::Live(i),
                                title,
                                modified: c.modified,
                            })
                        }
                    }
                    for item in self.saved.get(root).into_iter().flatten() {
                        if !live_ids.contains(item.id.as_str())
                            && (folder_match || item.title.to_lowercase().contains(&query))
                        {
                            chats.push(Item {
                                target: Target::Saved(root.clone(), item.id.clone()),
                                title: item.title.clone(),
                                modified: Some(item.modified),
                            })
                        }
                    }
                }
                if !folder_match && chats.is_empty() {
                    return None;
                }
                Some(Group {
                    root: root.clone(),
                    name: label,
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
