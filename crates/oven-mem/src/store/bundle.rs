//! Directory-local OKF indexes. Notes remain authoritative.
use std::{fmt::Write, io, path::Path};
use tokio::fs;
use tracing::warn;

use super::{Directory, Index, MemoryScope, MemoryStore, scan_directory};
use crate::{MemoryId, MemoryKind};

const INDEX: &str = "index.md";
const START: &str = "<!-- oven:memory-index:start -->";
const END: &str = "<!-- oven:memory-index:end -->";
const HEADER: &str = "---\nokf_version: \"0.3\"\n---\n\n";

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

// Check existing components from the chosen bundle root down. Missing
// components are created by the atomic writer for a new topic.
pub(super) async fn check_path(root: &Path, path: &Path) -> io::Result<()> {
    let mut current = root.to_owned();
    let rel = path
        .strip_prefix(root)
        .map_err(|_| invalid("invalid memory path"))?;
    for component in std::iter::once(std::ffi::OsStr::new("")).chain(rel.iter()) {
        if !component.is_empty() {
            current.push(component);
        }
        match fs::symlink_metadata(&current).await {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(invalid(format!(
                    "memory path is a symlink: {}",
                    oven_host::display_path(&current)
                )));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn inline(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if matches!(c, '[' | ']' | '<' | '>' | '*' | '_' | '~' | '`' | '\\') {
            out.push('\\');
        }
        out.push(if c.is_control() { ' ' } else { c });
    }
    out
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn listing(folder: &Directory) -> String {
    let mut groups = [String::new(), String::new(), String::new(), String::new()];
    for child in &folder.children {
        let name = leaf(child);
        let _ = writeln!(groups[0], "* [{name}]({name}/)");
    }
    for entry in &folder.notes {
        let metadata = &entry.metadata;
        let group = if !metadata.current() {
            3
        } else if entry.kind == MemoryKind::Preference {
            2
        } else {
            1
        };
        let id = leaf(entry.id.as_str());
        let title = metadata
            .title
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        let _ = write!(
            groups[group],
            "* [{}]({id}.md) - {}",
            inline(title),
            inline(&entry.description)
        );
        if group == 3 {
            let _ = write!(groups[group], " ({})", inline(metadata.status()));
        }
        groups[group].push('\n');
    }
    let mut body = format!("{START}\n");
    if folder.notes.is_empty() && folder.children.is_empty() {
        body.push_str("\n# Memories\n\nNo memories.\n");
    }
    for (section, entries) in ["Topics", "Facts", "Preferences", "Historical"]
        .into_iter()
        .zip(groups)
    {
        if !entries.is_empty() {
            let _ = write!(body, "\n# {section}\n\n{entries}");
        }
    }
    body.push('\n');
    body.push_str(END);
    body
}

// Only the delimited block belongs to Oven. Preserve frontmatter verbatim,
// including comments, and keep any hand-written text outside the block.
fn merge_index(raw: &str, block: &str) -> io::Result<String> {
    let body = if let Some((front, body)) = oven_host::split_frontmatter(raw) {
        let fields: serde_yaml::Mapping =
            serde_yaml::from_str(front).map_err(|_| invalid("invalid index.md frontmatter"))?;
        if fields.contains_key("kind") || fields.contains_key("type") {
            return Err(invalid(
                "index.md looks like a memory; rename it before indexing",
            ));
        }
        body
    } else {
        if raw.lines().next() == Some("---") {
            return Err(invalid("unclosed index.md frontmatter"));
        }
        raw
    };
    match (body.matches(START).count(), body.matches(END).count()) {
        (0, 0) => Ok(format!(
            "{raw}{}{block}\n",
            if raw.is_empty() || raw.ends_with("\n\n") {
                ""
            } else {
                "\n\n"
            }
        )),
        (1, 1)
            if body.lines().any(|line| line == START) && body.lines().any(|line| line == END) =>
        {
            let offset = raw.len() - body.len();
            let start = offset + body.find(START).unwrap();
            let end = offset + body.find(END).unwrap();
            if start >= end {
                return Err(invalid("reversed Oven markers in index.md"));
            }
            Ok(format!(
                "{}{block}{}",
                &raw[..start],
                &raw[end + END.len()..]
            ))
        }
        _ => Err(invalid("ambiguous Oven markers in index.md")),
    }
}

async fn update_directory(root: &Path, prefix: &str, folder: &Directory) -> io::Result<()> {
    let path = root.join(prefix).join(INDEX);
    check_path(root, &path).await?;

    let prior = match fs::read_to_string(&path).await {
        Ok(raw) => Some(raw),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let initial = if prefix.is_empty() { HEADER } else { "" };
    let text = merge_index(prior.as_deref().unwrap_or(initial), &listing(folder))?;
    match prior {
        Some(old) if old == text => {}
        Some(_) => oven_host::write_atomic(&path, text).await?,
        None => oven_host::create_atomic(&path, text).await?,
    }
    Ok(())
}

impl MemoryStore {
    // A note mutation has committed. An index failure must not cause a retry of that write.
    pub(super) async fn refresh_listing(&self, scope: MemoryScope, id: &MemoryId) {
        let Ok(root) = self.scope_root(scope) else {
            return;
        };
        let mut prefix = id.directory();
        loop {
            let folder = self
                .index
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .directory(scope, prefix);
            if let Err(error) = update_directory(root, prefix, &folder).await {
                warn!(%scope,%prefix,%error,"could not refresh memory index.md");
            }
            if prefix.is_empty() {
                break;
            }
            prefix = prefix.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
    }

    /// A CLI edit changes a single file outside the store. Refresh only that ID.
    pub async fn refresh_edited(
        &self,
        scope: MemoryScope,
        id: &MemoryId,
    ) -> Result<(), crate::MemoryError> {
        let _guard = self.mutation.lock().await;
        match self.read(scope, id).await {
            Ok(memory) => {
                let path = self.path(scope, id).await?;
                self.note_written(&memory, &path).await;
            }
            Err(crate::MemoryError::NotFound { .. }) => {
                self.remove_index(scope, id).await;
                self.record_change(scope, id, None);
            }
            Err(error) => return Err(error),
        }
        self.refresh_listing(scope, id).await;
        Ok(())
    }

    /// CLI entry point. Skip the normal two-scope load before scanning the requested root.
    pub async fn rebuild_at(roots: super::MemoryRoots, scope: MemoryScope) -> io::Result<usize> {
        Self::from_index(roots, Index::default())
            .rebuild_index(scope)
            .await
    }

    pub async fn rebuild_index(&self, scope: MemoryScope) -> io::Result<usize> {
        let _guard = self.mutation.lock().await;
        let root = self.scope_root(scope).map_err(io::Error::other)?;
        fs::create_dir_all(root).await?;
        let mut fresh = Index::default();
        let mut pending = vec![String::new()];
        while let Some(prefix) = pending.pop() {
            let folder = scan_directory(root, &prefix, scope).await?;
            update_directory(root, &prefix, &folder).await?;
            fresh.ensure_folder(scope, &prefix);
            for entry in folder.notes {
                fresh.insert(entry);
            }
            pending.extend(folder.children);
        }
        let count = fresh.notes.len();
        self.index
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .replace_scope(scope, fresh);
        Ok(count)
    }
}
