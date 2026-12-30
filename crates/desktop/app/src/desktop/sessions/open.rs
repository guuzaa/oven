//! Validate explicit navigation before reusing a visible or cached session.
use super::{Navigation, side::Popup};
use crate::desktop::{Desktop, Key, LocalSessionId, Panel, runtime};
use gpui::{Context, Pixels, Point};
use oven_store::chat::Anchor;
use std::{path::PathBuf, sync::Arc, time::SystemTime};

#[derive(Default)]
pub(in crate::desktop) struct OpenRequest {
    pub(in crate::desktop) root: PathBuf,
    pub(super) inherited: Option<runtime::Access>,
    pub(super) restore: bool,
    pub(in crate::desktop) keep_settings: bool,
    pub(in crate::desktop) reuse: Option<LocalSessionId>,
    pub(super) id: Option<String>,
    pub(super) modified: Option<SystemTime>,
    pub(super) origin: Option<Arc<Anchor>>,
    pub(super) at: Option<Point<Pixels>>,
}

impl Navigation {
    pub(in crate::desktop) fn begin_check(&mut self, request: &OpenRequest) -> LocalSessionId {
        let token = self.begin(None).unwrap();
        if let Some(at) = request.at {
            self.popup = Some(Popup { child: token, at });
        }
        token
    }

    pub(in crate::desktop) fn finish_check(&mut self, token: LocalSessionId) -> bool {
        if self.popup.as_ref().is_some_and(|p| p.child == token) {
            self.popup = None;
        }
        self.finish(token, None)
    }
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

    pub(in crate::desktop) fn switch_workspace(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.start_open(
            OpenRequest {
                root,
                restore: true,
                ..Default::default()
            },
            cx,
        );
    }

    pub(super) fn open_live(&mut self, i: LocalSessionId, cx: &mut Context<Self>) {
        if let Some(request) = self.live_request(i) {
            self.start_open(request, cx);
        }
    }

    pub(in crate::desktop) fn live_request(&self, i: LocalSessionId) -> Option<OpenRequest> {
        let session = self.sessions.get(&i)?;
        Some(OpenRequest {
            root: session.root.clone(),
            id: session.saved_id().map(str::to_owned),
            restore: true,
            reuse: Some(i),
            ..Default::default()
        })
    }

    fn reusable(&self, request: &OpenRequest) -> Option<LocalSessionId> {
        if let Some(id) = &request.id {
            return self
                .live_session_id(id)
                .filter(|i| self.sessions[i].root == request.root);
        }
        self.navigation.most_recent(|i| {
            let session = &self.sessions[&i];
            session.root == request.root
                && (request.restore
                    || if request.at.is_some() {
                        session.saved_id().is_none() && session.chat.origin == request.origin
                    } else {
                        self.sidebar.workspace_draft(session)
                    })
        })
    }

    pub(in crate::desktop) fn start_open(
        &mut self,
        mut request: OpenRequest,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_project_review(cx);
        if !self.can_open(&request) {
            return;
        }
        if self.skills.take().is_some() {
            self.refocus = true;
        }
        self.dismiss_side(None);
        if self.sidebar.filtering {
            self.clear_search(cx);
            self.refocus = true;
        }
        request.reuse = request.reuse.or_else(|| self.reusable(&request));
        self.validate_open(request, cx);
    }

    pub(super) fn resume_waiting(&mut self, i: LocalSessionId, cx: &mut Context<Self>) {
        if let Some(waiting) = self.navigation.waiting.take_if(|w| w.0 == i) {
            self.navigation.cancel();
            self.start_open(waiting.1, cx);
        }
    }

    fn can_open(&self, request: &OpenRequest) -> bool {
        self.deleting.as_ref() != Some(&request.root)
            && request
                .id
                .as_ref()
                .is_none_or(|id| !self.sidebar.removed(id))
            && (request.at.is_none()
                || request.origin.as_ref().is_some_and(|origin| {
                    self.active_session()
                        .is_some_and(|parent| parent.saved_id() == Some(&origin.session))
                }))
    }

    fn validate_open(&mut self, mut request: OpenRequest, cx: &mut Context<Self>) {
        let prior = if let Some(i) = request.reuse {
            let Some(session) = self.sessions.get(&i) else {
                return;
            };
            if session.root != request.root {
                self.error = Some(Key::ProjectInvalid.into());
                cx.notify();
                return;
            }
            // An unpersisted live ID belongs to the old worker. Keep the
            // local slot for a repeated click even if its next worker has
            // a different temporary ID. Saved identities must still match.
            if request.id.is_some()
                && request.id == session.frame.levels.session.id
                && session.saved_id().is_none()
            {
                request.id = None;
                request.restore = true;
            }
            Some(session.access.clone())
        } else {
            request.inherited.clone()
        };
        if matches!(prior, Some(runtime::Access::Sandbox)) {
            self.open_checked(request, runtime::Access::Sandbox, true, cx);
            return;
        }
        // Wait for an older transport to finish before checking this target
        // again. Only the latest explicit navigation can resume it.
        let waiting = request
            .reuse
            .filter(|i| self.sessions.get(i).is_some_and(|s| s.reconnecting))
            .or_else(|| {
                request
                    .id
                    .as_ref()
                    .and_then(|id| self.navigation.opening.get(id).copied())
            });
        if let Some(i) = waiting {
            self.navigation.begin_check(&request);
            self.navigation.waiting = Some(Box::new((i, request)));
            cx.notify();
            return;
        }
        self.review_project(request, prior, cx);
    }

    pub(in crate::desktop) fn open_checked(
        &mut self,
        mut request: OpenRequest,
        access: runtime::Access,
        current: bool,
        cx: &mut Context<Self>,
    ) {
        match &access {
            runtime::Access::Saved(grant) => request.root = grant.path().to_owned(),
            runtime::Access::Temporary(root) => request.root = root.path().to_owned(),
            runtime::Access::Sandbox => {}
        }
        if !self.can_open(&request) {
            return;
        }
        self.failed_open = None;
        self.error = None;
        // The picker can supply an alias. A blank draft can also become
        // a saved session while we are reading its access ticket.
        if !request.restore || request.reuse.is_none() {
            let found = self.reusable(&request);
            if found != request.reuse {
                request.reuse = found;
                self.validate_open(request, cx);
                return;
            }
            if found.is_none()
                && request
                    .id
                    .as_ref()
                    .is_some_and(|id| self.live_session_id(id).is_some())
            {
                self.error = Some(Key::ProjectInvalid.into());
                return;
            }
        }
        if let Some(i) = request.reuse {
            let Some(session) = self.sessions.get(&i) else {
                return;
            };
            if session.root != request.root
                || request
                    .id
                    .as_deref()
                    .is_some_and(|id| session.frame.levels.session.id.as_deref() != Some(id))
            {
                self.error = Some(Key::ProjectChanged.into());
                return;
            }
            if current && (!session.tx.is_closed() || matches!(access, runtime::Access::Sandbox)) {
                self.present_existing(i, request, cx);
            } else {
                self.renew_session(i, request, access, cx);
            }
            return;
        }
        let OpenRequest { root, id, .. } = &request;
        cx.notify();
        let opening = self.navigation.begin(id.as_deref());
        if let Some(at) = request.at
            && let Some(child) = self.navigation.pending
        {
            self.navigation.popup = Some(Popup { child, at });
        }
        let Some(i) = opening else { return };
        let prior = self.navigation.take_shutdown(id.as_deref());
        let (rx, done) = self.workers.open(root.clone(), id.clone(), prior, access);
        self.wait_for_open(i, request, rx, done, cx);
    }

    pub(in crate::desktop) fn retain_busy_controller(
        &mut self,
        request: &OpenRequest,
        cx: &mut Context<Self>,
    ) -> bool {
        if (!request.restore && request.id.is_none() && request.at.is_none())
            || !self.can_open(request)
        {
            return false;
        }
        let Some(session) = request.reuse.and_then(|i| self.sessions.get_mut(&i)) else {
            return false;
        };
        if !session.controls_unfinished_work() || session.root != request.root {
            return false;
        }
        // Do not strand an old controller behind a new grant or permission
        // prompt. Only cancellation and withdrawal are allowed on this worker.
        if !session.frame.levels.watches.is_empty() {
            session.slash("watch", "stop all".into());
        }
        session.access_changed = true;
        if session.frame.queued_inputs.iter().any(|q| !q.deferred) {
            session.update(session.frame.clone(), cx);
        }
        session.switch_panel(Panel::Session);
        session.close_pickers();
        #[cfg(any(target_os = "macos", windows))]
        session.dock.browser.revoke();
        true
    }

    pub(in crate::desktop) fn present_existing(
        &mut self,
        i: LocalSessionId,
        request: OpenRequest,
        cx: &mut Context<Self>,
    ) {
        if let Some(at) = request.at {
            // The parent may have loaded the link while the child's read timed out.
            self.sessions.get_mut(&i).unwrap().chat.origin = request.origin;
            self.show_side(i, at, cx);
        } else if request.keep_settings && self.active == Some(i) && self.preferences.open {
            // Replacing the connection from Settings must not close the form
            // and discard unrelated edits to the user's configuration.
            self.set_active(Some(i), cx);
        } else {
            if request.id.is_none() && !request.restore {
                self.sessions
                    .get_mut(&i)
                    .unwrap()
                    .switch_panel(Panel::Session);
            }
            self.activate(i, cx);
            if let Some(anchor) = request.origin {
                self.reveal_anchor(&anchor);
            }
        }
    }
}
