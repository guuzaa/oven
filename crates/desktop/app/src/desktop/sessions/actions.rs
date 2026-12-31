use super::{Item, LocalSessionId, Target};
use crate::desktop::{Desktop, Key, runtime};
use crate::i18n::error::{Localized, describe};
use gpui::{Context, Window};
use std::{collections::BTreeSet, path::PathBuf, rc::Rc};

#[derive(Default)]
pub(super) struct Pins {
    pub saved: BTreeSet<String>,
    pub drafts: BTreeSet<LocalSessionId>,
}

impl Pins {
    // Only save the pin once the session can be restored from disk.
    pub(super) fn promote(&mut self, session: LocalSessionId, saved: Option<&str>) -> bool {
        if let Some(id) = saved
            && self.drafts.remove(&session)
        {
            return self.saved.insert(id.to_owned());
        }
        false
    }
}

impl Desktop {
    pub(super) fn save_pins(&self, cx: &mut Context<Self>) {
        self.persist(self.sidebar.saved_pins(), Key::SavePinsFailed, cx);
    }

    pub(in crate::desktop) fn sync_saved_sessions(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let mut promoted = Vec::new();
        for (&id, session) in &mut self.sessions {
            let was_draft = session.saved_id().is_none();
            changed |= self.sidebar.promote(id, session);
            if was_draft && session.saved_id().is_some() {
                promoted.push(id);
            }
        }
        for id in promoted {
            self.backup_draft(id, cx);
        }
        if changed {
            self.save_pins(cx);
        }
        self.trim_sessions(cx);
    }

    pub(in crate::desktop) fn toggle_pin(&mut self, target: &Target, cx: &mut Context<Self>) {
        self.menu = None;
        if self.sidebar.toggle_pin(target, &self.sessions) {
            self.save_pins(cx);
        }
        self.trim_sessions(cx);
        cx.notify();
    }

    pub(in crate::desktop) fn confirm_delete(
        &mut self,
        item: Rc<Item>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        cx.notify();
        let title = item.title.clone();
        self.confirm_warning(
            Key::ConfirmDelete,
            &title,
            Key::DeleteSession,
            w,
            cx,
            move |s, _, cx| {
                s.delete_session(&item.target, cx);
            },
        );
    }

    fn delete_session(&mut self, target: &Target, cx: &mut Context<Self>) {
        // Re-resolve after the prompt. Navigation and background tasks may have advanced.
        let (live, root, saved) = match target {
            Target::Live(i) => {
                let Some(session) = self.sessions.get(i) else {
                    return;
                };
                (
                    Some(*i),
                    session.root.clone(),
                    session.saved_id().map(str::to_owned),
                )
            }
            Target::Saved(root, id) => {
                if self.sidebar.remote_draft(root, id) {
                    return;
                }
                (self.live_session_id(id), root.clone(), Some(id.clone()))
            }
        };
        if live.is_some_and(|i| self.sessions[&i].dock.unsaved(cx)) {
            self.error = Some(Key::UnsavedEdits.into());
            cx.notify();
            return;
        }
        if live.is_some_and(|i| self.sessions[&i].read_only()) {
            self.error = Some(Key::WorkspaceInUse.into());
            cx.notify();
            return;
        }
        if self.deleting.as_ref() == Some(&root)
            || self.branching
            || live.is_some_and(|i| !self.sidebar.idle(&self.sessions[&i]))
            || saved
                .as_ref()
                .is_some_and(|id| self.navigation.opening.contains_key(id))
        {
            self.error = Some(Key::SessionBusy.into());
            cx.notify();
            return;
        }
        self.error = None;
        if let Some(i) = live {
            if self.side_id() == Some(i) {
                self.close_side(cx);
            }
            let mut session = self.sessions.remove(&i).unwrap();
            if saved.is_none() {
                session.discard_draft(&self.workers);
            }
            if let Some(id) = session.frame.levels.session.id.as_deref() {
                self.sidebar.mark_read(id, cx);
            }
            self.navigation.usage.retain(|key| *key != i);
            self.sidebar.remove_session(i);
            drop(session.tx);
            self.navigation.track_shutdown(saved.clone(), session.done);
            if self.active == Some(i) {
                self.set_active(None, cx);
                if !self.navigation.loading() {
                    self.replace_deleted_session(root.clone(), session.access, cx);
                }
            }
        }
        cx.notify();
        let Some(id) = saved else { return };
        if !self.sidebar.begin_delete(id.clone()) {
            return;
        }
        let prior = self.navigation.take_shutdown(Some(&id));
        let job = self.workers.delete(id.clone(), prior);
        Self::on_result(job, cx, move |s, result, cx| match result {
            Ok(()) => {
                s.sidebar.mark_read(&id, cx);
                s.forget_links(&id);
                if s.sidebar.forget(&root, &id) {
                    s.save_pins(cx);
                }
            }
            Err(e) => {
                s.sidebar.restore(&id);
                s.error = Some(describe(Key::SessionDeleteFailed, e).into());
                s.load_history(vec![root], cx);
            }
        });
    }
}

impl Desktop {
    pub(in crate::desktop) fn confirm_workspace(
        &mut self,
        root: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = root.clone();
        let check = self.workers.read(async move {
            let project = tokio::fs::canonicalize(&project).await.unwrap_or(project);
            let tasks = oven_client::schedules(oven_client::schedule::Operation::List).await?;
            let mut enabled = Vec::new();
            for task in tasks.iter().filter(|t| t.task.root == project) {
                if task.running() {
                    return Err(Localized(Key::SessionBusy).into());
                }
                if task.next.is_some() {
                    enabled.push(task.id.clone());
                }
            }
            Ok::<_, anyhow::Error>(enabled)
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = check.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = view.update_in(cx, |s, w, cx| {
                if !s.sidebar.contains(&root) || w.has_active_prompt() {
                    return;
                }
                match result {
                    Ok(enabled) => s.confirm_workspace_removal(root, enabled, w, cx),
                    Err(e) => {
                        s.error = Some(describe(Key::WorkspaceDeleteFailed, e).into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn confirm_workspace_removal(
        &self,
        root: PathBuf,
        enabled: Vec<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut detail = format!(
            "{}\n{}",
            oven_host::display_path(&root),
            self.lang.get(Key::WorkspaceDeleteDetail)
        );
        if !self.sidebar.search.read(cx).text.trim().is_empty() {
            detail.push('\n');
            detail.push_str(self.lang.get(Key::HiddenSessionsIncluded));
        }
        if !enabled.is_empty() {
            detail.push('\n');
            detail.push_str(
                &self
                    .lang
                    .get(Key::PauseWorkspaceTasks)
                    .replace("{n}", &enabled.len().to_string()),
            );
        }
        self.confirm_warning(
            Key::ConfirmWorkspace,
            &detail,
            Key::DeleteWorkspace,
            w,
            cx,
            move |s, _, cx| {
                let path = root.clone();
                let check = s.workers.rt.spawn(async move {
                    let dir = oven_app::dirs::sessions_dir().ok_or(Localized(Key::NoStore))?;
                    oven_app::session::check_project_deletion(&dir, &path).await?;
                    Ok::<_, anyhow::Error>(())
                });
                Self::on_result(check, cx, move |s, result, cx| match result {
                    Ok(()) => s.delete_workspace(root, enabled, cx),
                    Err(error) => {
                        s.error = Some(describe(Key::WorkspaceDeleteFailed, error).into())
                    }
                });
            },
        );
    }

    fn delete_workspace(&mut self, root: PathBuf, enabled: Vec<String>, cx: &mut Context<Self>) {
        if !self.sidebar.contains(&root) {
            return;
        }
        let sessions: Vec<_> = self
            .sessions
            .iter()
            .filter_map(|(&id, c)| (c.root == root).then_some(id))
            .collect();
        if sessions.iter().any(|id| self.sessions[id].dock.unsaved(cx)) {
            self.error = Some(Key::UnsavedEdits.into());
            cx.notify();
            return;
        }
        if sessions.iter().any(|id| self.sessions[id].read_only()) {
            self.error = Some(Key::WorkspaceInUse.into());
            cx.notify();
            return;
        }
        let blocked = if sessions
            .iter()
            .any(|id| self.sessions[id].composer.draft.read(cx).importing())
        {
            Some(Key::DeletingDuringImport)
        } else if sessions.iter().any(|id| self.sessions[id].notes.busy) {
            Some(Key::DeletingDuringMemory)
        } else if self.deleting.is_some()
            || self.branching
            || self.navigation.loading()
            || !self.navigation.opening.is_empty()
            || sessions
                .iter()
                .any(|id| !self.sidebar.idle(&self.sessions[id]))
        {
            Some(Key::SessionBusy)
        } else {
            None
        };
        if let Some(reason) = blocked {
            self.error = Some(reason.into());
            cx.notify();
            return;
        }
        self.error = None;
        self.deleting = Some(root.clone());
        self.menu = None;
        let mut shutdown = Vec::new();
        let mut suspended = Vec::new();
        let previous = self.active;
        for id in sessions {
            let mut session = self.sessions.remove(&id).unwrap();
            self.navigation.usage.retain(|i| *i != id);
            if session.frame.levels.session.id.is_some() {
                shutdown.push(session.disconnect());
            }
            suspended.push((id, session));
            if self.active == Some(id) {
                self.preview = None;
                self.editor = None;
                self.active = None;
            }
        }
        if self.active.is_none() {
            self.set_active(self.navigation.most_recent(|_| true), cx);
        }
        for (id, _) in self.sidebar.history(&root).into_iter().flatten() {
            if let Some(done) = self.navigation.take_shutdown(Some(id)) {
                shutdown.push(done);
            }
        }
        self.sidebar.invalidate();
        let fallback = self.active;
        cx.notify();
        let task = self
            .workers
            .delete_workspace(root.clone(), enabled, shutdown);
        Self::on_result(task, cx, move |s, result, cx| {
            s.deleting = None;
            match result {
                Ok(ids) => {
                    for (id, _) in suspended {
                        s.sidebar.remove_session(id);
                    }
                    s.sidebar.forget_workspace(&root, ids, cx);
                    s.save_pins(cx);
                    s.persist(runtime::Preference::Forget(root), Key::RecentFailed, cx);
                }
                Err(e) => {
                    for (id, session) in suspended {
                        s.sessions.insert(id, session);
                        s.navigation.touch(id);
                        s.reconnect_session(id, cx);
                    }
                    if s.active == fallback
                        && !s.navigation.loading()
                        && previous != fallback
                        && let Some(id) = previous.filter(|id| s.sessions.contains_key(id))
                    {
                        s.set_active(Some(id), cx);
                    } else if let Some(id) = s.active {
                        s.navigation.touch(id);
                    }
                    s.sidebar.invalidate();
                    s.error = Some(describe(Key::WorkspaceDeleteFailed, e).into());
                    s.load_history(vec![root], cx);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{LocalSessionId, Pins};
    #[test]
    fn draft_pin_migrates_once_on_first_save() {
        let mut pins = Pins::default();
        let session = LocalSessionId(1);
        pins.drafts.insert(session);
        assert!(!pins.promote(session, None));
        assert!(pins.promote(session, Some("a")));
        assert!(pins.drafts.is_empty());
        assert!(pins.saved.contains("a"));
        assert!(!pins.promote(session, Some("b")));
    }
}
