use super::*;
use std::{collections::BTreeSet, rc::Rc};

#[derive(Default)]
pub(in crate::desktop) struct Pins {
    pub saved: BTreeSet<String>,
    pub drafts: BTreeSet<ChatId>,
}

impl Pins {
    pub fn load() -> Self {
        Self {
            saved: runtime::preferences::pins(),
            ..Self::default()
        }
    }

    // A newly created chat gets its persistent ID on the first saved turn.
    fn promote(&mut self, chat: ChatId, saved: Option<&str>) -> bool {
        if let Some(id) = saved
            && self.drafts.remove(&chat)
        {
            return self.saved.insert(id.to_owned());
        }
        false
    }
}

impl Desktop {
    fn save_pins(&self, cx: &mut Context<Self>) {
        self.persist(
            runtime::Preference::Pins(self.pins.saved.clone()),
            Key::SaveFailed,
            cx,
        );
    }

    pub(in crate::desktop) fn promote_pin(&mut self, chat: ChatId, cx: &mut Context<Self>) {
        if self
            .pins
            .promote(chat, self.chats[&chat].frame.levels.session.id.as_deref())
        {
            self.save_pins(cx);
        }
    }

    pub(in crate::desktop) fn toggle_pin(&mut self, item: &Item, cx: &mut Context<Self>) {
        self.menu = None;
        self.groups.take();
        let id = match &item.target {
            Target::Saved(_, key) => Some(key.clone()),
            Target::Live(chat) => self
                .chats
                .get(chat)
                .and_then(|c| c.frame.levels.session.id.clone()),
        };
        if let Some(id) = id {
            if !self.pins.saved.remove(&id) {
                self.pins.saved.insert(id);
            }
            self.save_pins(cx);
        } else if let Target::Live(chat) = item.target
            && self.chats.contains_key(&chat)
            && !self.pins.drafts.remove(&chat)
        {
            self.pins.drafts.insert(chat);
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
                    chat.frame.levels.session.id.clone(),
                )
            }
            Target::Saved(root, id) => {
                let live = self.chats.iter().find_map(|(&i, c)| {
                    (c.frame.levels.session.id.as_ref() == Some(id)).then_some(i)
                });
                (live, root.clone(), Some(id.clone()))
            }
        };
        self.failed_open = None;
        if self.branching
            || live.is_some_and(|i| !self.chats[&i].idle())
            || saved
                .as_ref()
                .is_some_and(|id| self.navigation.opening.contains_key(id))
        {
            self.error = Some(Key::ChatBusy.into());
            cx.notify();
            return;
        }
        self.groups.take();
        self.error = None;
        if let Some(i) = live {
            let chat = self.chats.remove(&i).unwrap();
            self.navigation.usage.retain(|key| *key != i);
            self.pins.drafts.remove(&i);
            drop(chat.tx);
            self.navigation.track_shutdown(saved.clone(), chat.done);
            if self.active == Some(i) {
                self.active = self
                    .navigation
                    .most_recent(|key| self.chats[&key].root == root)
                    .or_else(|| self.navigation.most_recent(|_| true));
                if let Some(next) = self.active {
                    self.navigation.touch(next);
                }
                self.refocus = true;
            }
        }
        cx.notify();
        let Some(id) = saved else { return };
        if !self.navigation.removed.insert(id.clone()) {
            return;
        }
        let prior = self.navigation.take_shutdown(Some(&id));
        let job = self.workers.delete(id.clone(), prior);
        cx.spawn(async move |view, cx| {
            let result = job.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = view.update(cx, |s, cx| {
                s.groups.take();
                match result {
                    Ok(()) => {
                        if let Some(entries) = s.saved.get_mut(&root) {
                            entries.retain(|entry| entry.id != id);
                        }
                        if s.pins.saved.remove(&id) {
                            s.save_pins(cx);
                        }
                    }
                    Err(e) => {
                        s.navigation.removed.remove(&id);
                        s.error = Some(e.to_string().into());
                        s.load_history(vec![root], cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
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
            if matches!(answer.await, Ok(1)) {
                let path = root.clone();
                let Ok(check) = view.update(cx, |s, _| {
                    s.workers.background(async move {
                        let dir = oven_app::dirs::sessions_dir()
                            .ok_or(runtime::OpenError(Key::NoStore))?;
                        oven_app::session::check_project_deletion(&dir, &path).await?;
                        Ok::<_, anyhow::Error>(())
                    })
                }) else {
                    return;
                };
                let result = check.await.map_err(anyhow::Error::from).and_then(|r| r);
                let _ = view.update(cx, |s, cx| match result {
                    Ok(()) => s.delete_project(root, cx),
                    Err(error) => {
                        s.error = Some(error.to_string().into());
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn delete_project(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if !self.recent.contains(&root) {
            return;
        }
        let chats: Vec<_> = self
            .chats
            .iter()
            .filter_map(|(&id, c)| (c.root == root).then_some(id))
            .collect();
        if self.deleting.is_some()
            || self.branching
            || self.navigation.loading()
            || !self.navigation.opening.is_empty()
            || chats.iter().any(|id| {
                let c = &self.chats[id];
                !c.idle() || c.notes.busy || c.composer.importing
            })
        {
            self.error = Some(Key::ChatBusy.into());
            cx.notify();
            return;
        }
        self.error = None;
        self.deleting = Some(root.clone());
        self.groups.take();
        self.failed_open = None;
        self.menu = None;
        let mut shutdown = Vec::new();
        for id in chats {
            let chat = self.chats.remove(&id).unwrap();
            self.navigation.usage.retain(|i| *i != id);
            self.pins.drafts.remove(&id);
            drop(chat.tx);
            shutdown.push(chat.done);
            if self.active == Some(id) {
                self.preview = None;
                self.editor = None;
                self.active = None;
            }
        }
        if self.active.is_none() {
            self.active = self.navigation.most_recent(|_| true);
            self.refocus = true;
        }
        for item in self.saved.get(&root).into_iter().flatten() {
            if let Some(done) = self.navigation.take_shutdown(Some(&item.id)) {
                shutdown.push(done);
            }
        }
        cx.notify();
        let task = self.workers.delete_project(root.clone(), shutdown);
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = view.update(cx, |s, cx| {
                s.deleting = None;
                s.groups.take();
                match result {
                    Ok(ids) => {
                        s.saved.remove(&root);
                        s.expanded.remove(&root);
                        s.session_limits.remove(&root);
                        s.recent.retain(|r| r != &root);
                        for id in ids {
                            s.pins.saved.remove(&id);
                            s.navigation.removed.insert(id);
                        }
                        s.save_pins(cx);
                        s.persist(runtime::Preference::Forget(root), Key::RecentFailed, cx);
                    }
                    Err(e) => {
                        s.error = Some(e.to_string().into());
                        s.load_history(vec![root], cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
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
