use oven_app::{dirs, session};
use oven_llm::Role;
use oven_proto::Record;
use std::path::Path;
use tokio::io::{AsyncBufReadExt, BufReader};
pub async fn saved(root: &Path) -> anyhow::Result<Vec<(String, String)>> {
    let Some(dir) = dirs::sessions_dir() else {
        return Ok(vec![]);
    };
    if !dir.is_dir() {
        return Ok(vec![]);
    }
    let root = session::canonical_root(root);
    let mut entries = tokio::fs::read_dir(&dir).await?;
    let mut found = vec![];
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
        let mut matches_root = false;
        while let Ok(Some(line)) = lines.next_line().await {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Record>(&line) {
                Ok(Record::SessionMeta(m)) if m.working_dir.as_ref() == Some(&root) => {
                    matches_root = true
                }
                Ok(Record::Message { message, .. })
                    if matches_root && message.role == Role::User =>
                {
                    found.push((id.to_owned(), message.text().chars().take(64).collect()));
                    break;
                }
                _ if !matches_root => continue 'entries,
                _ => {}
            }
        }
    }
    found.sort_unstable_by(|a, b| b.0.cmp(&a.0));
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

use std::path::PathBuf;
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
