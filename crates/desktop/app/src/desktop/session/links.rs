mod confirmation;

use super::Session;
use crate::desktop::{Desktop, Key, LocalSessionId, view::transcript::Marks};
use crate::i18n::error::describe;
use crate::model::{Block, History};
use confirmation::ConfirmedLinks;
use gpui::Context;
use oven_store::chat::{self, Anchor, Link, MessageKey};
use sha2::{Digest, Sha256};
use std::{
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
    pub segments: u32,
    pub before: usize,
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

// Include worker queueing in the budget. A blocking operation can finish after
// its receiver expires, so never publish a result past the deadline.
fn best_effort<T: Send + 'static>(
    job: impl FnOnce(Instant) -> Option<T> + Send + 'static,
) -> impl Future<Output = Option<T>> + Send {
    let deadline = Instant::now() + READ_BUDGET;
    async move {
        let work = tokio::task::spawn_blocking(move || {
            if Instant::now() >= deadline {
                #[cfg(test)]
                eprintln!("snapshot chat: queue deadline");
                return None;
            }
            job(deadline)
        });
        let result = tokio::time::timeout_at(deadline.into(), work).await;
        #[cfg(test)]
        match &result {
            Err(_) => eprintln!("snapshot chat: worker deadline"),
            Ok(Err(_)) => eprintln!("snapshot chat: worker failed"),
            Ok(Ok(Some(_))) if Instant::now() >= deadline => {
                eprintln!("snapshot chat: dispatch deadline")
            }
            _ => {}
        }
        result.ok()?.ok()?.filter(|_| Instant::now() < deadline)
    }
}

impl ConfirmedLinks {
    fn save(self) -> anyhow::Result<Vec<Link>> {
        let home = oven_app::dirs::config_home()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        if !self.live.is_empty() {
            chat::save(&home, &self.live)?;
        }
        let Some(lookup) = self.archive else {
            return Ok(Vec::new());
        };
        let recovered = lookup.resolve(&home.join("sessions"))?;
        if !recovered.is_empty() {
            chat::save(&home, &recovered)?;
        }
        Ok(recovered)
    }
}

impl Desktop {
    pub(in crate::desktop) fn load_parents(&self, cx: &mut Context<Self>) {
        let task = self.workers.read(best_effort(|deadline| {
            #[cfg(test)]
            crate::desktop::render_bench::chat::event("parents_worker");
            let result = chat::parents_until(&oven_app::dirs::config_home()?, Some(deadline));
            #[cfg(test)]
            crate::runtime::tests::snapshot_failure("parents", &result);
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
            let links = chat::links_until(&home, &saved, Some(deadline));
            #[cfg(test)]
            crate::runtime::tests::snapshot_failure("links", &links);
            let links = links.ok()?;
            #[cfg(test)]
            crate::desktop::render_bench::chat::event("sql");
            let marks = Marks::project(&saved, &links, &history, archived, theme, deadline);
            #[cfg(test)]
            if marks.is_none() {
                eprintln!("snapshot links: projection deadline");
            }
            let marks = marks?;
            #[cfg(test)]
            crate::desktop::render_bench::chat::event("project");
            Some((links, marks))
        }));
        Self::on_task(task, cx, move |s, result, _| {
            #[cfg(test)]
            crate::desktop::render_bench::chat::event("dispatch");
            s.finish_links(id, &key, snapshot, result.ok().flatten());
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

    fn publish_links(&mut self, links: &mut Vec<Link>) {
        links.retain(|link| {
            !self.sidebar.removed(&link.target) && !self.sidebar.removed(&link.anchor.session)
        });
        for link in links.iter() {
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
    }

    pub(in crate::desktop) fn save_links(
        &mut self,
        mut batch: ConfirmedLinks,
        cx: &mut Context<Self>,
    ) {
        self.publish_links(&mut batch.live);
        if let Some(lookup) = &mut batch.archive {
            lookup.pending.retain(|c| {
                !self.sidebar.removed(&lookup.target)
                    && c.items
                        .iter()
                        .all(|i| !self.sidebar.removed(&i.anchor.session))
            });
        }
        if batch.live.is_empty() && batch.archive.as_ref().is_none_or(|a| a.pending.is_empty()) {
            return;
        }
        // Track lookup and write as a single job so shutdown drains both.
        let job = self
            .workers
            .background(async move { tokio::task::spawn_blocking(move || batch.save()).await? });
        Self::on_result(job, cx, |s, result, _| match result {
            Ok(mut recovered) => s.publish_links(&mut recovered),
            Err(e) => s.error = Some(describe(Key::SaveLinkFailed, e)),
        });
    }

    pub(in crate::desktop) fn forget_links(&mut self, key: &str) {
        self.sidebar
            .parents
            .retain(|child, parent| child != key && parent != key);
        for session in self.sessions.values_mut() {
            if session
                .chat
                .origin
                .as_ref()
                .is_some_and(|a| a.session == key)
            {
                session.chat.origin = None;
                if session.orphaned_side_draft() {
                    session.discard_draft(&self.workers);
                }
            }
            let chat = &mut session.chat;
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
