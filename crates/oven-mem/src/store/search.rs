use super::{IndexEntry, Memory, MemoryScope, MemoryStore};

impl MemoryStore {
    pub fn similar(&self, memory: &Memory) -> Vec<IndexEntry> {
        let description = memory.description.trim().to_lowercase();
        let tokens = |s: &str| {
            s.split(|c: char| !c.is_alphanumeric())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<std::collections::BTreeSet<_>>()
        };
        let words = tokens(&description);
        self.entries()
            .into_iter()
            .filter(|e| {
                if !e.metadata.current()
                    || e.scope != memory.scope
                    || e.kind != memory.kind
                    || e.id == memory.id
                {
                    return false;
                }
                let other = e.description.to_lowercase();
                let terms = tokens(&other);
                description == other
                    || (words.len() >= 3
                        && words.intersection(&terms).count() * 4
                            >= words.union(&terms).count() * 3)
            })
            .take(3)
            .collect()
    }

    /// Search complete files on demand, including hand-edited bodies.
    pub async fn search(
        &self,
        query: &str,
        scope: Option<MemoryScope>,
        kind: Option<crate::MemoryKind>,
        limit: usize,
    ) -> Vec<IndexEntry> {
        self.search_filtered(query, scope, kind, &[], None, limit)
            .await
    }

    pub async fn search_filtered(
        &self,
        query: &str,
        scope: Option<MemoryScope>,
        kind: Option<crate::MemoryKind>,
        tags: &[String],
        status: Option<&str>,
        limit: usize,
    ) -> Vec<IndexEntry> {
        let query = query.to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let mut hits = Vec::new();
        if terms.is_empty() && tags.is_empty() && status.is_none() {
            return hits;
        }
        let mut ranked = Vec::new();
        for mut entry in self.entries() {
            if scope.is_some_and(|s| s != entry.scope) {
                continue;
            }
            let Ok(memory) = self.read(entry.scope, &entry.id).await else {
                continue;
            };
            if kind.is_some_and(|k| k != memory.kind) {
                continue;
            }
            let labels = memory.metadata.tags.as_deref().unwrap_or_default();
            if status.is_some_and(|s| s != memory.metadata.status())
                || !tags
                    .iter()
                    .all(|t| labels.iter().any(|l| l.to_lowercase() == t.to_lowercase()))
            {
                continue;
            }
            entry.metadata = memory.metadata.indexed();
            entry.kind = memory.kind;
            entry.description = memory.description;
            let description = format!(
                "{} {} {}",
                entry.description,
                entry.metadata.title.as_deref().unwrap_or_default(),
                labels.join(" ")
            )
            .to_lowercase();
            let body = memory.body.to_lowercase();
            let mut score = usize::from(terms.is_empty());
            for term in &terms {
                score += if entry.id.as_str().contains(term) {
                    4
                } else if description.contains(term) {
                    2
                } else if body.contains(term) {
                    1
                } else {
                    score = 0;
                    break;
                };
            }
            if score > 0 {
                ranked.push((score, entry));
            }
        }
        ranked.sort_by_key(|(score, e)| {
            std::cmp::Reverse((e.metadata.current(), *score, e.modified))
        });
        hits.extend(ranked.into_iter().take(limit).map(|(_, e)| e));
        hits
    }
}
