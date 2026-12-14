//! Shared memory rules and persistence of facts collected during compaction.

mod evidence;

pub use evidence::Evidence;
use oven_mem::{Memory, MemoryError, MemoryId, MemoryKind, MemoryScope, MemoryStore, PutOutcome};
use serde_json::Value;
use std::fmt::Write;
use std::path::Path;

pub(crate) const UNKNOWN_SCOPE: &str = "unknown memory scope";
pub(crate) const KIND_LABEL: &str = "kind";
pub(crate) const DESCRIPTION_LABEL: &str = "description";
pub(crate) const SOURCE_LABEL: &str = "source";

/// The scope a memory reference names, or the message to show when it names
/// none.
pub(crate) fn parse_scope(raw: &str) -> Result<MemoryScope, String> {
    if raw == MemoryScope::Workspace.as_str() {
        return Ok(MemoryScope::Workspace);
    }
    if raw == MemoryScope::User.as_str() {
        return Ok(MemoryScope::User);
    }
    Err(format!("{UNKNOWN_SCOPE} '{raw}'"))
}

/// The id a memory reference names, or the message to show when it names
/// none.
pub(crate) fn parse_id(raw: &str) -> Result<MemoryId, String> {
    MemoryId::new(raw).map_err(|err| err.to_string())
}

/// The header every rendering of a memory opens with: its kind and its
/// description.
pub(crate) fn header(memory: &Memory) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{KIND_LABEL}: {}", memory.kind.as_str());
    let _ = writeln!(out, "{DESCRIPTION_LABEL}: {}", memory.description);
    let meta = &memory.metadata;
    for (key, value) in [
        ("title", &meta.title),
        ("timestamp", &meta.timestamp),
        ("status", &meta.status),
        ("superseded_by", &meta.superseded_by),
        ("stale_after", &meta.stale_after),
    ] {
        if let Some(value) = value {
            let _ = writeln!(out, "{key}: {value}");
        }
    }
    match meta.due() {
        Ok(true) => out.push_str("Review due. Verify before use.\n"),
        Err(_) => out.push_str("Invalid stale_after. Review required.\n"),
        _ => {}
    }
    if let Some(tags) = &meta.tags {
        let _ = writeln!(out, "tags: {}", tags.join(", "));
    }
    let related = memory.related();
    if !related.is_empty() {
        let refs = related
            .iter()
            .map(|id| format!("{}/{id}", memory.scope))
            .collect::<Vec<_>>();
        let _ = writeln!(out, "related: {}", refs.join(", "));
    }
    out
}

pub(crate) async fn save_candidate(
    root: &Path,
    store: &MemoryStore,
    value: Value,
    source: Option<String>,
) -> Option<MemoryId> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Candidate {
        id: String,
        description: String,
        body: String,
        #[serde(default)]
        files: Vec<String>,
    }
    let candidate: Candidate = serde_json::from_value(value).ok()?;
    if candidate.body.trim().is_empty() {
        return None;
    }
    let id = MemoryId::new(&candidate.id).ok()?;
    let mut memory = Memory {
        id: id.clone(),
        scope: MemoryScope::Workspace,
        kind: MemoryKind::Fact,
        description: candidate.description,
        body: candidate.body,
        source,
        metadata: Default::default(),
    };
    Evidence::attach(root, &mut memory, candidate.files).await;
    match store.insert_candidate(memory).await {
        Ok(PutOutcome::Created) => Some(id),
        Ok(_) => None,
        Err(MemoryError::Conflict) => None,
        Err(err) => {
            tracing::warn!(%err, "skipped compact memory");
            None
        }
    }
}
