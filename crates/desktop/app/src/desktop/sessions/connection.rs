use crate::desktop::{Chat, ChatId, Desktop, NOTICE_DURATION, Panel, runtime};
use crate::model::Frame;
use gpui::Context;
use oven_client::TurnEnd;
use std::{path::PathBuf, sync::Arc, time::SystemTime};
use tokio::sync::oneshot;

pub(in crate::desktop) struct OpenRequest {
    root: PathBuf,
    id: Option<String>,
    modified: Option<SystemTime>,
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
            },
            cx,
        )
    }

    pub(in crate::desktop) fn start_open(&mut self, request: OpenRequest, cx: &mut Context<Self>) {
        let OpenRequest { root, id, .. } = &request;
        if self.deleting.as_ref() == Some(root) {
            return;
        }
        if id.is_none()
            && let Some(i) = self.navigation.most_recent(|i| {
                let chat = &self.chats[&i];
                &chat.root == root && self.sidebar.project_draft(chat)
            })
        {
            self.chats.get_mut(&i).unwrap().switch_panel(Panel::Chat);
            self.activate(i, cx);
            return;
        }
        if let Some(id) = id {
            if let Some(i) = self.live_chat_id(id) {
                self.activate(i, cx);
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
        i: ChatId,
        project: runtime::Opening,
        cx: &mut Context<Self>,
    ) {
        let runtime::Opening {
            root,
            session,
            ready,
            done,
        } = project;
        // The session may be ready before the sidebar's history scan.
        let (id, modified) = session.unzip();
        if let Some(key) = &id {
            self.navigation.opening.entry(key.clone()).or_insert(i);
        }
        self.wait_for_open(i, OpenRequest { root, id, modified }, ready, done, cx);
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
                    s.error = Some(match e.downcast_ref::<runtime::OpenError>() {
                        Some(error) => error.0.into(),
                        None => e.to_string().into(),
                    });
                    s.failed_open = Some(request);
                    return;
                }
            };

            s.attach_chat(i, request, conn, done, cx);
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
        let OpenRequest { root, id, modified } = request;
        // A new branch may open before its first background history scan.
        let modified = id
            .as_ref()
            .and_then(|id| self.sidebar.history(&root)?.get(id))
            .map(|item| item.modified)
            .or(modified)
            .unwrap_or_else(SystemTime::now);
        let frame = conn.frames.borrow_and_update().clone();
        let mut chat = Chat::new(
            root,
            Some(modified),
            frame,
            conn.send,
            conn.memory,
            done,
            cx,
        );
        chat.visible = Some(conn.visible);
        chat.viewport = Some(conn.viewport);
        chat.retry_writer = Some(conn.retry_writer);
        chat.rename = Some(conn.rename);
        if id.is_none()
            && let Some(mode) = cx.global::<runtime::preferences::General>().mode
            && chat.frame.modes.contains(&mode)
        {
            chat.select_mode(mode);
        }
        self.chats.insert(i, chat);
        #[cfg(any(target_os = "macos", windows))]
        if let Some(browser) = conn.browser.take() {
            self.listen_browser(i, browser, cx);
        }
        self.observe_composer(i, cx);
        self.show_chat(i, cx);
        Self::watch(conn.frames, cx, move |s, frame, cx| {
            s.apply_frame(i, frame, cx)
        });
    }

    pub(in crate::desktop) fn observe_composer(&self, i: ChatId, cx: &mut Context<Self>) {
        cx.subscribe(
            &self.chats[&i].composer.draft,
            move |s, _, event: &oven_app::images::ClipboardImages, cx| {
                s.paste_images(i, event.clone(), cx);
            },
        )
        .detach();
        cx.subscribe(
            &self.chats[&i].composer.draft,
            move |s, _, event: &crate::ui::input::inline::InvalidInsert, cx| {
                if let Some(chat) = s.chats.get_mut(&i) {
                    chat.local_error(event.0.clone());
                    cx.notify();
                }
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
                    #[cfg(any(target_os = "macos", windows))]
                    let (conn, browser) = {
                        let mut conn = conn;
                        let browser = conn.browser.take();
                        (conn, browser)
                    };
                    let mut frames = chat.reconnect(conn);
                    #[cfg(any(target_os = "macos", windows))]
                    if let Some(browser) = browser {
                        s.listen_browser(i, browser, cx);
                    }
                    s.apply_frame(i, frames.borrow_and_update().clone(), cx);
                    Self::watch(frames, cx, move |s, frame, cx| s.apply_frame(i, frame, cx));
                }
                Err(e) => chat.local_error(e.to_string()),
            }
        });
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

    pub(in crate::desktop) fn apply_frame(
        &mut self,
        i: ChatId,
        frame: Frame,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.chats.get_mut(&i) else {
            return;
        };
        let sidebar_revision = self.sidebar.revision;
        if self.active == Some(i)
            && (chat.frame.levels.session.id != frame.levels.session.id
                || frame.history.rows.len() < chat.frame.history.rows.len())
        {
            self.preview = None;
            self.pictures.clear(cx);
        }
        let first_save = chat.saved_id().is_none() && frame.levels.session.persisted;
        let was_running = chat.frame.levels.phase.is_active();
        let old = chat.panel();
        let configuring = chat.setup.configuring;
        let settings_dialog = chat.in_settings();
        let pending = chat.pending().map(|p| p.id);
        let notify = frame.notice != chat.frame.notice;
        if !Arc::ptr_eq(&frame.history, &chat.frame.history)
            || frame.levels.session != chat.frame.levels.session
        {
            self.sidebar.invalidate();
        }
        let end = frame.end.filter(|end| Some(*end) != chat.frame.end);
        let finished = frame.levels.phase.is_idle() && (was_running || end.is_some());
        let outcome = match end {
            Some(TurnEnd::Completed(_)) => Some(false),
            Some(TurnEnd::Failed(_)) => Some(true),
            Some(TurnEnd::Cancelled(_)) => None,
            None if finished && frame.error.is_some() => Some(true),
            _ => None,
        };
        #[cfg(any(target_os = "macos", windows))]
        if chat.frame.levels.session.id != frame.levels.session.id
            || (!chat.frame.levels.session.read_only && frame.levels.session.read_only)
        {
            chat.dock.browser.revoke();
        }
        chat.update(frame, cx);
        if self.active == Some(i) && settings_dialog && !chat.in_settings() {
            self.preferences.open = true;
            self.refocus = true;
        }
        let pending_changed = pending != chat.pending().map(|p| p.id);
        let status_changed = was_running != chat.frame.levels.phase.is_active() || pending_changed;
        if self.active == Some(i)
            && !self.preferences.open
            && self.editor.is_none()
            && !self.sidebar.filtering
            && (old != chat.panel()
                || pending_changed
                || configuring && chat.setup.invalid.is_some())
        {
            self.refocus = true
        }
        if self.sidebar.promote(i, chat) {
            self.save_pins(cx);
        }
        if let Some(failed) = outcome {
            let chat = &self.chats[&i];
            if let Some(id) = chat.frame.levels.session.id.clone() {
                self.notify_finished(&chat.root.clone(), &id, failed, end, cx);
            }
        }
        if first_save {
            self.name_new_chat(i, cx);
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
