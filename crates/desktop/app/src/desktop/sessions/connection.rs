use crate::desktop::{Desktop, Key, LocalSessionId, NOTICE_DURATION, Panel, Session, runtime};
use crate::i18n::error::describe;
use crate::model::Frame;
use gpui::{Context, Pixels, Point};
use oven_client::TurnEnd;
use oven_store::chat::Anchor;
use std::{path::PathBuf, sync::Arc, time::SystemTime};
use tokio::sync::oneshot;

#[derive(Default)]
pub(in crate::desktop) struct OpenRequest {
    pub(in crate::desktop) root: PathBuf,
    inherited: Option<runtime::Access>,
    id: Option<String>,
    modified: Option<SystemTime>,
    origin: Option<Arc<Anchor>>,
    at: Option<Point<Pixels>>,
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
                ..Default::default()
            },
            cx,
        )
    }

    // The render harness starts with a one-off sandbox. Its fixtures always
    // belong to that same root and must never prompt or save a decision.
    #[cfg(test)]
    pub(in crate::desktop) fn open_benchmark_session(&mut self, id: &str, cx: &mut Context<Self>) {
        let session = self
            .active_session()
            .expect("benchmark requires a workspace");
        assert!(matches!(session.access, runtime::Access::Sandbox));
        self.start_open(
            OpenRequest {
                root: session.root.clone(),
                inherited: Some(session.access.clone()),
                id: Some(id.to_owned()),
                ..Default::default()
            },
            cx,
        );
    }

    pub(super) fn replace_deleted_session(
        &mut self,
        root: PathBuf,
        access: runtime::Access,
        cx: &mut Context<Self>,
    ) {
        self.start_open(
            OpenRequest {
                root,
                inherited: Some(access),
                ..Default::default()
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
                origin: Some(anchor),
                ..Default::default()
            },
            cx,
        );
    }

    pub(in crate::desktop) fn open_side_chat(
        &mut self,
        id: Option<String>,
        anchor: Arc<Anchor>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(parent) = self.active_session().filter(|c| {
            c.saved_id() == Some(&anchor.session) && c.chat.origin.is_none() && c.chat.ready()
        }) else {
            return;
        };
        let root = parent.root.clone();
        if id.is_none()
            && let Some((&child, _)) = self
                .sessions
                .iter()
                .find(|(_, c)| c.saved_id().is_none() && c.chat.origin.as_ref() == Some(&anchor))
        {
            self.show_side(child, at, cx);
            return;
        }
        self.start_open(
            OpenRequest {
                root,
                id,
                inherited: Some(parent.access.clone()),
                origin: Some(anchor),
                at: Some(at),
                ..Default::default()
            },
            cx,
        );
    }

    pub(in crate::desktop) fn start_open(&mut self, request: OpenRequest, cx: &mut Context<Self>) {
        self.dismiss_project_review(cx);
        let OpenRequest { root, id, .. } = &request;
        if request.at.is_some()
            && !request.origin.as_ref().is_some_and(|origin| {
                self.active_session()
                    .is_some_and(|parent| parent.saved_id() == Some(&origin.session))
            })
        {
            return;
        }
        if self.deleting.as_ref() == Some(root) {
            return;
        }
        self.dismiss_side(None);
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
                if let Some(at) = request.at {
                    // The parent may have loaded the link while the child's read timed out.
                    self.sessions.get_mut(&i).unwrap().chat.origin = request.origin;
                    self.show_side(i, at, cx);
                    return;
                }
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
        if let Some(access) = request.inherited.clone() {
            self.open_checked(request, access, cx);
        } else {
            self.review_project(request, cx);
        }
    }

    pub(in crate::desktop) fn open_checked(
        &mut self,
        mut request: OpenRequest,
        access: runtime::Access,
        cx: &mut Context<Self>,
    ) {
        match &access {
            runtime::Access::Saved(grant) => request.root = grant.path().to_owned(),
            runtime::Access::Temporary(root) => request.root = root.path().to_owned(),
            runtime::Access::Sandbox => {}
        }
        let OpenRequest { root, id, .. } = &request;
        self.failed_open = None;
        self.error = None;
        cx.notify();
        let opening = self.navigation.begin(id.as_deref());
        if let Some(at) = request.at
            && let Some(child) = self.navigation.pending
        {
            self.navigation.popup = Some(super::side::Popup { child, at });
        }
        let Some(i) = opening else { return };
        let prior = self.navigation.take_shutdown(id.as_deref());
        let (rx, done) = self.workers.open(root.clone(), id.clone(), prior, access);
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
            connection,
        } = workspace;
        // The session may be ready before the sidebar's history scan.
        let (id, modified) = session.unzip();
        let request = OpenRequest {
            root,
            id,
            modified,
            ..Default::default()
        };
        let Some((ready, done)) = connection else {
            if self.navigation.finish(i, None) {
                self.start_open(request, cx);
            }
            return;
        };
        if let Some(key) = &request.id {
            self.navigation.opening.entry(key.clone()).or_insert(i);
        }
        self.wait_for_open(i, request, ready, done, cx);
    }

    fn wait_for_open(
        &mut self,
        i: LocalSessionId,
        request: OpenRequest,
        rx: oneshot::Receiver<anyhow::Result<runtime::Connection>>,
        done: oneshot::Receiver<()>,
        cx: &mut Context<Self>,
    ) {
        // Read through the same queue as writes so a quick reopen never sees
        // a deleted draft. Finish before the field accepts user input.
        let key = oven_store::drafts::Key {
            root: request.root.clone(),
            session: request.id.clone(),
            origin: request.origin.clone().filter(|_| request.id.is_none()),
        };
        let (send, load) = oneshot::channel();
        drop(
            self.workers
                .save(runtime::Preference::Draft(runtime::drafts::Job::Load(
                    key.clone(),
                    send,
                ))),
        );
        Self::on_task(
            async move { (rx.await, load.await) },
            cx,
            move |s, (connection, recovery), cx| {
                let result = connection.map_err(anyhow::Error::from).and_then(|r| r);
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
                        s.navigation.popup = None;
                        s.error = Some(describe(Key::SessionOpenFailed, e));
                        s.failed_open = Some(request);
                        return;
                    }
                };

                s.attach_session(i, request, conn, done, cx);
                let session = s.sessions.get_mut(&i).unwrap();
                session.restore_draft(key, recovery.ok().and_then(Result::ok), s.theme, cx);
            },
        );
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
            ..
        } = request;
        // Opening a session is not activity. A pending scan can supply its timestamp later.
        let modified = id
            .as_ref()
            .and_then(|id| self.sidebar.history(&root)?.get(id))
            .map(|item| item.modified)
            .or(modified);
        let frame = conn.frames.borrow_and_update().clone();
        let mut session =
            Session::new(i, root, modified, frame, (conn.send, done), conn.memory, cx);
        session.access = conn.access;
        let mut reveal = origin.filter(|a| !self.sidebar.removed(&a.session));
        if id.is_none() || self.navigation.popup.is_some() {
            session.chat.origin = reveal.take();
        }
        session.visible = Some(conn.visible);
        session.viewport = Some(conn.viewport);
        session.retry_writer = Some(conn.retry_writer);
        session.rename = Some(conn.rename);
        if id.is_none()
            && let Some(mode) = cx.global::<runtime::preferences::General>().mode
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
        if let Some(popup) = &self.navigation.popup
            && popup.child == i
        {
            self.show_side(i, popup.at, cx);
        } else {
            self.show_session(i, cx);
        }
        if let Some(anchor) = reveal {
            self.reveal_anchor(&anchor);
        }
        Self::watch(conn.frames, cx, move |s, frame, cx| {
            s.apply_frame(i, frame, cx)
        });
    }

    pub(in crate::desktop) fn observe_attachments(
        &self,
        i: LocalSessionId,
        field: &gpui::Entity<crate::desktop::Field>,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe(
            field,
            move |s, _, event: &oven_app::images::ClipboardImages, cx| {
                s.paste_images(i, event.clone(), cx);
            },
        )
        .detach();
        cx.subscribe(
            field,
            move |s, _, event: &crate::ui::input::inline::InvalidInsert, cx| {
                if let Some(session) = s.sessions.get_mut(&i) {
                    session.local_error(event.0.clone());
                    cx.notify();
                }
            },
        )
        .detach();
    }

    pub(in crate::desktop) fn observe_composer(&self, i: LocalSessionId, cx: &mut Context<Self>) {
        self.observe_attachments(i, &self.sessions[&i].composer.draft, cx);
        cx.observe(&self.sessions[&i].composer.draft, move |s, _, cx| {
            s.backup_draft(i, cx);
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
        let (ready, done) = self.workers.open(
            session.root.clone(),
            Some(saved),
            None,
            session.access.clone(),
        );
        session.done = done;
        Self::on_result(ready, cx, move |s, result, cx| {
            let Some(session) = s.sessions.get_mut(&i) else {
                return;
            };
            session.reconnecting = false;
            match result {
                Ok(conn) => {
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

    fn schedule_notice_expiry(
        i: LocalSessionId,
        duration: std::time::Duration,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |view, cx| {
            cx.background_executor().timer(duration).await;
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
        if self.active == Some(i)
            && (session.frame.levels.session.id != frame.levels.session.id
                || frame.history.blocks.len() < session.frame.history.blocks.len())
        {
            self.preview = None;
            self.pictures.clear(cx);
        }
        let was_draft = session.saved_id().is_none();
        let was_running = session.frame.levels.phase.is_active();
        let old = session.panel();
        let configuring = session.setup.configuring;
        let settings_dialog = session.in_settings();
        let pending = session.pending().map(|p| p.id);
        let notify = frame.notice != session.frame.notice;
        let duration = frame
            .notice
            .as_ref()
            .and_then(|(text, _)| oven_app::PermissionSettings::notice_duration(text))
            .unwrap_or(NOTICE_DURATION);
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
        let popup = self.navigation.popup.as_ref().is_some_and(|p| p.child == i);
        if self.active != Some(i) && !popup {
            session.set_visible(false);
        }
        if self.active == Some(i) && settings_dialog && !session.in_settings() {
            self.preferences.expanded_provider = session.current_model_group();
            self.preferences.open = true;
            self.refocus = true;
        }
        let pending_changed = pending != session.pending().map(|p| p.id);
        let status_changed =
            was_running != session.frame.levels.phase.is_active() || pending_changed;
        if status_changed {
            self.sidebar.invalidate();
        }
        if (self.active == Some(i) || popup)
            && !self.preferences.open
            && self.editor.is_none()
            && !self.sidebar.filtering
            && (old != session.panel()
                || pending_changed
                || configuring && session.setup.invalid.is_some())
        {
            self.refocus = true
        }
        let pin_changed = self.sidebar.promote(i, session);
        let first_save = was_draft && session.saved_id().is_some();
        if pin_changed {
            self.save_pins(cx);
        }
        self.save_links(links, cx);
        if changed || first_save {
            self.backup_draft(i, cx);
        }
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
            Self::schedule_notice_expiry(i, duration, cx);
        }
        // Background token deltas change no visible rows. Keep processing
        // their snapshots, but repaint only on a sidebar or active session change.
        if self.active == Some(i)
            || self.side_id() == Some(i)
            || status_changed
            || self.sidebar.revision != sidebar_revision
        {
            cx.notify();
        }
    }
}
