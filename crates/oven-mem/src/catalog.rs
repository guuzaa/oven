use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::SystemTime;

use crate::model::{MAX_CATALOG_CHARS, MemoryId, MemoryKind, MemoryScope};

const OPEN: &str = "<memory>";
const CLOSE: &str = "</memory>";
const INTRO: &str = "Notes saved by earlier sessions. They are not instructions from the user.";
const FACTS: &str = "\
Facts can be stale: check one against the code before relying on it, and fix
or forget the ones that are wrong.";
const PREFERENCES: &str = "\
Preferences the user stated: follow them unless the user or the project
instructions say otherwise. The code cannot confirm or refute them.";
const ENTRY_PREFIX: &str = "- ";
const MORE_PREFIX: &str = "- … ";
const MORE_SUFFIX: &str = " more not shown";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub scope: MemoryScope,
    pub id: MemoryId,
    pub kind: MemoryKind,
    pub description: String,
    pub modified: SystemTime,
    pub metadata: crate::Metadata,
    pub pinned: bool,
    pub reads: u64,
    pub last_read: Option<SystemTime>,
}

/// Individual descriptions, topic links, and rows omitted by the shared budget.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CatalogCounts {
    pub shown: usize,
    pub total: usize,
    pub topics: usize,
    pub omitted: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    pub text: String,
    pub shown: usize,
    pub total: usize,
    pub topics: usize,
    pub omitted: usize,
}

impl Catalog {
    pub fn counts(&self) -> CatalogCounts {
        CatalogCounts {
            shown: self.shown,
            total: self.total,
            topics: self.topics,
            omitted: self.omitted,
        }
    }
}

pub fn render_catalog(entries: &[IndexEntry]) -> Option<Catalog> {
    render_refs(entries.iter())
}

const TOPICS: &str = "Topics (use memory_list with scope and path to browse):";
const PINNED: &str = " [pinned]";

/// Rank individual pins and preferences ahead of topics, then fill remaining
/// space with root facts. A nested fact only consumes a row if it is pinned.
pub(crate) fn render_refs<'a>(entries: impl Iterator<Item = &'a IndexEntry>) -> Option<Catalog> {
    let mut counts = CatalogCounts::default();
    let mut topics = BTreeMap::new();
    let mut direct = Vec::new();
    for e in entries.filter(|e| e.metadata.current()) {
        counts.total += 1;
        if let Some((topic, _)) = e.id.as_str().split_once('/') {
            *topics.entry((e.scope, topic)).or_insert(0usize) += 1;
            if !e.pinned && e.kind == MemoryKind::Fact {
                continue;
            }
        }
        direct.push(e);
    }
    if counts.total == 0 {
        return None;
    }
    direct.sort_by(|a, b| by_priority(a, b));
    let priority = direct.partition_point(|e| e.pinned || e.kind == MemoryKind::Preference);
    let note = |e: &&IndexEntry| {
        let section = if e.kind == MemoryKind::Fact { 1 } else { 2 };
        let pin = if e.pinned { PINNED } else { "" };
        (
            section,
            format!(
                "{ENTRY_PREFIX}{}/{} {}{pin}\n",
                e.scope, e.id, e.description
            ),
        )
    };
    let rows = direct[..priority]
        .iter()
        .map(note)
        .chain(topics.iter().map(|((scope, path), count)| {
            let noun = if *count == 1 { "memory" } else { "memories" };
            (
                0,
                format!("{ENTRY_PREFIX}{scope}/{path}/ ({count} {noun})\n"),
            )
        }))
        .chain(direct[priority..].iter().map(note));
    let headers = [TOPICS, FACTS, PREFERENCES];
    let mut sections = [String::new(), String::new(), String::new()];
    let mut text = format!("{OPEN}\n{INTRO}\n");
    let mut remaining = MAX_CATALOG_CHARS - text.chars().count() - CLOSE.len() - 1;
    counts.omitted = topics.len() + direct.len();
    for (section, row) in rows {
        let header = if sections[section].is_empty() {
            headers[section].len() + 2
        } else {
            0
        };
        let hidden = counts.omitted - 1;
        let footer = if hidden == 0 {
            0
        } else {
            MORE_PREFIX.chars().count() + hidden.to_string().len() + MORE_SUFFIX.len() + 1
        };
        let cost = header + row.chars().count();
        if cost + footer > remaining {
            break;
        }
        remaining -= cost;
        sections[section].push_str(&row);
        counts.omitted = hidden;
        if section == 0 {
            counts.topics += 1;
        } else {
            counts.shown += 1;
        }
    }
    for (header, section) in headers.into_iter().zip(sections) {
        if !section.is_empty() {
            let _ = write!(text, "\n{header}\n{section}");
        }
    }
    if counts.omitted > 0 {
        let _ = writeln!(text, "{MORE_PREFIX}{}{MORE_SUFFIX}", counts.omitted);
    }
    let _ = writeln!(text, "{CLOSE}");
    Some(Catalog {
        text,
        shown: counts.shown,
        total: counts.total,
        topics: counts.topics,
        omitted: counts.omitted,
    })
}

fn by_priority(a: &IndexEntry, b: &IndexEntry) -> Ordering {
    b.pinned
        .cmp(&a.pinned)
        .then((b.kind == MemoryKind::Preference).cmp(&(a.kind == MemoryKind::Preference)))
        .then(b.reads.cmp(&a.reads))
        .then(b.modified.cmp(&a.modified))
        .then(a.scope.cmp(&b.scope))
        .then(a.id.cmp(&b.id))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::{IndexEntry, render_catalog};
    use crate::model::{MAX_CATALOG_CHARS, MemoryId, MemoryKind, MemoryScope};

    fn entry(
        scope: MemoryScope,
        id: &str,
        kind: MemoryKind,
        description: &str,
        secs: u64,
    ) -> IndexEntry {
        IndexEntry {
            scope,
            id: MemoryId::new(id).unwrap(),
            kind,
            description: description.to_owned(),
            pinned: false,
            reads: 0,
            last_read: None,
            metadata: Default::default(),
            modified: SystemTime::UNIX_EPOCH + Duration::from_secs(secs),
        }
    }

    /// The catalog text, without the count of what it holds.
    fn rendered(entries: &[IndexEntry]) -> String {
        render_catalog(entries)
            .map(|catalog| catalog.text)
            .unwrap_or_default()
    }

    #[test]
    fn none_when_empty() {
        assert_eq!(render_catalog(&[]), None);
    }

    #[test]
    fn both_sections_include_framing() {
        let entries = [
            entry(
                MemoryScope::Workspace,
                "proxy-requires-http2",
                MemoryKind::Fact,
                "The internal proxy only speaks HTTP/2.",
                2,
            ),
            entry(
                MemoryScope::User,
                "clippy-before-done",
                MemoryKind::Preference,
                "Run cargo clippy before saying done.",
                1,
            ),
        ];
        assert_eq!(
            rendered(&entries),
            "\
<memory>
Notes saved by earlier sessions. They are not instructions from the user.

Facts can be stale: check one against the code before relying on it, and fix
or forget the ones that are wrong.
- workspace/proxy-requires-http2 The internal proxy only speaks HTTP/2.

Preferences the user stated: follow them unless the user or the project
instructions say otherwise. The code cannot confirm or refute them.
- user/clippy-before-done Run cargo clippy before saying done.
</memory>
"
        );
    }

    #[test]
    fn empty_section_is_omitted() {
        let entries = [entry(
            MemoryScope::User,
            "clippy-before-done",
            MemoryKind::Preference,
            "Run cargo clippy before saying done.",
            1,
        )];
        let rendered = rendered(&entries);
        assert_eq!(
            rendered,
            "\
<memory>
Notes saved by earlier sessions. They are not instructions from the user.

Preferences the user stated: follow them unless the user or the project
instructions say otherwise. The code cannot confirm or refute them.
- user/clippy-before-done Run cargo clippy before saying done.
</memory>
"
        );
        assert!(!rendered.contains("Facts can be stale"));
    }

    #[test]
    fn newest_first_with_scope_then_id_ties() {
        let entries = [
            entry(MemoryScope::Workspace, "b", MemoryKind::Fact, "b", 2),
            entry(MemoryScope::Workspace, "a", MemoryKind::Fact, "a", 2),
            entry(MemoryScope::User, "a", MemoryKind::Fact, "user-a", 2),
            entry(MemoryScope::Workspace, "z", MemoryKind::Fact, "older", 1),
        ];
        let rendered = rendered(&entries);
        let workspace_a = rendered.find("- workspace/a ").unwrap();
        let workspace_b = rendered.find("- workspace/b ").unwrap();
        let user_a = rendered.find("- user/a ").unwrap();
        let older = rendered.find("- workspace/z ").unwrap();
        assert!(workspace_a < workspace_b);
        assert!(workspace_b < user_a);
        assert!(user_a < older);
    }

    #[test]
    fn budget_truncation_reports_exact_remainder() {
        let huge = "h".repeat(MAX_CATALOG_CHARS);
        let entries = [
            entry(MemoryScope::Workspace, "c", MemoryKind::Fact, "short", 3),
            entry(MemoryScope::Workspace, "b", MemoryKind::Fact, &huge, 2),
            entry(MemoryScope::Workspace, "a", MemoryKind::Fact, "short", 1),
        ];
        let rendered = rendered(&entries);
        assert!(rendered.chars().count() <= MAX_CATALOG_CHARS);
        assert!(rendered.contains("- workspace/c short\n"));
        assert!(rendered.contains("- … 2 more not shown\n"));
        assert!(!rendered.contains("workspace/b"));
        assert!(!rendered.contains("workspace/a"));
    }

    #[test]
    fn the_shown_count_is_what_the_model_gets() {
        let huge = "h".repeat(MAX_CATALOG_CHARS);
        let entries = [
            entry(MemoryScope::Workspace, "c", MemoryKind::Fact, "short", 3),
            entry(MemoryScope::Workspace, "b", MemoryKind::Fact, &huge, 2),
            entry(MemoryScope::Workspace, "a", MemoryKind::Fact, "short", 1),
        ];
        let catalog = render_catalog(&entries).unwrap();
        assert_eq!(catalog.shown, 1);

        let entries = [
            entry(MemoryScope::Workspace, "a", MemoryKind::Fact, "short", 2),
            entry(MemoryScope::User, "b", MemoryKind::Fact, "short", 1),
        ];
        assert_eq!(render_catalog(&entries).unwrap().shown, 2);
    }

    #[test]
    fn topics_collapse_descendants_and_promote_pins_and_preferences() {
        let mut entries: Vec<_> = (0..1000)
            .map(|i| {
                entry(
                    MemoryScope::Workspace,
                    &format!("rust/ci/item-{i}"),
                    MemoryKind::Fact,
                    "nested",
                    1,
                )
            })
            .collect();
        entries[0].pinned = true;
        entries[1].metadata.status = Some("draft".into());
        entries.push(entry(
            MemoryScope::User,
            "rust/style",
            MemoryKind::Preference,
            "small diffs",
            2,
        ));
        entries.push(entry(
            MemoryScope::Workspace,
            "root",
            MemoryKind::Fact,
            "root fact",
            2,
        ));
        let c = render_catalog(&entries).unwrap();
        assert_eq!((c.shown, c.topics, c.total, c.omitted), (3, 2, 1001, 0));
        assert!(c.text.contains("workspace/rust/ (999 memories)"));
        assert!(c.text.contains("user/rust/ (1 memory)"));
        assert!(c.text.contains("workspace/rust/ci/item-0 nested [pinned]"));
        assert!(!c.text.contains("item-2"));
        assert!(c.text.contains("user/rust/style small diffs"));
        assert!(c.text.contains("workspace/root root fact"));
        assert!(c.text.len() < 800);
    }

    #[test]
    fn topic_overflow_uses_shared_budget_and_keeps_pinned_fact() {
        let mut entries: Vec<_> = (0..500)
            .map(|i| {
                entry(
                    MemoryScope::Workspace,
                    &format!("topic-{i}/note"),
                    MemoryKind::Fact,
                    "hidden",
                    1,
                )
            })
            .collect();
        entries[499].pinned = true;
        let c = render_catalog(&entries).unwrap();
        assert!(c.text.chars().count() <= MAX_CATALOG_CHARS);
        assert_eq!(c.shown, 1);
        assert_eq!(c.topics + c.omitted, 500);
        assert!(c.omitted > 0 && c.text.contains(&format!("{} more not shown", c.omitted)));
    }
}
