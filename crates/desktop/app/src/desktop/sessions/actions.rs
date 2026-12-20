use super::*;
use std::{collections::BTreeSet, rc::Rc};

#[derive(Default)]
pub(in crate::desktop) struct Pins {
    pub saved: BTreeSet<String>,
    pub drafts: BTreeSet<ChatId>,
}

impl Pins {
    // Only save the pin once the session can be restored from disk.
    pub(in crate::desktop) fn promote(&mut self, chat: ChatId, saved: Option<&str>) -> bool {
        if let Some(id) = saved
            && self.drafts.remove(&chat)
        {
            return self.saved.insert(id.to_owned());
        }
        false
    }
}

impl Desktop {
    pub(in crate::desktop) fn save_pins(&self, cx: &mut Context<Self>) {
        self.persist(self.sidebar.saved_pins(), Key::SaveFailed, cx);
    }

    pub(in crate::desktop) fn sync_saved_chats(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        for (&id, chat) in &mut self.chats {
            changed |= self.sidebar.promote(id, chat);
        }
        if changed {
            self.save_pins(cx);
        }
        self.trim_chats(cx);
    }

    pub(in crate::desktop) fn toggle_pin(&mut self, target: &Target, cx: &mut Context<Self>) {
        self.menu = None;
        if self.sidebar.toggle_pin(target, &self.chats) {
            self.save_pins(cx);
        }
        self.trim_chats(cx);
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
        let answer = w.prompt(
            PromptLevel::Warning,
            self.lang.get(Key::ConfirmDelete),
            Some(item.title.as_str()),
            &[
                PromptButton::cancel(self.lang.get(Key::CancelDelete)),
                PromptButton::new(self.lang.get(Key::DeleteChat)),
            ],
            cx,
        );
        cx.spawn(async move |view, cx| {
            if matches!(answer.await, Ok(1)) {
                let _ = view.update(cx, |s, cx| s.delete_chat(&item.target, cx));
            }
        })
        .detach();
    }

    fn delete_chat(&mut self, target: &Target, cx: &mut Context<Self>) {
        // Re-resolve after the prompt. Navigation and background tasks may have advanced.
        let (live, root, saved) = match target {
            Target::Live(i) => {
                let Some(chat) = self.chats.get(i) else {
                    return;
                };
                (
                    Some(*i),
                    chat.root.clone(),
                    chat.saved_id().map(str::to_owned),
                )
            }
            Target::Saved(root, id) => {
                if self.sidebar.remote_draft(root, id) {
                    return;
                }
                let live = self.chats.iter().find_map(|(&i, c)| {
                    (c.frame.levels.session.id.as_ref() == Some(id)).then_some(i)
                });
                (live, root.clone(), Some(id.clone()))
            }
        };
        if live.is_some_and(|i| self.chats[&i].dock.unsaved(cx)) {
            self.error = Some(Key::UnsavedEdits.into());
            cx.notify();
            return;
        }
        self.failed_open = None;
        if self.deleting.as_ref() == Some(&root)
            || self.branching
            || live
                .is_some_and(|i| self.chats[&i].read_only() || !self.sidebar.idle(&self.chats[&i]))
            || saved
                .as_ref()
                .is_some_and(|id| self.navigation.opening.contains_key(id))
        {
            self.error = Some(Key::ChatBusy.into());
            cx.notify();
            return;
        }
        self.error = None;
        if let Some(i) = live {
            let chat = self.chats.remove(&i).unwrap();
            self.navigation.usage.retain(|key| *key != i);
            self.sidebar.remove_chat(i);
            drop(chat.tx);
            self.navigation.track_shutdown(saved.clone(), chat.done);
            if self.active == Some(i) {
                let next = self
                    .navigation
                    .most_recent(|key| self.chats[&key].root == root)
                    .or_else(|| self.navigation.most_recent(|_| true));
                self.set_active(next, cx);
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
                if s.sidebar.forget(&root, &id) {
                    s.save_pins(cx);
                }
            }
            Err(e) => {
                s.sidebar.restore(&id);
                s.error = Some(e.to_string().into());
                s.load_history(vec![root], cx);
            }
        });
    }
}

impl Desktop {
    pub(in crate::desktop) fn confirm_project(
        &mut self,
        root: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = w.prompt(
            PromptLevel::Warning,
            self.lang.get(Key::ConfirmProject),
            Some(&root.display().to_string()),
            &[
                PromptButton::cancel(self.lang.get(Key::CancelDelete)),
                PromptButton::new(self.lang.get(Key::DeleteProject)),
            ],
            cx,
        );
        cx.spawn(async move |view, cx| {
            let Ok(1) = answer.await else {
                return;
            };
            let path = root.clone();
            let _ = view.update(cx, |s, cx| {
                let check = s.workers.rt.spawn(async move {
                    let dir =
                        oven_app::dirs::sessions_dir().ok_or(runtime::OpenError(Key::NoStore))?;
                    oven_app::session::check_project_deletion(&dir, &path).await?;
                    Ok::<_, anyhow::Error>(())
                });
                Self::on_result(check, cx, move |s, result, cx| match result {
                    Ok(()) => s.delete_project(root, cx),
                    Err(error) => s.error = Some(error.to_string().into()),
                });
            });
        })
        .detach();
    }

    fn delete_project(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if !self.sidebar.contains(&root) {
            return;
        }
        let chats: Vec<_> = self
            .chats
            .iter()
            .filter_map(|(&id, c)| (c.root == root).then_some(id))
            .collect();
        if chats.iter().any(|id| self.chats[id].dock.unsaved(cx)) {
            self.error = Some(Key::UnsavedEdits.into());
            cx.notify();
            return;
        }
        if chats.iter().any(|id| self.chats[id].read_only()) {
            self.error = Some(Key::ProjectInUse.into());
            cx.notify();
            return;
        }
        if self.deleting.is_some()
            || self.branching
            || self.navigation.loading()
            || !self.navigation.opening.is_empty()
            || chats.iter().any(|id| {
                let c = &self.chats[id];
                !self.sidebar.idle(c) || c.notes.busy || c.composer.importing
            })
        {
            self.error = Some(Key::ChatBusy.into());
            cx.notify();
            return;
        }
        self.error = None;
        self.deleting = Some(root.clone());
        self.failed_open = None;
        self.menu = None;
        let mut shutdown = Vec::new();
        let mut suspended = Vec::new();
        let previous = self.active;
        for id in chats {
            let mut chat = self.chats.remove(&id).unwrap();
            self.navigation.usage.retain(|i| *i != id);
            if chat.frame.levels.session.id.is_some() {
                shutdown.push(chat.disconnect());
            }
            suspended.push((id, chat));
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
        let task = self.workers.delete_project(root.clone(), shutdown);
        Self::on_result(task, cx, move |s, result, cx| {
            s.deleting = None;
            match result {
                Ok(ids) => {
                    for (id, _) in suspended {
                        s.sidebar.remove_chat(id);
                    }
                    s.sidebar.forget_project(&root, ids);
                    s.save_pins(cx);
                    s.persist(runtime::Preference::Forget(root), Key::RecentFailed, cx);
                }
                Err(e) => {
                    for (id, chat) in suspended {
                        s.chats.insert(id, chat);
                        s.navigation.touch(id);
                        s.reconnect_chat(id, cx);
                    }
                    if s.active == fallback
                        && !s.navigation.loading()
                        && previous != fallback
                        && let Some(id) = previous.filter(|id| s.chats.contains_key(id))
                    {
                        s.set_active(Some(id), cx);
                    } else if let Some(id) = s.active {
                        s.navigation.touch(id);
                    }
                    s.sidebar.invalidate();
                    s.error = Some(e.to_string().into());
                    s.load_history(vec![root], cx);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{ChatId, Pins};
    #[test]
    fn draft_pin_migrates_once_on_first_save() {
        let mut pins = Pins::default();
        let chat = ChatId(1);
        pins.drafts.insert(chat);
        assert!(!pins.promote(chat, None));
        assert!(pins.promote(chat, Some("a")));
        assert!(pins.drafts.is_empty());
        assert!(pins.saved.contains("a"));
        assert!(!pins.promote(chat, Some("b")));
    }
}
