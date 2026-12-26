use crate::desktop::{Desktop, Key, LocalSessionId, NOTICE_DURATION, Panel, Session, runtime};
use crate::i18n::error::describe;
use crate::model::Frame;
use gpui::Context;
use oven_client::TurnEnd;
use oven_store::chat::Anchor;
use std::{path::PathBuf, sync::Arc, time::SystemTime};
use tokio::sync::oneshot;

pub(in crate::desktop) struct OpenRequest {
    root: PathBuf,
    id: Option<String>,
    modified: Option<SystemTime>,
    origin: Option<Arc<Anchor>>,
}

impl Desktop {
    pub(in crate::desktop) fn open(
        &mut self,
        root: PathBuf,
        id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.start_open(
            OpenRequest {
                root,
                id,
                modified: None,
                origin: None,
            },
            cx,
        )
    }

    pub(in crate::desktop) fn open_parent(
        &mut self,
        root: PathBuf,
        anchor: Arc<Anchor>,
        cx: &mut Context<Self>,
    ) {
        self.start_open(
            OpenRequest {
                root,
                id: Some(anchor.session.clone()),
                modified: None,
                origin: Some(anchor),
            },
            cx,
        );
    }

    pub(in crate::desktop) fn open_side_chat(
        &mut self,
        root: PathBuf,
        anchor: Arc<Anchor>,
        cx: &mut Context<Self>,
    ) {
        self.start_open(
            OpenRequest {
                root,
                id: None,
                modified: None,
                origin: Some(anchor),
            },
            cx,
        );
    }

    pub(in crate::desktop) fn start_open(&mut self, request: OpenRequest, cx: &mut Context<Self>) {
        let OpenRequest { root, id, .. } = &request;
        if self.deleting.as_ref() == Some(root) {
            return;
        }
        if id.is_none()
            && request.origin.is_none()
            && let Some(i) = self.navigation.most_recent(|i| {
                let session = &self.sessions[&i];
                &session.root == root && self.sidebar.workspace_draft(session)
            })
        {
            self.sessions
                .get_mut(&i)
                .unwrap()
                .switch_panel(Panel::Session);
            self.activate(i, cx);
            return;
        }
        if let Some(id) = id {
            if let Some(i) = self.live_session_id(id) {
                self.activate(i, cx);
                if let Some(anchor) = request.origin {
                    self.reveal_anchor(&anchor);
                }
                return;
            }
            if self.sidebar.removed(id) {
                return;
            }
        }
        self.failed_open = None;
        self.error = None;
        cx.notify();
        let Some(i) = self.navigation.begin(id.as_deref()) else {
            return;
        };
        let prior = self.navigation.take_shutdown(id.as_deref());
        let (rx, done) = self.workers.open(root.clone(), id.clone(), prior);
        self.wait_for_open(i, request, rx, done, cx);
    }

    pub(in crate::desktop) fn resume_open(
        &mut self,
        i: LocalSessionId,
        workspace: runtime::Opening,
        cx: &mut Context<Self>,
    ) {
        let runtime::Opening {
            root,
            session,
            ready,
            done,
        } = workspace;
        // The session may be ready before the sidebar's history scan.
        let (id, modified) = session.unzip();
        if let Some(key) = &id {
            self.navigation.opening.entry(key.clone()).or_insert(i);
        }
        self.wait_for_open(
            i,
            OpenRequest {
                root,
                id,
                modified,
                origin: None,
            },
            ready,
            done,
            cx,
        );
    }

    fn wait_for_open(
        &mut self,
        i: LocalSessionId,
        request: OpenRequest,
        mut rx: oneshot::Receiver<anyhow::Result<runtime::Connection>>,
        done: oneshot::Receiver<()>,
        cx: &mut Context<Self>,
    ) {
        let apply = move |s: &mut Self,
                          result: anyhow::Result<runtime::Connection>,
                          cx: &mut Context<Self>| {
            if !s.navigation.finish(i, request.id.as_deref()) {
                if result.is_ok() {
                    drop(result);
                    s.navigation.track_shutdown(request.id, done);
                }
                return;
            }

            let conn = match result {
                Ok(c) => c,
                Err(e) => {
                    s.error = Some(describe(Key::SessionOpenFailed, e));
                    s.failed_open = Some(request);
                    return;
                }
            };

            s.attach_session(i, request, conn, done, cx);
        };
        if let Ok(result) = rx.try_recv() {
            apply(self, result, cx);
        } else {
            Self::on_result(rx, cx, apply);
        }
    }
    fn attach_session(
        &mut self,
        i: LocalSessionId,
        request: OpenRequest,
        mut conn: runtime::Connection,
        done: oneshot::Receiver<()>,
        cx: &mut Context<Self>,
    ) {
        let OpenRequest {
            root,
            id,
            modified,
            origin,
        } = request;
        // Opening a session is not activity. A pending scan can supply its timestamp later.
        let modified = id
            .as_ref()
            .and_then(|id| self.sidebar.history(&root)?.get(id))
            .map(|item| item.modified)
            .or(modified);
        let frame = conn.frames.borrow_and_update().clone();
        let mut session = Session::new(root, modified, frame, conn.send, conn.memory, done, cx);
        let mut reveal = origin.filter(|a| !self.sidebar.removed(&a.session));
        if id.is_none()
            && let Some(anchor) = reveal.take()
        {
            session.chat.context = self
                .sessions
                .values()
                .find(|c| c.saved_id() == Some(&anchor.session))
                .and_then(|c| c.side_context(&anchor, self.theme));
            session.chat.origin = Some(anchor);
        }
        session.visible = Some(conn.visible);
        session.viewport = Some(conn.viewport);
        session.retry_writer = Some(conn.retry_writer);
        session.rename = Some(conn.rename);
        if id.is_none()
            && let Some(mode) = cx.global::<runtime::preferences::General>().mode
            && session.frame.modes.contains(&mode)
        {
            session.select_mode(mode);
        }
        self.sessions.insert(i, session);
        #[cfg(any(target_os = "macos", windows))]
        if let Some(browser) = conn.browser.take() {
            self.listen_browser(i, browser, cx);
        }
        self.observe_composer(i, cx);
        self.load_links(i, cx);
        self.sidebar.invalidate();
        self.show_session(i, cx);
        if let Some(anchor) = reveal {
            self.reveal_anchor(&anchor);
        }
        Self::watch(conn.frames, cx, move |s, frame, cx| {
            s.apply_frame(i, frame, cx)
        });
    }

    pub(in crate::desktop) fn observe_composer(&self, i: LocalSessionId, cx: &mut Context<Self>) {
        cx.subscribe(
            &self.sessions[&i].composer.draft,
            move |s, _, event: &oven_app::images::ClipboardImages, cx| {
                s.paste_images(i, event.clone(), cx);
            },
        )
        .detach();
        cx.subscribe(
            &self.sessions[&i].composer.draft,
            move |s, _, event: &crate::ui::input::inline::InvalidInsert, cx| {
                if let Some(session) = s.sessions.get_mut(&i) {
                    session.local_error(event.0.clone());
                    cx.notify();
                }
            },
        )
        .detach();
        cx.observe(&self.sessions[&i].composer.draft, move |s, _, cx| {
            s.refresh_mentions(i, cx);
            cx.notify();
        })
        .detach();
    }

    pub(super) fn reconnect_session(&mut self, i: LocalSessionId, cx: &mut Context<Self>) {
        let session = self.sessions.get_mut(&i).unwrap();
        let Some(saved) = session.frame.levels.session.id.clone() else {
            return;
        };
        if session.reconnecting {
            return;
        }
        session.reconnecting = true;
        let (ready, done) = self.workers.open(session.root.clone(), Some(saved), None);
        session.done = done;
        Self::on_result(ready, cx, move |s, result, cx| {
            let Some(session) = s.sessions.get_mut(&i) else {
                return;
            };
            session.reconnecting = false;
            match result {
                Ok(conn) => {
                    // Navigation may have moved on while the session was opening.
                    conn.visible.send_replace(s.active == Some(i));
                    #[cfg(any(target_os = "macos", windows))]
                    let (conn, browser) = {
                        let mut conn = conn;
                        let browser = conn.browser.take();
                        (conn, browser)
                    };
                    let mut frames = session.reconnect(conn);
                    #[cfg(any(target_os = "macos", windows))]
                    if let Some(browser) = browser {
                        s.listen_browser(i, browser, cx);
                    }
                    s.apply_frame(i, frames.borrow_and_update().clone(), cx);
                    Self::watch(frames, cx, move |s, frame, cx| s.apply_frame(i, frame, cx));
                }
                Err(e) => session.local_error(describe(Key::SessionOpenFailed, e)),
            }
        });
    }

    fn schedule_notice_expiry(i: LocalSessionId, cx: &mut Context<Self>) {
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

    pub(in crate::desktop) fn apply_frame(
        &mut self,
        i: LocalSessionId,
        frame: Frame,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.sessions.get_mut(&i) else {
            return;
        };
        let mut frame = frame;
        session.archive.attach(&mut frame, &session.frame);
        let sidebar_revision = self.sidebar.revision;
        let selected_child = session.child;
        if frame.levels.subagents != session.frame.levels.subagents {
            self.sidebar.revision += 1;
        }
        if self.active == Some(i)
            && (session.frame.levels.session.id != frame.levels.session.id
                || frame.history.blocks.len() < session.frame.history.blocks.len())
        {
            self.preview = None;
            self.pictures.clear(cx);
        }
        let first_save = session.saved_id().is_none() && frame.levels.session.persisted;
        let was_running = session.frame.levels.phase.is_active();
        let old = session.panel();
        let configuring = session.setup.configuring;
        let settings_dialog = session.in_settings();
        let pending = session.pending().map(|p| p.id);
        let notify = frame.notice != session.frame.notice;
        if !Arc::ptr_eq(&frame.history, &session.frame.history)
            || frame.levels.session != session.frame.levels.session
        {
            self.sidebar.invalidate();
        }
        let end = frame.end.filter(|end| Some(*end) != session.frame.end);
        let finished = frame.levels.phase.is_idle() && (was_running || end.is_some());
        let outcome = match end {
            Some(TurnEnd::Completed(_)) => Some(false),
            Some(TurnEnd::Failed(_)) => Some(true),
            Some(TurnEnd::Cancelled(_)) => None,
            None if finished && frame.error.is_some() => Some(true),
            _ => None,
        };
        #[cfg(any(target_os = "macos", windows))]
        if session.frame.levels.session.id != frame.levels.session.id
            || (!session.frame.levels.session.read_only && frame.levels.session.read_only)
        {
            session.dock.browser.revoke();
        }
        let changed = session.saved_id().is_some()
            && session.frame.levels.session.id != frame.levels.session.id;
        if changed {
            session.chat = Default::default();
        }
        let links = session.confirmed_links(&frame);
        session.update(frame, cx);
        if self.active == Some(i) && settings_dialog && !session.in_settings() {
            self.preferences.expanded_provider = session.current_model_group();
            self.preferences.open = true;
            self.refocus = true;
        }
        let pending_changed = pending != session.pending().map(|p| p.id);
        let status_changed =
            was_running != session.frame.levels.phase.is_active() || pending_changed;
        if self.active == Some(i)
            && !self.preferences.open
            && self.editor.is_none()
            && !self.sidebar.filtering
            && (old != session.panel()
                || selected_child != session.child
                || pending_changed
                || configuring && session.setup.invalid.is_some())
        {
            self.refocus = true
        }
        if self.sidebar.promote(i, session) {
            self.save_pins(cx);
        }
        self.save_links(links, cx);
        if changed {
            self.load_links(i, cx);
        }
        if let Some(failed) = outcome {
            let session = &self.sessions[&i];
            if let Some(id) = session.frame.levels.session.id.clone() {
                self.notify_finished(&session.root.clone(), &id, failed, end, cx);
            }
        }
        if first_save {
            self.name_new_session(i, cx);
        }
        if finished && self.active == Some(i) {
            self.refresh_branch(i, cx);
        }
        self.trim_sessions(cx);
        if notify {
            Self::schedule_notice_expiry(i, cx);
        }
        // Background token deltas change no visible rows. Keep processing
        // their snapshots, but repaint only on a sidebar or active session change.
        if self.active == Some(i) || status_changed || self.sidebar.revision != sidebar_revision {
            cx.notify();
        }
    }
}
