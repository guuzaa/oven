//! A turn compares two working trees. A commit or an index update by itself
//! doesn't imply any file changed on disk.
mod compare;
mod git;
mod snapshot;

use compare::Evidence;
use git::Status;
use oven_llm::Message;
use oven_proto::{ChangedFile, Incomplete, TurnChanges};
use snapshot::{Budget, Files};
use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::time::timeout;

const MAX_PATHS: usize = 5000;
const TIME_LIMIT: Duration = Duration::from_millis(500);
// Windows Git process startup and opening hundreds of files for rename
// detection can exceed the pre-turn budget. Keep first-token latency bounded.
const FINISH_LIMIT: Duration = if cfg!(windows) {
    Duration::from_secs(2)
} else {
    TIME_LIMIT
};

pub(super) struct Baseline {
    status: Status,
    files: Files,
    budget: Budget,
    excluded: Vec<PathBuf>,
}

impl Baseline {
    pub async fn start(root: &Path, store: Option<&super::SessionStore>) -> Option<Self> {
        if !root.ancestors().any(|dir| dir.join(".git").exists()) {
            return None;
        }
        // Custom Oven storage can live inside the project. Its own trace
        // writer runs while the agent is active, including on read-only turns.
        let sessions = store.map(|s| s.dir.as_path());
        let traces = super::trace_directory(root, sessions);
        let excluded = traces
            .as_deref()
            .into_iter()
            .chain(sessions)
            .filter_map(|p| p.strip_prefix(root).ok())
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_owned)
            .collect::<Vec<_>>();
        let now = Instant::now();
        let result = timeout(TIME_LIMIT, async {
            let mut status = Status::scan(root, true, now + TIME_LIMIT).await?;
            status.exclude(&excluded);
            if status.incomplete == Some(Incomplete::Limit) {
                return Err(io::ErrorKind::Unsupported.into());
            }
            let (files, budget) = snapshot::capture(
                root,
                std::mem::take(&mut status.paths),
                Default::default(),
                status.precompose,
                now + TIME_LIMIT,
            )
            .await?;
            Ok::<_, io::Error>(Self {
                status,
                files,
                budget,
                excluded,
            })
        })
        .await;
        tracing::debug!(
            elapsed_ms = now.elapsed().as_millis(),
            success = matches!(result, Ok(Ok(_))),
            "workspace baseline"
        );
        result.ok()?.ok()
    }

    async fn finish(
        mut self,
        root: &Path,
        evidence: Evidence,
        deadline: Instant,
    ) -> io::Result<(Vec<ChangedFile>, Option<Incomplete>)> {
        let mut end = Status::scan(root, false, deadline).await?;
        end.include_committed(root, &self.status).await?;
        end.exclude(&self.excluded);
        let mut incomplete = self.status.incomplete.or(end.incomplete);
        for path in self.files.keys() {
            if end.paths.len() >= MAX_PATHS && !end.paths.contains(path) {
                incomplete = Some(Incomplete::Limit);
                break;
            }
            end.paths.insert(path.clone());
        }
        let clean = end
            .paths
            .iter()
            .filter(|p| !self.files.contains_key(*p))
            .map(String::as_str)
            .collect::<Vec<_>>();
        let (originals, normalize) = self
            .status
            .originals(root, &clean, &mut self.budget)
            .await?;
        let (after, _) =
            snapshot::capture(root, end.paths, normalize, end.precompose, deadline).await?;
        self.files.extend(originals);
        Ok(tokio::task::spawn_blocking(move || {
            let files = compare::compare(self.files, after, evidence, deadline, &mut incomplete);
            (files, incomplete)
        })
        .await?)
    }

    pub async fn complete<'a>(
        self,
        root: &Path,
        session: Option<PathBuf>,
        messages: impl ExactSizeIterator<Item = &'a Message>,
    ) -> TurnChanges {
        let now = Instant::now();
        let message_count = messages.len();
        let evidence = Evidence::collect(root, messages);
        let (files, incomplete) = match timeout(
            FINISH_LIMIT,
            self.finish(root, evidence, now + FINISH_LIMIT),
        )
        .await
        {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => (vec![], Some(Incomplete::ScanFailed)),
            Err(_) => (vec![], Some(Incomplete::Limit)),
        };
        let mut changes = TurnChanges {
            id: uuid::Uuid::now_v7().to_string(),
            message_count,
            files: files.len(),
            incomplete,
            ..Default::default()
        };
        for file in &files {
            match file.lines {
                Some((added, removed)) => {
                    changes.added += added;
                    changes.removed += removed;
                }
                None => changes.uncounted += 1,
            }
        }
        if !files.is_empty() {
            if let Some(path) = session {
                let id = changes.id.clone();
                if !matches!(
                    tokio::task::spawn_blocking(move || crate::session::changes::save(
                        &path, &id, &files
                    ))
                    .await,
                    Ok(Ok(()))
                ) {
                    tracing::warn!("could not save workspace change details");
                }
            } else {
                changes.inline = Some(files.into());
            }
        }
        tracing::debug!(files=changes.files,elapsed_ms=now.elapsed().as_millis(),incomplete=?changes.incomplete,"workspace changes");
        changes
    }
}

#[cfg(test)]
mod tests;
