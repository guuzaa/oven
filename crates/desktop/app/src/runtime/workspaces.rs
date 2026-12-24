use oven_app::{dirs, session};
use std::{collections::HashMap, path::PathBuf, time::SystemTime};
pub struct SavedSession {
    pub title: String,
    pub custom_title: Option<String>,
    pub modified: SystemTime,
}
impl SavedSession {
    // Match the sidebar's tie breaker when a live session replaces its saved row.
    pub fn newest_first<K: Ord>(
        id: &K,
        row: &Self,
        other_id: &K,
        other: &Self,
    ) -> std::cmp::Ordering {
        other
            .modified
            .cmp(&row.modified)
            .then_with(|| id.cmp(other_id))
    }
}
// Insertion order is display order. The ID index also lets the sidebar
// locate a handful of old pins without scanning every workspace's history.
pub type SessionHistory = indexmap::IndexMap<String, SavedSession>;
pub type WorkspaceHistory = HashMap<PathBuf, SessionHistory>;

// Scan the shared sessions directory once for the entire tree, without opening
// a workspace or starting any of its integrations.
pub async fn saved(roots: &[PathBuf]) -> anyhow::Result<WorkspaceHistory> {
    let mut found: WorkspaceHistory = roots
        .iter()
        .map(|root| (root.clone(), SessionHistory::new()))
        .collect();
    let Some(dir) = dirs::sessions_dir() else {
        return Ok(found);
    };
    // Session metadata uses canonical paths (including the Windows verbatim
    // prefix). Keep the caller's paths as sidebar keys, even for aliases.
    let mut groups = HashMap::new();
    for (root, entries) in &mut found {
        let canonical = tokio::fs::canonicalize(root)
            .await
            .unwrap_or_else(|_| root.clone());
        groups
            .entry(canonical)
            .or_insert_with(Vec::new)
            .push(entries);
    }
    let keys: Vec<_> = groups.keys().cloned().collect();
    for summary in session::summaries(&dir, &keys).await? {
        if let Some(aliases) = groups.get_mut(&summary.root) {
            for entries in aliases {
                entries.insert(
                    summary.id.clone(),
                    SavedSession {
                        custom_title: summary.title.clone(),
                        title: crate::model::session_title(&summary.first_user_text),
                        modified: summary.modified,
                    },
                );
            }
        }
    }
    for entries in found.values_mut() {
        entries.sort_unstable_by(SavedSession::newest_first);
    }
    Ok(found)
}

/// The CLI records one last session per canonical workspace. Inspect only
/// metadata here, never load a workspace's integrations until it is selected.
async fn session_roots() -> Vec<std::path::PathBuf> {
    let Some(dir) = dirs::sessions_dir() else {
        return vec![];
    };
    let Ok(index) = session::load_recent(&dir).await else {
        return vec![];
    };
    tokio::task::spawn_blocking(move || {
        let mut paths = vec![];
        for (root, id) in index {
            let Ok(path) = session::Session::file_path(&dir, &id) else {
                continue;
            };
            if let Ok(meta) = path.metadata() {
                paths.push((meta.modified().ok(), PathBuf::from(root)));
            }
        }
        paths.sort_by_key(|a| std::cmp::Reverse(a.0));
        paths.into_iter().take(6).map(|(_, root)| root).collect()
    })
    .await
    .unwrap_or_default()
}

pub(super) async fn existing_session(id: String) -> Option<(String, SystemTime)> {
    let path = session::Session::file_path(&dirs::sessions_dir()?, &id).ok()?;
    let meta = tokio::fs::metadata(path).await.ok()?;
    meta.is_file()
        .then(|| (id, meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
}

fn index_path() -> std::io::Result<PathBuf> {
    dirs::config_home()
        .map(|p| p.join("desktop-projects.json"))
        .ok_or(std::io::ErrorKind::NotFound.into())
}
async fn desktop_roots() -> Vec<PathBuf> {
    let Ok(path) = index_path() else {
        return vec![];
    };
    let Ok(bytes) = tokio::fs::read(path).await else {
        return vec![];
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}
pub async fn update_recent(root: PathBuf, remember: bool) -> std::io::Result<()> {
    let path = index_path()?;
    let mut roots = desktop_roots().await;
    roots.retain(|p| p != &root);
    if remember {
        roots.insert(0, root);
    }
    roots.truncate(12);
    tokio::fs::create_dir_all(path.parent().unwrap()).await?;
    tokio::fs::write(path, serde_json::to_vec(&roots)?).await
}

pub async fn recent() -> Vec<PathBuf> {
    let mut roots = desktop_roots().await;
    // Desktop workspaces have priority and fill the sidebar before CLI entries.
    if roots.len() >= 12 {
        roots.truncate(12);
        return roots;
    }
    for root in session_roots().await {
        if !roots.contains(&root) {
            roots.push(root)
        }
    }
    roots.truncate(12);
    roots
}

// CLI history is for browsing only. Only reopen folders used by the desktop.
pub async fn startup_workspace() -> Option<PathBuf> {
    for root in desktop_roots().await {
        if root.is_absolute() && tokio::fs::metadata(&root).await.is_ok_and(|m| m.is_dir()) {
            return Some(tokio::fs::canonicalize(&root).await.unwrap_or(root));
        }
    }
    None
}
