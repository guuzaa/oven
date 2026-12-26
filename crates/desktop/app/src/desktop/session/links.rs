use super::Session;
use crate::desktop::{Desktop, Key, LocalSessionId, Tool, view::transcript::Marks};
use crate::i18n::error::describe;
use crate::model::{Block, BlockKind, Frame, History};
use gpui::Context;
use oven_store::chat::{self, Anchor, Link, MessageKey};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

const READ_BUDGET: Duration = Duration::from_millis(100);

#[derive(Default, PartialEq)]
enum LinkState {
    #[default]
    Ready,
    Loading,
    Unavailable,
}

#[derive(Default)]
pub(in crate::desktop) struct Chat {
    pub origin: Option<Arc<Anchor>>,
    pub links: Arc<Vec<Link>>,
    projected: Weak<History>,
    state: LinkState,
}

pub(in crate::desktop) struct Citation {
    pub anchor: Arc<Anchor>,
    pub span: std::ops::Range<usize>,
}

pub(super) struct Citations {
    pub items: Vec<Citation>,
    pub text: String,
}

impl Chat {
    pub fn unavailable(&self) -> bool {
        self.state == LinkState::Unavailable
    }

    pub fn ready(&self) -> bool {
        self.state == LinkState::Ready
    }

    fn loaded(&mut self, key: &str, mut links: Vec<Link>) {
        self.state = LinkState::Ready;
        // Submissions may have been confirmed during the read.
        for local in self.links.iter() {
            if !links.contains(local) {
                links.push(local.clone());
            }
        }
        if let Some(parent) = links.iter().find(|link| link.side() && link.target == key) {
            self.origin = Some(parent.anchor.clone());
        }
        self.links = Arc::new(links);
        self.projected = Weak::new();
    }

    fn add(&mut self, session: &str, link: &Link) {
        if link.side() && link.target == session {
            self.origin = Some(link.anchor.clone());
        }
        if (link.anchor.session == session || link.target == session) && !self.links.contains(link)
        {
            Arc::make_mut(&mut self.links).push(link.clone());
            self.projected = Weak::new();
        }
    }
}

pub(in crate::desktop) fn message_key(rows: &[Arc<Block>], raw: usize) -> Option<MessageKey> {
    let row = rows.get(raw)?;
    let index = row.message_index.or(row.archive_index)?;
    let block = rows[..raw]
        .iter()
        .rev()
        .take_while(|other| {
            other.message_index == row.message_index && other.archive_index == row.archive_index
        })
        .count();
    Some(MessageKey {
        index,
        block,
        timestamp: row.timestamp_ms?,
        digest: Sha256::digest(row.body.as_bytes()).into(),
    })
}

pub(in crate::desktop) fn locate(rows: &[Arc<Block>], key: &MessageKey) -> Option<usize> {
    rows.iter().enumerate().find_map(|(raw, row)| {
        if row.timestamp_ms != Some(key.timestamp)
            || (row.message_index != Some(key.index) && row.archive_index.is_none())
        {
            return None;
        }
        let actual = message_key(rows, raw)?;
        (actual.block == key.block && actual.digest == key.digest).then_some(raw)
    })
}

impl Session {
    // Match the actual committed user block before settlement drops the submitted draft.
    pub(in crate::desktop) fn confirmed_links(&mut self, frame: &Frame) -> Vec<Link> {
        let mut links = Vec::new();
        let Some(target) = frame
            .levels
            .session
            .id
            .as_ref()
            .filter(|_| frame.levels.session.persisted)
        else {
            return links;
        };
        let rows = &frame.history.blocks;
        let mut next = 0;
        for sent in &mut self.composer.sent {
            let Some(citations) = &sent.citations else {
                continue;
            };
            if sent
                .command
                .is_none_or(|n| frame.failed_submissions.contains(&n))
            {
                continue;
            }
            let Some(raw) = (next..rows.len()).find(|&raw| {
                let row = &rows[raw];
                row.kind == BlockKind::User
                    && row.message_index.is_some_and(|i| i >= sent.before)
                    && row.body.trim() == citations.text.trim()
            }) else {
                continue;
            };
            let Some(message) = message_key(rows, raw) else {
                continue;
            };
            next = raw + 1;
            let Some(citations) = sent.citations.take() else {
                continue;
            };
            let submitted = citations.text.len() - citations.text.trim_start().len();
            let saved = rows[raw].body.len() - rows[raw].body.trim_start().len();
            for item in citations.items {
                let start = (item.span.start - submitted) + saved;
                links.push(Link {
                    span: start..(start + item.span.len()).min(rows[raw].body.len()),
                    anchor: item.anchor,
                    target: target.clone(),
                    message: message.clone(),
                });
            }
        }
        links
    }
}

async fn database<T: Send + 'static>(
    job: impl FnOnce(&Path) -> oven_store::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    let home = oven_app::dirs::config_home()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    Ok(oven_store::blocking(move || job(&home)).await?)
}

// Include worker queueing in the budget. A blocking operation can finish after
// its receiver expires, so never publish a result past the deadline.
fn best_effort<T: Send + 'static>(
    job: impl FnOnce(Instant) -> Option<T> + Send + 'static,
) -> impl Future<Output = Option<T>> + Send {
    let deadline = Instant::now() + READ_BUDGET;
    async move {
        let work = tokio::task::spawn_blocking(move || {
            if Instant::now() >= deadline {
                return None;
            }
            job(deadline)
        });
        let result = tokio::time::timeout_at(deadline.into(), work)
            .await
            .ok()?
            .ok()?;
        result.filter(|_| Instant::now() < deadline)
    }
}

impl Desktop {
    pub(in crate::desktop) fn load_parents(&self, cx: &mut Context<Self>) {
        let task = self.workers.read(best_effort(|deadline| {
            #[cfg(test)]
            crate::desktop::render_bench::chat::event("parents_worker");
            let result = chat::parents_until(&oven_app::dirs::config_home()?, Some(deadline));
            #[cfg(test)]
            crate::desktop::render_bench::chat::event(match &result {
                Ok(_) => "parents_loaded",
                Err(oven_store::Error::Sql(_)) => "parents_sql_error",
                Err(oven_store::Error::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut => {
                    "parents_timeout"
                }
                Err(_) => "parents_error",
            });
            result.ok()
        }));
        Self::on_task(task, cx, |s, result, _| {
            let Ok(Some(parents)) = result else {
                #[cfg(test)]
                crate::desktop::render_bench::chat::event("parents_skipped");
                return;
            };
            for (child, parent) in parents {
                if !s.sidebar.removed(&child) && !s.sidebar.removed(&parent) {
                    s.sidebar.parents.entry(child).or_insert(parent);
                }
            }
            s.sidebar.invalidate();
        });
    }

    pub(in crate::desktop) fn load_links(&mut self, id: LocalSessionId, cx: &mut Context<Self>) {
        let session = self.sessions.get_mut(&id).unwrap();
        let Some(key) = session.saved_id().map(str::to_owned) else {
            return;
        };
        #[cfg(test)]
        crate::desktop::render_bench::chat::event("submit");
        session.chat.state = LinkState::Loading;
        let saved = key.clone();
        let history = session.frame.history.clone();
        let snapshot = Arc::downgrade(&history);
        let archived = session.frame.levels.session.archive.is_some();
        let theme = self.theme;
        let task = self.workers.read(best_effort(move |deadline| {
            #[cfg(test)]
            crate::desktop::render_bench::chat::event("worker");
            let home = oven_app::dirs::config_home()?;
            let links = chat::links_until(&home, &saved, Some(deadline)).ok()?;
            #[cfg(test)]
            crate::desktop::render_bench::chat::event("sql");
            let marks = Marks::project(&saved, &links, &history, archived, theme, deadline)?;
            #[cfg(test)]
            crate::desktop::render_bench::chat::event("project");
            Some((links, marks))
        }));
        Self::on_task(task, cx, move |s, result, cx| {
            #[cfg(test)]
            crate::desktop::render_bench::chat::event("dispatch");
            s.finish_links(id, &key, snapshot, result.ok().flatten());
            if !s.navigation.loading() && s.active == Some(id) {
                s.route_side(id, cx);
            } else if s.side_id() == Some(id) {
                s.reveal_side(id);
            }
        });
    }

    fn finish_links(
        &mut self,
        id: LocalSessionId,
        key: &str,
        snapshot: Weak<History>,
        result: Option<(Vec<Link>, Marks)>,
    ) {
        let Some(session) = self
            .sessions
            .get_mut(&id)
            .filter(|c| c.saved_id() == Some(key))
        else {
            return;
        };
        let Some((mut links, marks)) = result else {
            // Without a known parent status the side-chat action stays hidden.
            session.chat.state = LinkState::Unavailable;
            return;
        };
        let count = links.len();
        links.retain(|link| {
            !self.sidebar.removed(&link.target) && !self.sidebar.removed(&link.anchor.session)
        });
        // A successful session read can repair a missed startup snapshot.
        for link in links.iter().filter(|link| link.side()) {
            if !self.sidebar.parents.contains_key(&link.target) {
                self.sidebar
                    .parents
                    .insert(link.target.clone(), link.anchor.session.clone());
                self.sidebar.invalidate();
            }
        }
        let current = session.chat.links.is_empty()
            && count == links.len()
            && snapshot.as_ptr() == Arc::as_ptr(&session.frame.history);
        session.chat.loaded(key, links);
        if current {
            session.chat.projected = snapshot;
            session.reading.set_marks(marks);
        }
        if session.chat.origin.is_some() {
            self.sidebar.invalidate();
        }
    }

    pub(in crate::desktop) fn refresh_marks(&mut self, id: LocalSessionId, cx: &mut Context<Self>) {
        let session = self.sessions.get_mut(&id).unwrap();
        if session.chat.projected.as_ptr() == Arc::as_ptr(&session.frame.history) {
            return;
        }
        let history = session.frame.history.clone();
        session.chat.projected = Arc::downgrade(&history);
        session.reading.set_marks(Marks::default());
        if session.chat.links.is_empty() {
            return;
        }
        let Some(key) = session.saved_id().map(str::to_owned) else {
            return;
        };
        let links = session.chat.links.clone();
        let snapshot = Arc::downgrade(&history);
        let version = Arc::downgrade(&links);
        let archived = session.frame.levels.session.archive.is_some();
        let theme = self.theme;
        let task = self.workers.read(best_effort(move |deadline| {
            Marks::project(&key, &links, &history, archived, theme, deadline)
        }));
        Self::on_task(task, cx, move |s, result, _| {
            if let Ok(Some(marks)) = result
                && let Some(session) = s.sessions.get_mut(&id)
                && snapshot.as_ptr() == Arc::as_ptr(&session.frame.history)
                && version.as_ptr() == Arc::as_ptr(&session.chat.links)
            {
                session.reading.set_marks(marks);
            }
        });
    }

    pub(in crate::desktop) fn save_links(&mut self, mut links: Vec<Link>, cx: &mut Context<Self>) {
        links.retain(|link| {
            !self.sidebar.removed(&link.target) && !self.sidebar.removed(&link.anchor.session)
        });
        if links.is_empty() {
            return;
        }
        for link in &links {
            if link.side() {
                self.sidebar
                    .parents
                    .insert(link.target.clone(), link.anchor.session.clone());
                self.sidebar.invalidate();
            }
            for session in self.sessions.values_mut() {
                if let Some(key) = &session.frame.levels.session.id {
                    session.chat.add(key, link);
                }
            }
        }
        let job = self
            .workers
            .background(database(move |home| chat::save(home, &links)));
        Self::on_result(job, cx, |s, result, _| {
            if let Err(e) = result {
                s.error = Some(describe(Key::SaveLinkFailed, e));
            }
        });
    }

    pub(in crate::desktop) fn forget_links(&mut self, key: &str) {
        self.sidebar
            .parents
            .retain(|child, parent| child != key && parent != key);
        for session in self.sessions.values_mut() {
            session
                .dock
                .tabs
                .retain(|t| !matches!(t, Tool::SavedChat(id) if id == key));
            let chat = &mut session.chat;
            if chat.origin.as_ref().is_some_and(|a| a.session == key) {
                chat.origin = None;
            }
            Arc::make_mut(&mut chat.links)
                .retain(|link| link.target != key && link.anchor.session != key);
            chat.projected = Weak::new();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Anchor, Arc, Link, LinkState, Marks, best_effort, message_key};
    use crate::desktop::gpui_tests::fixture::Ui;
    use crate::model::{Block, BlockKind};
    use gpui::TestAppContext;

    #[tokio::test]
    async fn late_result_is_discarded_without_waiting_for_blocking_work() {
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let result = best_effort(move |_| {
            wait.recv().ok()?;
            Some(123)
        })
        .await;
        assert_eq!(result, None);
        drop(release);
    }

    #[gpui::test]
    fn session_snapshot_repairs_missing_tree_without_reviving_deleted_children(
        cx: &mut TestAppContext,
    ) {
        Ui::new(cx).step(|desktop, _, _| {
            let id = desktop.active.unwrap();
            let session = desktop.sessions.get_mut(&id).unwrap();
            session.frame.levels.session.id = Some("parent".into());
            session.frame.levels.session.persisted = true;
            let mut answer = Block::new(BlockKind::Assistant, "text");
            answer.message_index = Some(1);
            answer.timestamp_ms = Some(123);
            let key = message_key(&[Arc::new(answer)], 0).unwrap();
            let link = |target: &str| Link {
                anchor: Arc::new(Anchor {
                    session: "parent".into(),
                    message: key.clone(),
                    start: 0,
                    text: "text".into(),
                }),
                target: target.into(),
                message: key.clone(),
                span: 0..4,
            };
            let snapshot = Arc::downgrade(&session.frame.history);
            desktop.sidebar.begin_delete("deleted".into());
            desktop.finish_links(
                id,
                "parent",
                snapshot,
                Some((
                    vec![link("child"), link("deleted"), link("parent")],
                    Marks::default(),
                )),
            );
            assert_eq!(desktop.sidebar.parents.len(), 1);
            assert_eq!(desktop.sidebar.parents["child"], "parent");
        });
    }

    #[gpui::test]
    fn unavailable_links_leave_transcript_and_draft_usable(cx: &mut TestAppContext) {
        let mut ui = Ui::new(cx);
        ui.step(|desktop, _, cx| {
            let id = desktop.active.unwrap();
            let session = desktop.sessions.get_mut(&id).unwrap();
            let mut frame = session.frame.clone();
            frame.levels.session.id = Some("saved".into());
            frame.levels.session.persisted = true;
            let mut answer = Block::new(BlockKind::Assistant, "answer");
            answer.message_index = Some(1);
            answer.timestamp_ms = Some(123);
            Arc::make_mut(&mut frame.history).blocks = vec![Arc::new(answer)];
            session.update(frame, cx);
            session
                .composer
                .draft
                .update(cx, |field, cx| field.set("draft".into(), cx));
            session.chat.state = LinkState::Loading;
            let snapshot = Arc::downgrade(&session.frame.history);
            desktop.finish_links(id, "stale", snapshot.clone(), None);
            assert!(desktop.sessions[&id].chat.state == LinkState::Loading);
            desktop.finish_links(id, "saved", snapshot, None);
            assert!(desktop.error.is_none());
            let session = &desktop.sessions[&id];
            assert!(session.chat.unavailable());
            assert!(!session.chat.ready());
            assert_eq!(session.frame.history.blocks[0].body, "answer");
            assert_eq!(session.composer.draft.read(cx).text, "draft");
            assert!(session.chat.origin.is_none());
        });
    }
}
