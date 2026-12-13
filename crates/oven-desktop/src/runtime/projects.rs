use oven_app::{dirs, session};
use std::{collections::HashMap, path::PathBuf, time::SystemTime};
pub struct SavedChat {
    pub id: String,
    pub title: String,
    pub modified: SystemTime,
}
pub type ProjectHistory = HashMap<PathBuf, Vec<SavedChat>>;

// Scan the shared sessions directory once for the entire tree, without opening
// a project or starting any of its integrations.
pub async fn saved(roots: &[PathBuf]) -> anyhow::Result<ProjectHistory> {
    let mut found: ProjectHistory = roots
        .iter()
        .map(|root| (root.clone(), Vec::new()))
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
                entries.push(SavedChat {
                    id: summary.id.clone(),
                    title: crate::model::chat_title(&summary.first_user_text),
                    modified: summary.modified,
                });
            }
        }
    }
    Ok(found)
}

pub fn tools() -> Vec<(&'static str, bool)> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let names = if cfg!(windows) {
        ["powershell.exe", "git.exe", "rg.exe"]
    } else {
        ["bash", "git", "rg"]
    };
    names
        .into_iter()
        .map(|name| {
            let found = std::env::split_paths(&path).any(|dir| dir.join(name).is_file());
            (name, found)
        })
        .collect::<Vec<_>>()
}

/// The CLI records one last session per canonical project. Inspect only
/// metadata here, never load a project's integrations until it is selected.
async fn session_roots() -> Vec<std::path::PathBuf> {
    let Some(dir) = dirs::sessions_dir() else {
        return vec![];
    };
    let Ok(index) = session::load_recent(&dir).await else {
        return vec![];
    };
    let mut paths = vec![];
    for (root, id) in index {
        let Ok(session) = session::Session::open(&dir, &id).await else {
            continue;
        };
        if let Ok(meta) = tokio::fs::metadata(session.path()).await {
            paths.push((meta.modified().ok(), std::path::PathBuf::from(root)));
        }
    }
    paths.sort_by_key(|a| std::cmp::Reverse(a.0));
    paths.into_iter().take(6).map(|(_, root)| root).collect()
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
pub async fn remember(root: PathBuf) -> std::io::Result<()> {
    let path = index_path()?;
    let mut roots = desktop_roots().await;
    roots.retain(|p| p != &root);
    roots.insert(0, root);
    roots.truncate(12);
    tokio::fs::create_dir_all(path.parent().unwrap()).await?;
    tokio::fs::write(path, serde_json::to_vec(&roots)?).await
}

pub async fn recent() -> Vec<PathBuf> {
    let mut roots = desktop_roots().await;
    for root in session_roots().await {
        if !roots.contains(&root) {
            roots.push(root)
        }
    }
    roots.truncate(12);
    roots
}
