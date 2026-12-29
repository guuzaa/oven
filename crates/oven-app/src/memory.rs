//! Human-facing memory operations shared by `/memory` and `oven mem`.

pub use crate::core::memory::Evidence;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use oven_mem::MemoryStore;
use oven_mem::{MAX_CATALOG_CHARS, Memory, MemoryError, MemoryId, MemoryScope, NOT_FOUND};

use crate::core::error::AppError;
use crate::core::memory::{SOURCE_LABEL, header, parse_id, parse_scope};

pub(crate) const NO_MEMORIES: &str = "no memories";
pub(crate) const MEMORY_DISABLED: &str = "memory is disabled";
pub(crate) const USAGE: &str = "usage: /memory [show <ref> | rm <ref>]";
pub(crate) const AMBIGUOUS_MEMORY: &str = "memory id is in both scopes; qualify it";
pub(crate) const REMOVED_MEMORY: &str = "removed memory";
pub(crate) const NO_EDITOR: &str = "neither VISUAL nor EDITOR is set";

const SHOW: &str = "show";
const RM: &str = "rm";
const LIST_BULLET: &str = "- ";
const CATALOG_LABEL: &str = "catalog";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MemoryAction {
    List,
    Show(MemoryRef),
    Remove(MemoryRef),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MemoryRef {
    Scoped { scope: MemoryScope, id: MemoryId },
    Bare(MemoryId),
}

pub(crate) fn parse_command(args: &str) -> Result<MemoryAction, AppError> {
    let tokens: Vec<&str> = args.split_whitespace().collect();
    match tokens.as_slice() {
        [] => Ok(MemoryAction::List),
        [SHOW, raw] => Ok(MemoryAction::Show(parse_ref(raw)?)),
        [RM, raw] => Ok(MemoryAction::Remove(parse_ref(raw)?)),
        _ => Err(AppError::Runtime(USAGE.to_owned())),
    }
}

pub(crate) fn parse_ref(raw: &str) -> Result<MemoryRef, AppError> {
    match raw.split_once('/') {
        Some((scope @ ("user" | "workspace"), id)) => Ok(MemoryRef::Scoped {
            scope: parse_scope(scope).map_err(AppError::Runtime)?,
            id: parse_id(id).map_err(AppError::Runtime)?,
        }),
        _ => Ok(MemoryRef::Bare(parse_id(raw).map_err(AppError::Runtime)?)),
    }
}

pub async fn open(root: &Path) -> Arc<MemoryStore> {
    Arc::new(MemoryStore::load(crate::dirs::memory_roots(root)).await)
}

pub async fn index_bundle(root: &Path, scope: &str) -> Result<String, AppError> {
    let scope = parse_scope(scope).map_err(AppError::Runtime)?;
    let count = MemoryStore::rebuild_at(crate::dirs::memory_roots(root), scope)
        .await
        .map_err(|e| AppError::Runtime(format!("index {scope}: {e}")))?;
    Ok(format!("indexed {count} memories in {scope}/index.md"))
}

pub async fn index_after_edit(store: &MemoryStore, raw: &str) -> Result<(), AppError> {
    let (scope, id) = resolve(store, &parse_ref(raw)?).map_err(AppError::Runtime)?;
    store
        .refresh_edited(scope, &id)
        .await
        .map_err(|e| AppError::Runtime(format!("edited memory, but index refresh failed: {e}")))?;
    Ok(())
}

pub async fn list(store: &MemoryStore) -> String {
    apply(store, MemoryAction::List).await
}

pub async fn show(store: &MemoryStore, raw: &str) -> Result<String, AppError> {
    Ok(apply(store, MemoryAction::Show(parse_ref(raw)?)).await)
}

pub async fn remove(store: &MemoryStore, raw: &str) -> Result<String, AppError> {
    Ok(apply(store, MemoryAction::Remove(parse_ref(raw)?)).await)
}

pub async fn pin(store: &MemoryStore, raw: &str, pinned: bool) -> Result<String, AppError> {
    let (scope, id) = resolve(store, &parse_ref(raw)?).map_err(AppError::Runtime)?;
    store
        .set_pin(scope, &id, pinned)
        .await
        .map_err(|e| AppError::Runtime(e.to_string()))?;
    let action = if pinned { "pinned" } else { "unpinned" };
    Ok(format!("{action} {scope}/{id}"))
}

fn age(time: std::time::SystemTime) -> u64 {
    time.elapsed().unwrap_or_default().as_secs() / 86400
}

pub async fn deprecate(
    store: &MemoryStore,
    raw: &str,
    by: Option<&str>,
) -> Result<String, AppError> {
    let (scope, id) = resolve(store, &parse_ref(raw)?).map_err(AppError::Runtime)?;
    let target = match by.map(parse_ref).transpose()? {
        Some(MemoryRef::Scoped { scope: other, .. }) if other != scope => {
            return Err(AppError::Runtime(
                MemoryError::InvalidReplacement.to_string(),
            ));
        }
        Some(MemoryRef::Scoped { id, .. } | MemoryRef::Bare(id)) => Some(id),
        None => None,
    };
    store
        .deprecate(scope, &id, target.as_ref())
        .await
        .map_err(|e| AppError::Runtime(e.to_string()))?;
    Ok(format!("deprecated {scope}/{id}"))
}

#[derive(Clone, Copy)]
enum Report {
    Stats,
    Stale(Option<u64>),
}

fn matching_entries(
    store: &MemoryStore,
    report: Report,
) -> impl Iterator<Item = oven_mem::IndexEntry> {
    store.entries().into_iter().filter(move |entry| {
        let Report::Stale(days) = report else {
            return true;
        };
        if entry.kind != oven_mem::MemoryKind::Fact || !entry.metadata.current() {
            return false;
        }
        match days {
            Some(days) => age(entry.modified) >= days,
            None if entry.metadata.legacy => age(entry.modified) >= 90,
            None => entry.metadata.due().unwrap_or(true),
        }
    })
}

pub async fn stale(
    store: &MemoryStore,
    days: Option<u64>,
    delete: bool,
) -> Result<String, AppError> {
    if !delete {
        return Ok(render_stats(store, Report::Stale(days)));
    }
    let mut lines = Vec::new();
    let mut failed = false;
    for entry in matching_entries(store, Report::Stale(days)) {
        let name = format!("{}/{}", entry.scope, entry.id);
        if entry.metadata.deadline().is_err() {
            lines.push(format!("skipped invalid stale_after: {name}"));
            continue;
        }
        lines.push(match store.forget_unchanged_fact(&entry).await {
            Ok(true) => format!("{REMOVED_MEMORY}: {name}"),
            Ok(false) => format!("skipped pinned or changed memory: {name}"),
            Err(err) => {
                failed = true;
                format!("failed to remove {name}: {err}")
            }
        });
    }
    if failed {
        return Err(AppError::Runtime(lines.join("\n")));
    }
    Ok(render_matches(lines))
}

pub fn stats(store: &MemoryStore) -> String {
    render_stats(store, Report::Stats)
}

fn render_stats(store: &MemoryStore, report: Report) -> String {
    let mut lines = Vec::new();
    for e in matching_entries(store, report) {
        let days = age(e.modified);
        let last = e
            .last_read
            .map(|t| format!("{}d ago", age(t)))
            .unwrap_or_else(|| "never".into());
        let deadline = match e.metadata.stale_after.as_deref() {
            Some(date) if e.metadata.deadline().is_err() => format!("  invalid stale_after={date}"),
            Some(date) => format!("  stale_after={date}"),
            None => String::new(),
        };
        lines.push(format!(
            "{}/{}  reads={}  last_read={}  modified={}d ago  pinned={}{deadline}",
            e.scope, e.id, e.reads, last, days, e.pinned
        ));
    }
    render_matches(lines)
}

fn render_matches(lines: Vec<String>) -> String {
    if lines.is_empty() {
        "no matching memories".into()
    } else {
        lines.join("\n")
    }
}

pub async fn file_path(store: &MemoryStore, raw: &str) -> Result<PathBuf, AppError> {
    let (scope, id) = resolve(store, &parse_ref(raw)?).map_err(AppError::Runtime)?;
    store
        .path(scope, &id)
        .await
        .map_err(|err| AppError::Runtime(err.to_string()))
}

pub fn editor_program(visual: Option<&str>, editor: Option<&str>) -> Result<String, AppError> {
    visual
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| editor.map(str::trim).filter(|value| !value.is_empty()))
        .map(str::to_owned)
        .ok_or_else(|| AppError::Runtime(NO_EDITOR.to_owned()))
}

pub(crate) async fn apply(store: &MemoryStore, action: MemoryAction) -> String {
    match action {
        MemoryAction::List => render_list(store),
        MemoryAction::Show(memory_ref) => show_ref(store, &memory_ref).await,
        MemoryAction::Remove(memory_ref) => remove_ref(store, &memory_ref).await,
    }
}

/// The listing, one section per scope: what the workspace remembers and
/// what the user remembers, told apart.
fn render_list(store: &MemoryStore) -> String {
    let mut entries = store.entries();
    if entries.is_empty() {
        return NO_MEMORIES.to_owned();
    }
    entries.sort_by(|left, right| {
        right
            .modified
            .cmp(&left.modified)
            .then(left.id.cmp(&right.id))
    });
    let mut out = String::new();
    for scope in [MemoryScope::Workspace, MemoryScope::User] {
        let mut group = entries
            .iter()
            .filter(|entry| entry.scope == scope)
            .peekable();
        if group.peek().is_none() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        let _ = writeln!(out, "{scope}:");
        for entry in group {
            let status = if entry.metadata.current() {
                String::new()
            } else {
                format!(" [{}]", entry.metadata.status())
            };
            let _ = writeln!(
                out,
                "{LIST_BULLET}{} ({}){status} {}",
                entry.id,
                entry.kind.as_str(),
                entry.description
            );
        }
    }
    let _ = out.pop();
    if let Some(footer) = catalog_footer(store) {
        out.push_str("\n\n");
        out.push_str(&footer);
    }
    out
}

/// What the model gets to see. The catalog is truncated to its budget, so a
/// memory can be listed here and still be invisible to the model.
fn catalog_footer(store: &MemoryStore) -> Option<String> {
    let frozen = store.frozen_summary();
    let counts = frozen.or_else(|| store.catalog().map(|c| c.counts()))?;
    let mut footer = if counts.topics == 0 {
        format!(
            "{CATALOG_LABEL}: {} of {} memories in the model's catalog",
            counts.shown, counts.total
        )
    } else {
        let summary = if counts.shown == 1 {
            "summary"
        } else {
            "summaries"
        };
        let topic = if counts.topics == 1 {
            "topic"
        } else {
            "topics"
        };
        let memory = if counts.total == 1 {
            "memory"
        } else {
            "memories"
        };
        format!(
            "{CATALOG_LABEL}: {} direct {summary}, {} {topic} via memory_list ({} current {memory})",
            counts.shown, counts.topics, counts.total
        )
    };
    if counts.omitted > 0 {
        let _ = write!(
            footer,
            "; the {MAX_CATALOG_CHARS}-char budget is full, use memory_search or memory_list for the rest"
        );
    }
    if frozen.is_some() && store.delta().is_some() {
        footer.push_str(" at startup, with subsequent changes sent separately");
    }
    Some(footer)
}

async fn show_ref(store: &MemoryStore, memory_ref: &MemoryRef) -> String {
    match load(store, memory_ref).await {
        Ok(memory) => render_show(&memory),
        Err(text) => text,
    }
}

async fn remove_ref(store: &MemoryStore, memory_ref: &MemoryRef) -> String {
    let (scope, id) = match resolve(store, memory_ref) {
        Ok(found) => found,
        Err(text) => return text,
    };
    match store.forget(scope, &id).await {
        Ok(()) => format!("{REMOVED_MEMORY}: {scope}/{id}"),
        Err(err) => err.to_string(),
    }
}

async fn load(store: &MemoryStore, memory_ref: &MemoryRef) -> Result<Memory, String> {
    let (scope, id) = resolve(store, memory_ref)?;
    store.read(scope, &id).await.map_err(|err| err.to_string())
}

fn resolve(store: &MemoryStore, memory_ref: &MemoryRef) -> Result<(MemoryScope, MemoryId), String> {
    match memory_ref {
        MemoryRef::Scoped { scope, id } => {
            if store.contains(*scope, id) {
                Ok((*scope, id.clone()))
            } else {
                Err(MemoryError::NotFound {
                    scope: *scope,
                    id: id.clone(),
                }
                .to_string())
            }
        }
        MemoryRef::Bare(id) => locate_bare(store, id),
    }
}

fn locate_bare(store: &MemoryStore, id: &MemoryId) -> Result<(MemoryScope, MemoryId), String> {
    match store.scopes_of(id).as_slice() {
        [] => Err(format!("{NOT_FOUND}: {id}")),
        [scope] => Ok((*scope, id.clone())),
        _ => Err(format!(
            "{AMBIGUOUS_MEMORY}: {}/{id} or {}/{id}",
            MemoryScope::Workspace,
            MemoryScope::User
        )),
    }
}

fn render_show(memory: &Memory) -> String {
    let mut out = header(memory);
    if let Some(source) = &memory.source {
        let _ = writeln!(out, "{SOURCE_LABEL}: {source}");
    }
    out.push('\n');
    out.push_str(&memory.body);
    out
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use oven_mem::{
        EMPTY_ID, INVALID_ID, MAX_DESCRIPTION, MemoryId, MemoryKind, MemoryRoots, MemoryScope,
        MemoryStore,
    };

    use super::*;
    use crate::core::memory::{DESCRIPTION_LABEL, KIND_LABEL, SOURCE_LABEL};

    const PROXY_ID: &str = "proxy-requires-http2";
    const PROXY_DESCRIPTION: &str = "The internal proxy only speaks HTTP/2.";
    const PROXY_BODY: &str = "handshake resets\n";
    const SOURCE: &str = "01J8Z";
    const PREF_ID: &str = "clippy-before-done";
    const PREF_DESCRIPTION: &str = "Run cargo clippy before saying done.";
    const OLDER_ID: &str = "older-fact";
    const OLDER_DESCRIPTION: &str = "An older workspace fact.";

    fn id(raw: &str) -> MemoryId {
        MemoryId::new(raw).unwrap()
    }

    fn scoped(scope: MemoryScope, raw: &str) -> MemoryRef {
        MemoryRef::Scoped { scope, id: id(raw) }
    }

    #[test]
    fn parses_each_form() {
        assert_eq!(parse_command("").unwrap(), MemoryAction::List);
        assert_eq!(parse_command("   ").unwrap(), MemoryAction::List);
        assert_eq!(
            parse_command(&format!("show workspace/{PROXY_ID}")).unwrap(),
            MemoryAction::Show(scoped(MemoryScope::Workspace, PROXY_ID))
        );
        assert_eq!(
            parse_command(&format!("rm user/{PREF_ID}")).unwrap(),
            MemoryAction::Remove(scoped(MemoryScope::User, PREF_ID))
        );
        assert_eq!(
            parse_command(&format!("show {PROXY_ID}")).unwrap(),
            MemoryAction::Show(MemoryRef::Bare(id(PROXY_ID)))
        );
        assert_eq!(
            parse_command(&format!("  rm   {PREF_ID}  ")).unwrap(),
            MemoryAction::Remove(MemoryRef::Bare(id(PREF_ID)))
        );
        assert_eq!(
            parse_ref("rust/build").unwrap(),
            MemoryRef::Bare(id("rust/build"))
        );
        assert_eq!(
            parse_ref("workspace/rust/build").unwrap(),
            scoped(MemoryScope::Workspace, "rust/build")
        );
    }

    #[test]
    fn rejects_invalid_forms() {
        for args in ["nope", "show", "rm", "show one two", "ls"] {
            let err = parse_command(args).unwrap_err();
            assert_eq!(err.to_string(), USAGE, "{args}");
        }
        let err = parse_command("rm ../x").unwrap_err();
        assert_eq!(err.to_string(), INVALID_ID);
        let err = parse_command("show workspace/../x").unwrap_err();
        assert_eq!(err.to_string(), INVALID_ID);
        let err = parse_command("rm A").unwrap_err();
        assert_eq!(err.to_string(), INVALID_ID);
        let err = parse_command("show workspace/").unwrap_err();
        assert_eq!(err.to_string(), EMPTY_ID);
    }

    fn write_memory(
        dir: &Path,
        memory_id: &str,
        kind: MemoryKind,
        description: &str,
        body: &str,
        source: Option<&str>,
        secs: u64,
    ) {
        std::fs::create_dir_all(dir).unwrap();
        let source_line = match source {
            Some(source) => format!("source: {source}\n"),
            None => String::new(),
        };
        let path = dir.join(format!("{memory_id}.md"));
        std::fs::write(
            &path,
            format!(
                "---\nkind: {}\ndescription: {description}\n{source_line}---\n\n{body}",
                kind.as_str()
            ),
        )
        .unwrap();
        // SetFileTime needs FILE_WRITE_ATTRIBUTES; a read-only handle is denied on Windows.
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }

    async fn loaded(workspace: &Path, user: &Path) -> MemoryStore {
        MemoryStore::load(MemoryRoots {
            workspace: workspace.to_path_buf(),
            user: Some(user.to_path_buf()),
        })
        .await
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn indexed_note_replaced_by_a_symlink_cannot_be_opened_or_refreshed() {
        let dir = tempfile::tempdir().unwrap();
        // A failed lookup may report the path, including macOS /private/tmp.
        let root = dir.path().join("private");
        let workspace = root.join("workspace");
        write_memory(
            &workspace,
            PROXY_ID,
            MemoryKind::Fact,
            PROXY_DESCRIPTION,
            PROXY_BODY,
            None,
            0,
        );
        let store = loaded(&workspace, &root.join("user")).await;
        let path = file_path(&store, PROXY_ID).await.unwrap();
        let other = root.join("other");
        let outside_body = "content only present in the symlink target";
        std::fs::write(&other, outside_body).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(other, path).unwrap();
        assert!(file_path(&store, PROXY_ID).await.is_err());
        assert!(index_after_edit(&store, PROXY_ID).await.is_err());
        let result = show(&store, PROXY_ID).await.unwrap();
        assert!(!result.contains(outside_body));
    }

    #[tokio::test]
    async fn blocked_index_and_pin_writes_do_not_change_the_note() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let blocked = root.join(".oven");
        std::fs::write(&blocked, "keep").unwrap();
        assert!(index_bundle(root, "workspace").await.is_err());
        let workspace = root.join("workspace");
        write_memory(
            &workspace,
            PROXY_ID,
            MemoryKind::Fact,
            PROXY_DESCRIPTION,
            PROXY_BODY,
            None,
            0,
        );
        let store = loaded(&workspace, &blocked).await;
        assert!(pin(&store, PROXY_ID, true).await.is_err());
        assert!(stats(&store).contains("pinned=false"));
        assert_eq!(std::fs::read_to_string(blocked).unwrap(), "keep");
    }

    #[tokio::test]
    async fn editing_and_superseding_workspace_memories_updates_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let workspace = crate::dirs::memory_roots(root).workspace;
        for key in [OLDER_ID, PROXY_ID] {
            write_memory(
                &workspace,
                key,
                MemoryKind::Fact,
                OLDER_DESCRIPTION,
                PROXY_BODY,
                None,
                10,
            );
        }
        assert_eq!(
            index_bundle(root, "workspace").await.unwrap(),
            "indexed 2 memories in workspace/index.md"
        );
        assert!(
            open(root)
                .await
                .contains(MemoryScope::Workspace, &id(PROXY_ID))
        );
        let store = loaded(&workspace, &root.join("user")).await;
        let current = format!("workspace/{PROXY_ID}");
        let old = format!("workspace/{OLDER_ID}");
        write_memory(
            &workspace,
            PROXY_ID,
            MemoryKind::Fact,
            PROXY_DESCRIPTION,
            "[see earlier](older-fact.md)",
            None,
            0,
        );
        index_after_edit(&store, &current).await.unwrap();
        assert!(list(&store).await.contains(PROXY_DESCRIPTION));
        assert!(
            show(&store, &current)
                .await
                .unwrap()
                .contains("related: workspace/older-fact")
        );
        assert!(deprecate(&store, &old, Some(&old)).await.is_err());
        assert!(deprecate(&store, &old, Some("user/other")).await.is_err());
        assert_eq!(
            deprecate(&store, &old, Some(&current)).await.unwrap(),
            format!("deprecated {old}")
        );
        let memory = store
            .read(MemoryScope::Workspace, &id(OLDER_ID))
            .await
            .unwrap();
        assert_eq!(
            memory.metadata.superseded_by,
            Some(format!("/{PROXY_ID}.md"))
        );
        store
            .record_read(MemoryScope::Workspace, &id(PROXY_ID))
            .await;
        assert!(
            stats(&store)
                .lines()
                .any(|line| line.starts_with(&current) && line.contains("last_read=0d ago"))
        );
    }

    #[tokio::test]
    async fn list_groups_the_scopes_and_is_empty_when_none() {
        let tmp = tempdir::TempDir::new("memory-list").unwrap();
        let workspace = tmp.path().join("workspace");
        let user = tmp.path().join("user");
        let empty = loaded(&workspace, &user).await;
        assert_eq!(list(&empty).await, NO_MEMORIES);

        write_memory(
            &workspace,
            PROXY_ID,
            MemoryKind::Fact,
            PROXY_DESCRIPTION,
            PROXY_BODY,
            Some(SOURCE),
            10,
        );
        write_memory(
            &workspace,
            OLDER_ID,
            MemoryKind::Fact,
            OLDER_DESCRIPTION,
            PROXY_BODY,
            None,
            5,
        );
        write_memory(
            &user,
            PREF_ID,
            MemoryKind::Preference,
            PREF_DESCRIPTION,
            "always\n",
            None,
            20,
        );
        let store = loaded(&workspace, &user).await;
        assert_eq!(
            list(&store).await,
            format!(
                "workspace:\n- {PROXY_ID} ({}) {PROXY_DESCRIPTION}\n- {OLDER_ID} ({}) {OLDER_DESCRIPTION}\n\nuser:\n- {PREF_ID} ({}) {PREF_DESCRIPTION}\n\ncatalog: 3 of 3 memories in the model's catalog",
                MemoryKind::Fact.as_str(),
                MemoryKind::Fact.as_str(),
                MemoryKind::Preference.as_str()
            )
        );

        let workspace_only = loaded(&workspace, &tmp.path().join("empty-user")).await;
        assert_eq!(
            list(&workspace_only).await,
            format!(
                "workspace:\n- {PROXY_ID} ({}) {PROXY_DESCRIPTION}\n- {OLDER_ID} ({}) {OLDER_DESCRIPTION}\n\ncatalog: 2 of 2 memories in the model's catalog",
                MemoryKind::Fact.as_str(),
                MemoryKind::Fact.as_str()
            )
        );
    }

    #[tokio::test]
    async fn list_says_how_much_of_it_the_model_sees() {
        let tmp = tempdir::TempDir::new("memory-list-budget").unwrap();
        let workspace = tmp.path().join("workspace");
        let user = tmp.path().join("user");
        let description = "d".repeat(MAX_DESCRIPTION);
        for n in 0..80 {
            write_memory(
                &workspace,
                &format!("m{n:03}"),
                MemoryKind::Fact,
                &description,
                "body\n",
                None,
                10,
            );
        }
        let store = loaded(&workspace, &user).await;
        let text = list(&store).await;
        let footer = text.rsplit('\n').next().unwrap();
        assert!(
            footer.contains("of 80 memories in the model's catalog"),
            "{footer}"
        );
        assert!(!footer.contains("80 of 80"), "{footer}");
        assert!(footer.contains("budget is full"), "{footer}");
        assert!(footer.contains("use memory_search"), "{footer}");
    }

    #[tokio::test]
    async fn show_includes_kind_description_source_and_body() {
        let tmp = tempdir::TempDir::new("memory-show").unwrap();
        let workspace = tmp.path().join("workspace");
        let user = tmp.path().join("user");
        write_memory(
            &workspace,
            PROXY_ID,
            MemoryKind::Fact,
            PROXY_DESCRIPTION,
            PROXY_BODY,
            Some(SOURCE),
            1,
        );
        write_memory(
            &user,
            PREF_ID,
            MemoryKind::Preference,
            PREF_DESCRIPTION,
            "always\n",
            None,
            1,
        );
        let store = loaded(&workspace, &user).await;
        assert_eq!(
            show(&store, &format!("workspace/{PROXY_ID}"))
                .await
                .unwrap(),
            format!(
                "{KIND_LABEL}: {}\n{DESCRIPTION_LABEL}: {PROXY_DESCRIPTION}\n{SOURCE_LABEL}: {SOURCE}\n\n{PROXY_BODY}",
                MemoryKind::Fact.as_str()
            )
        );
        assert_eq!(
            show(&store, PREF_ID).await.unwrap(),
            format!(
                "{KIND_LABEL}: {}\n{DESCRIPTION_LABEL}: {PREF_DESCRIPTION}\n\nalways\n",
                MemoryKind::Preference.as_str()
            )
        );
    }

    #[tokio::test]
    async fn ambiguous_bare_id_asks_to_qualify() {
        let tmp = tempdir::TempDir::new("memory-ambiguous").unwrap();
        let workspace = tmp.path().join("workspace");
        let user = tmp.path().join("user");
        write_memory(
            &workspace,
            PROXY_ID,
            MemoryKind::Fact,
            "workspace copy",
            "ws\n",
            None,
            1,
        );
        write_memory(
            &user,
            PROXY_ID,
            MemoryKind::Fact,
            "user copy",
            "user\n",
            None,
            2,
        );
        let store = loaded(&workspace, &user).await;
        let text = show(&store, PROXY_ID).await.unwrap();
        assert_eq!(
            text,
            format!(
                "{AMBIGUOUS_MEMORY}: {}/{PROXY_ID} or {}/{PROXY_ID}",
                MemoryScope::Workspace,
                MemoryScope::User
            )
        );
    }

    #[tokio::test]
    async fn remove_unknown_is_a_reply_and_known_is_removed() {
        let tmp = tempdir::TempDir::new("memory-rm").unwrap();
        let workspace = tmp.path().join("workspace");
        let user = tmp.path().join("user");
        write_memory(
            &workspace,
            PROXY_ID,
            MemoryKind::Fact,
            PROXY_DESCRIPTION,
            PROXY_BODY,
            None,
            1,
        );
        let store = loaded(&workspace, &user).await;
        let missing = "missing";
        assert_eq!(
            remove(&store, missing).await.unwrap(),
            format!("{NOT_FOUND}: {missing}")
        );
        assert!(workspace.join(format!("{PROXY_ID}.md")).is_file());
        assert_eq!(
            remove(&store, &format!("workspace/{PROXY_ID}"))
                .await
                .unwrap(),
            format!("{REMOVED_MEMORY}: {}/{PROXY_ID}", MemoryScope::Workspace)
        );
        assert!(!workspace.join(format!("{PROXY_ID}.md")).exists());
        assert_eq!(list(&store).await, NO_MEMORIES);
    }

    #[tokio::test]
    async fn edit_path_resolves_a_unique_ref() {
        let tmp = tempdir::TempDir::new("memory-edit-path").unwrap();
        let workspace = tmp.path().join("workspace");
        let user = tmp.path().join("user");
        write_memory(
            &workspace,
            PROXY_ID,
            MemoryKind::Fact,
            PROXY_DESCRIPTION,
            PROXY_BODY,
            None,
            1,
        );
        write_memory(
            &user,
            PREF_ID,
            MemoryKind::Preference,
            PREF_DESCRIPTION,
            "always\n",
            None,
            1,
        );
        let store = loaded(&workspace, &user).await;
        assert_eq!(
            file_path(&store, &format!("workspace/{PROXY_ID}"))
                .await
                .unwrap(),
            workspace.join(format!("{PROXY_ID}.md"))
        );
        assert_eq!(
            file_path(&store, PREF_ID).await.unwrap(),
            user.join(format!("{PREF_ID}.md"))
        );
        let err = file_path(&store, "missing").await.unwrap_err();
        assert_eq!(err.to_string(), format!("{NOT_FOUND}: missing"));
    }

    #[test]
    fn editor_program_prefers_visual_and_errors_when_unset() {
        assert_eq!(editor_program(Some("vim"), Some("nano")).unwrap(), "vim");
        assert_eq!(editor_program(Some("  "), Some(" nano ")).unwrap(), "nano");
        let err = editor_program(None, Some("  ")).unwrap_err();
        assert_eq!(err.to_string(), NO_EDITOR);
        let err = editor_program(None, None).unwrap_err();
        assert_eq!(err.to_string(), NO_EDITOR);
    }

    #[tokio::test]
    async fn stale_deletion_preserves_pins_preferences_and_changed_files() {
        let tmp = tempdir::TempDir::new("memory-stale").unwrap();
        let workspace = tmp.path().join("workspace");
        let user = tmp.path().join("user");
        for name in ["old", "pinned", "edited"] {
            write_memory(&workspace, name, MemoryKind::Fact, "fact", "body", None, 10);
        }
        write_memory(&user, "old", MemoryKind::Fact, "fact", "body", None, 10);
        write_memory(
            &user,
            "pref",
            MemoryKind::Preference,
            "pref",
            "body",
            None,
            10,
        );
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        write_memory(
            &workspace,
            "fresh",
            MemoryKind::Fact,
            "fact",
            "body",
            None,
            now,
        );
        let store = loaded(&workspace, &user).await;
        pin(&store, "pinned", true).await.unwrap();
        let preview = stale(&store, Some(90), false).await.unwrap();
        assert!(preview.contains("workspace/old") && preview.contains("user/old"));
        assert!(!preview.contains("fresh") && !preview.contains("pref"));
        assert_eq!(store.entries().len(), 6);
        write_memory(
            &workspace,
            "edited",
            MemoryKind::Fact,
            "edited",
            "body",
            None,
            now,
        );
        let result = stale(&store, Some(90), true).await.unwrap();
        assert!(
            result.contains("removed memory: workspace/old")
                && result.contains("removed memory: user/old")
        );
        assert!(!workspace.join("old.md").exists() && !user.join("old.md").exists());
        for name in ["fresh", "edited", "pinned"] {
            assert!(workspace.join(format!("{name}.md")).exists());
        }
        assert!(user.join("pref.md").exists());
        assert_eq!(store.entries().len(), 4);
    }

    #[tokio::test]
    async fn okf_stale_checks_deadlines_and_protects_history() {
        let tmp = tempdir::TempDir::new("okf-stale").unwrap();
        let dir = tmp.path().join("memory");
        write_memory(&dir, "legacy", MemoryKind::Fact, "legacy", "body", None, 10);
        for (id, fields) in [
            ("due", "stale_after: 2000-02-01"),
            ("future", "stale_after: '2099-01-01T01:00:00+01:00'"),
            ("undated", "title: no-date"),
            ("broken", "stale_after: yesterday"),
            ("history", "status: deprecated\nstale_after: 2000-01-01"),
            ("draft", "status: draft"),
        ] {
            std::fs::write(
                dir.join(format!("{id}.md")),
                format!("---\ntype: fact\n{fields}\n---\n\nbody"),
            )
            .unwrap();
        }
        let store = loaded(&dir, &tmp.path().join("user")).await;
        let preview = stale(&store, None, false).await.unwrap();
        assert!(
            preview.contains("workspace/due")
                && preview.contains("workspace/legacy")
                && preview.contains("invalid stale_after")
        );
        assert!(
            !preview.contains("future")
                && !preview.contains("undated")
                && !preview.contains("history")
        );
        let explicit = stale(&store, Some(0), false).await.unwrap();
        assert!(
            explicit.contains("future")
                && explicit.contains("undated")
                && !explicit.contains("draft")
        );
        stale(&store, None, true).await.unwrap();
        assert!(!dir.join("due.md").exists() && !dir.join("legacy.md").exists());
        for id in ["future", "undated", "broken", "history", "draft"] {
            assert!(dir.join(format!("{id}.md")).exists());
        }
    }
}
