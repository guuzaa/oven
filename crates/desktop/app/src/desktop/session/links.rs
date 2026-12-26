use super::Session;
use crate::desktop::{Desktop, Key, LocalSessionId};
use crate::i18n::error::describe;
use crate::model::{Block, BlockKind, Frame, History};
use gpui::Context;
use oven_store::chat::{self, Anchor, Link, MessageKey};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{Arc, Weak},
};

#[derive(Default)]
pub(in crate::desktop) struct Chat {
    pub origin: Option<Arc<Anchor>>,
    pub context: Option<(gpui::SharedString, std::ops::Range<usize>)>,
    pub links: Vec<Link>,
    pub projected: Weak<History>,
    pub loading: bool,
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
    fn add(&mut self, session: &str, link: &Link) {
        if link.side() && link.target == session {
            self.origin = Some(link.anchor.clone());
        }
        if (link.anchor.session == session || link.target == session) && !self.links.contains(link)
        {
            self.links.push(link.clone());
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

impl Desktop {
    pub(in crate::desktop) fn load_parents(&self, cx: &mut Context<Self>) {
        Self::on_result(
            self.workers.read(database(chat::parents)),
            cx,
            |s, result, _| match result {
                Ok(parents) => {
                    for (child, parent) in parents {
                        if !s.sidebar.removed(&child) && !s.sidebar.removed(&parent) {
                            s.sidebar.parents.insert(child, parent);
                        }
                    }
                    s.sidebar.invalidate();
                }
                Err(e) => s.error = Some(describe(Key::HistoryFailed, e)),
            },
        );
    }

    pub(in crate::desktop) fn load_links(&mut self, id: LocalSessionId, cx: &mut Context<Self>) {
        let session = self.sessions.get_mut(&id).unwrap();
        let Some(key) = session.saved_id().map(str::to_owned) else {
            return;
        };
        session.chat.loading = true;
        let saved = key.clone();
        let task = self
            .workers
            .read(database(move |home| chat::links(home, &saved)));
        Self::on_result(task, cx, move |s, result, _| {
            let Some(session) = s
                .sessions
                .get_mut(&id)
                .filter(|c| c.saved_id() == Some(&key))
            else {
                return;
            };
            let links = match result {
                Ok(links) => links,
                Err(e) => {
                    s.error = Some(describe(Key::HistoryFailed, e));
                    return;
                }
            };
            session.chat.loading = false;
            for link in links {
                if !s.sidebar.removed(&link.target) && !s.sidebar.removed(&link.anchor.session) {
                    session.chat.add(&key, &link);
                }
            }
            s.sidebar.invalidate();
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
            let chat = &mut session.chat;
            if chat.origin.as_ref().is_some_and(|a| a.session == key) {
                chat.origin = None;
                chat.context = None;
            }
            chat.links
                .retain(|link| link.target != key && link.anchor.session != key);
            chat.projected = Weak::new();
        }
    }
}
