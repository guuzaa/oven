use oven_app::{dirs, session};
use oven_llm::Role;
use oven_proto::Record;
use std::{collections::HashMap, path::PathBuf, time::SystemTime};
use tokio::io::{AsyncBufReadExt, BufReader};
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
    if roots.is_empty() || !dir.is_dir() {
        return Ok(found);
    }
    let mut entries = tokio::fs::read_dir(&dir).await?;

    'entries: while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        if path.extension().is_none_or(|x| x != "jsonl") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        // Only inspect the meta and first user record, even for large transcripts.
        if !entry.file_type().await?.is_file() {
            continue;
        }
        let Ok(file) = tokio::fs::File::open(&path).await else {
            continue;
        };
        let mut lines = BufReader::new(file).lines();
        let mut project = None;
        while let Ok(Some(line)) = lines.next_line().await {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Record>(&line) {
                Ok(Record::SessionMeta(m)) => {
                    project = m
                        .working_dir
                        .map(PathBuf::from)
                        .filter(|root| found.contains_key(root));
                    if project.is_none() {
                        continue 'entries;
                    }
                }
                Ok(Record::Message { message, .. }) if message.role == Role::User => {
                    if let Some(chats) = project.as_ref().and_then(|root| found.get_mut(root)) {
                        let modified = entry
                            .metadata()
                            .await
                            .and_then(|m| m.modified())
                            .unwrap_or(SystemTime::UNIX_EPOCH);
                        chats.push(SavedChat {
                            id: id.to_owned(),
                            title: message.text().chars().take(64).collect(),
                            modified,
                        });
                    }
                    break;
                }
                _ if project.is_none() => continue 'entries,
                _ => {}
            }
        }
    }
    for entries in found.values_mut() {
        entries.sort_unstable_by_key(|c| std::cmp::Reverse(c.modified))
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
    let Ok(bytes) = tokio::fs::read(dir.join("cwd_latest.json")).await else {
        return vec![];
    };
    let Ok(index) = serde_json::from_slice::<std::collections::BTreeMap<String, String>>(&bytes)
    else {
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
