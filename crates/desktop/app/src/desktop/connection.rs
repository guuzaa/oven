use super::*;
use crate::model::Frame;
use tokio::sync::{oneshot, watch};

pub(super) struct OpenRequest {
    root: PathBuf,
    id: Option<String>,
    draft: Option<branch::Draft>,
}

impl Desktop {
    pub(super) fn open(&mut self, root: PathBuf, id: Option<String>, cx: &mut Context<Self>) {
        self.open_with_draft(root, id, None, cx)
    }
    pub(super) fn open_with_draft(
        &mut self,
        root: PathBuf,
        id: Option<String>,
        draft: Option<branch::Draft>,
        cx: &mut Context<Self>,
    ) {
        self.start_open(OpenRequest { root, id, draft }, cx)
    }

    pub(super) fn start_open(&mut self, request: OpenRequest, cx: &mut Context<Self>) {
        let OpenRequest { root, id, draft } = request;
        if self.deleting.as_ref() == Some(&root) {
            return;
        }
        if id.is_none()
            && draft.is_none()
            && let Some(i) = self.navigation.most_recent(|i| {
                let chat = &self.chats[&i];
                chat.root == root && self.sidebar.project_draft(chat)
            })
        {
            self.chats.get_mut(&i).unwrap().switch_panel(Panel::Chat);
            self.activate(i, cx);
            return;
        }
        if let Some(id) = &id
            && let Some(i) = self
                .chats
                .iter()
                .find_map(|(&i, c)| (c.frame.levels.session.id.as_ref() == Some(id)).then_some(i))
        {
            self.activate(i, cx);
            return;
        }
        if id.as_ref().is_some_and(|key| self.sidebar.removed(key)) {
            return;
        }
        self.failed_open = None;
        self.error = None;
        cx.notify();
        let Some(i) = self.navigation.begin(id.as_deref()) else {
            return;
        };
        let prior = self.navigation.take_shutdown(id.as_deref());
        let (rx, done) = self.workers.open(root.clone(), id.clone(), prior);
        self.wait_for_open(i, OpenRequest { root, id, draft }, rx, done, cx);
    }

    pub(super) fn resume_open(
        &mut self,
        i: ChatId,
        project: runtime::Opening,
        cx: &mut Context<Self>,
    ) {
        let runtime::Opening { root, ready, done } = project;
        self.wait_for_open(
            i,
            OpenRequest {
                root,
                id: None,
                draft: None,
            },
            ready,
            done,
            cx,
        );
    }

    fn wait_for_open(
        &mut self,
        i: ChatId,
        request: OpenRequest,
        mut rx: oneshot::Receiver<anyhow::Result<runtime::Connection>>,
        done: oneshot::Receiver<()>,
        cx: &mut Context<Self>,
    ) {
        let apply = move |s: &mut Self,
                          result: anyhow::Result<runtime::Connection>,
                          cx: &mut Context<Self>| {
            let OpenRequest { root, id, draft } = request;
            if !s.navigation.finish(i, id.as_deref()) {
                if result.is_ok() {
                    drop(result);
                    s.navigation.track_shutdown(id, done);
                }
                return;
            }

            let conn = match result {
                Ok(c) => c,
                Err(e) => {
                    s.error = Some(match e.downcast_ref::<runtime::OpenError>() {
                        Some(error) => error.0.into(),
                        None => e.to_string().into(),
                    });
                    s.failed_open = Some(OpenRequest { root, id, draft });
                    return;
                }
            };

            s.attach_chat(i, OpenRequest { root, id, draft }, conn, done, cx);
        };
        if let Ok(result) = rx.try_recv() {
            apply(self, result, cx);
        } else {
            Self::on_result(rx, cx, apply);
        }
    }
    fn attach_chat(
        &mut self,
        i: ChatId,
        request: OpenRequest,
        mut conn: runtime::Connection,
        done: oneshot::Receiver<()>,
        cx: &mut Context<Self>,
    ) {
        let OpenRequest { root, id, draft } = request;
        // A new branch may open before its first background history scan.
        let modified = match &id {
            None => Some(std::time::SystemTime::now()),
            Some(id) => self
                .sidebar
                .history(&root)
                .and_then(|entries| entries.get(id))
                .map(|item| item.modified)
                .or_else(|| Some(std::time::SystemTime::now())),
        };
        let frame = conn.frames.borrow_and_update().clone();
        let mut chat = Chat::new(root, modified, frame, conn.send, conn.memory, done, cx);
        chat.visible = Some(conn.visible);
        chat.retry_writer = Some(conn.retry_writer);
        chat.rename = Some(conn.rename);
        self.chats.insert(i, chat);
        if id.is_none()
            && let Some(mode) = cx.global::<runtime::preferences::General>().mode
        {
            let chat = self.chats.get_mut(&i).unwrap();
            if chat.frame.modes.contains(&mode) {
                chat.select_mode(mode);
            }
        }
        self.observe_composer(i, cx);
        if let Some(branch::Draft { text, images }) = draft {
            self.chats.get_mut(&i).unwrap().composer.attachments.images = images;
            self.chats[&i]
                .composer
                .draft
                .update(cx, |f, cx| f.set(text, cx));
        }
        self.show_chat(i, cx);
        Self::watch_frames(i, conn.frames, cx);
    }

    fn observe_composer(&self, i: ChatId, cx: &mut Context<Self>) {
        cx.subscribe(
            &self.chats[&i].composer.draft,
            move |s, _, event: &crate::ui::input::PasteImage, cx| {
                s.paste_image(i, event.0.clone(), cx);
            },
        )
        .detach();
        cx.observe(&self.chats[&i].composer.draft, move |s, _, cx| {
            s.refresh_mentions(i, cx);
            cx.notify();
        })
        .detach();
    }

    pub(super) fn reconnect_chat(&mut self, i: ChatId, cx: &mut Context<Self>) {
        let chat = self.chats.get_mut(&i).unwrap();
        let Some(session) = chat.frame.levels.session.id.clone() else {
            return;
        };
        if chat.reconnecting {
            return;
        }
        chat.reconnecting = true;
        let (ready, done) = self.workers.open(chat.root.clone(), Some(session), None);
        chat.done = done;
        Self::on_result(ready, cx, move |s, result, cx| {
            let Some(chat) = s.chats.get_mut(&i) else {
                return;
            };
            chat.reconnecting = false;
            match result {
                Ok(conn) => {
                    // Navigation may have moved on while the session was opening.
                    conn.visible.send_replace(s.active == Some(i));
                    let mut frames = chat.reconnect(conn);
                    s.apply_frame(i, frames.borrow_and_update().clone(), cx);
                    Self::watch_frames(i, frames, cx);
                }
                Err(e) => chat.local_error(e.to_string()),
            }
        });
    }

    fn watch_frames(i: ChatId, mut frames: watch::Receiver<Frame>, cx: &mut Context<Self>) {
        cx.spawn(async move |view, cx| {
            while frames.changed().await.is_ok() {
                let frame = frames.borrow_and_update().clone();
                if view
                    .update(cx, |s, cx| s.apply_frame(i, frame, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn schedule_notice_expiry(i: ChatId, cx: &mut Context<Self>) {
        cx.spawn(async move |view, cx| {
            cx.background_executor().timer(NOTICE_DURATION).await;
            let _ = view.update(cx, |s, cx| {
                if s.active == Some(i) {
                    cx.notify();
                }
            });
        })
        .detach()
    }

    pub(super) fn apply_frame(&mut self, i: ChatId, frame: Frame, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get_mut(&i) else {
            return;
        };
        let sidebar_revision = self.sidebar.revision;
        let was_running = chat.frame.levels.phase.is_active();
        let old = chat.panel();
        let pending = chat.pending().map(|p| p.id);
        let notify = frame.notice != chat.frame.notice;
        if !Arc::ptr_eq(&frame.history, &chat.frame.history)
            || frame.levels.session != chat.frame.levels.session
        {
            self.sidebar.invalidate();
        }
        let finished = was_running && frame.levels.phase.is_idle();
        chat.update(frame, cx);
        if finished
            && self.active != Some(i)
            && let Some(id) = chat.frame.levels.session.id.as_deref()
        {
            self.sidebar.mark_finished(id);
        }
        let status_changed = was_running != chat.frame.levels.phase.is_active()
            || pending != chat.pending().map(|p| p.id);
        if self.active == Some(i)
            && !self.preferences.open
            && self.editor.is_none()
            && !self.sidebar.filtering
            && (old != chat.panel() || pending != chat.pending().map(|p| p.id))
        {
            self.refocus = true
        }
        if self.sidebar.promote(i, chat) {
            self.save_pins(cx);
        }
        if finished && self.active == Some(i) {
            self.refresh_branch(i, cx);
        }
        self.trim_chats(cx);
        if notify {
            Self::schedule_notice_expiry(i, cx);
        }
        // Background token deltas change no visible rows. Keep processing
        // their snapshots, but repaint only on a sidebar or active chat change.
        if self.active == Some(i) || status_changed || self.sidebar.revision != sidebar_revision {
            cx.notify();
        }
    }
}
