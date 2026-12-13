use crate::{Memory, MemoryError, MemoryId};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

/// Optional OKF properties. Absence on an upsert means keep the current value.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale_after: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    #[serde(skip)]
    pub legacy: bool,
    #[serde(flatten)]
    pub extra: serde_yaml::Mapping,
}

impl Metadata {
    pub fn status(&self) -> &str {
        self.status
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("stable")
    }
    pub fn current(&self) -> bool {
        self.status() == "stable"
    }

    /// Dates refer to midnight UTC. Invalid deadlines must never trigger deletion.
    pub fn deadline(&self) -> Result<Option<DateTime<Utc>>, MemoryError> {
        let Some(s) = self.stale_after.as_deref().filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
            return Ok(Some(dt.to_utc()));
        }
        if s.len() == 10
            && let Ok(date) = NaiveDate::parse_from_str(s, "%Y-%m-%d")
        {
            return Ok(Some(date.and_time(chrono::NaiveTime::MIN).and_utc()));
        }
        Err(MemoryError::InvalidDeadline)
    }

    pub fn due(&self) -> Result<bool, MemoryError> {
        Ok(self.deadline()?.is_some_and(|t| Utc::now() >= t))
    }

    pub(crate) fn inherit(&mut self, old: Self) {
        self.title = self.title.take().or(old.title);
        self.tags = self.tags.take().or(old.tags);
        self.stale_after = self.stale_after.take().or(old.stale_after);
        self.status = self.status.take().or(old.status);
        self.superseded_by = self.superseded_by.take().or(old.superseded_by);
        for (key, value) in old.extra {
            self.extra.entry(key).or_insert(value);
        }
    }

    pub(crate) fn indexed(&self) -> Self {
        let mut fields = self.clone();
        fields.extra.clear();
        fields
    }
}

impl Memory {
    /// Same-bundle Markdown links only. Never dereference arbitrary paths.
    pub fn related(&self) -> Vec<MemoryId> {
        use pulldown_cmark::{Event, Parser, Tag};
        let mut ids = Vec::new();
        for event in Parser::new(&self.body) {
            if let Event::Start(Tag::Link { dest_url, .. }) = event {
                let path = dest_url.split('#').next().unwrap_or_default();
                let path = path
                    .strip_prefix("./")
                    .or_else(|| path.strip_prefix('/'))
                    .unwrap_or(path);
                if let Some(stem) = path.strip_suffix(".md")
                    && let Ok(id) = MemoryId::new(stem)
                    && id != self.id
                    && !ids.contains(&id)
                {
                    ids.push(id);
                }
            }
        }
        ids
    }
}
