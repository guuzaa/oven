use crate::desktop::{ChatId, Desktop, Key, Panel, runtime};
use gpui::{App, Context, PathPromptOptions};
use std::path::PathBuf;

impl Desktop {
    pub(in crate::desktop) fn activate(&mut self, i: ChatId, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get(&i) else {
            return;
        };
        if self.active != Some(i)
            && chat.read_only()
            && let Some(retry) = &chat.retry_writer
        {
            retry.notify_one();
        }
        // Async opens already clear errors at start. A concurrent deletion can fail before attach.
        self.error = None;
        self.failed_open = None;
        self.show_chat(i, cx);
    }

    pub(super) fn show_chat(&mut self, i: ChatId, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get_mut(&i) else {
            return;
        };
        if chat.pending().is_some() {
            chat.switch_panel(Panel::Chat);
        }
        self.leave_memory();
        self.navigation.cancel();
        if let Some(previous) = self.active_chat_mut() {
            previous.leave_settings(cx);
            previous.close_pickers()
        }
        self.preferences.dropdown = None;
        self.preferences.open = false;
        self.clear_search(cx);
        self.editor = None;
        self.menu = None;
        self.set_active(Some(i), cx);
        self.finish_onboarding(cx);
        self.trim_chats(cx);
        cx.notify();
    }

    pub(in crate::desktop) fn mark_active_read(&mut self, cx: &App) {
        if let Some(i) = self.active
            && let Some(id) = self.chats[&i].frame.levels.session.id.as_deref()
        {
            self.sidebar.mark_read(id, cx);
        }
    }

    pub(in crate::desktop) fn set_active(&mut self, next: Option<ChatId>, cx: &mut Context<Self>) {
        let previous = std::mem::replace(&mut self.active, next);
        self.mark_active_read(cx);
        if previous != next {
            self.preview = None;
            self.text_preview = None;
            self.copy_feedback = None;
            self.pictures.clear(cx);
            for (id, visible) in [(previous, false), (next, true)] {
                if let Some(sender) = id
                    .and_then(|i| self.chats.get(&i))
                    .and_then(|c| c.visible.as_ref())
                {
                    sender.send_replace(visible);
                }
            }
        }
        self.workspace_return = None;
        self.refocus = true;
        self.git_branch = None;
        let Some(id) = next else { return };
        if self.chats[&id].tx.is_closed() {
            self.reconnect_chat(id, cx);
        }
        self.navigation.touch(id);
        let root = self.chats[&id].root.clone();
        if self.sidebar.activate(&root) {
            self.load_history(vec![root.clone()], cx);
        }
        if previous
            .and_then(|i| self.chats.get(&i))
            .is_none_or(|c| c.root != root)
        {
            self.persist(runtime::Preference::Project(root), Key::RecentFailed, cx);
        }
        self.refresh_branch(id, cx);
    }

    pub(super) fn refresh_branch(&mut self, i: ChatId, cx: &mut Context<Self>) {
        let root = self.chats[&i].root.clone();
        self.branch_revision += 1;
        let revision = self.branch_revision;
        let job = self
            .workers
            .rt
            .spawn(async move { runtime::patch::branch(&root).await });
        Self::on_task(job, cx, move |s, result, _| {
            if s.active == Some(i) && revision == s.branch_revision {
                s.git_branch = result.ok().flatten();
            }
        });
    }

    pub(in crate::desktop) fn switch_project(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let root = root.canonicalize().unwrap_or(root);
        if let Some(i) = self
            .navigation
            .most_recent(|id| self.chats[&id].root == root)
        {
            self.activate(i, cx)
        } else {
            self.open(root, None, cx)
        }
    }
    pub(in crate::desktop) fn choose(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.lang.get(Key::Open).into()),
        });
        cx.spawn(async move |view, cx| {
            let picked = picker.await;
            let _ = view.update(cx, |s, cx| match picked {
                Ok(Ok(Some(mut paths))) => {
                    if let Some(root) = paths.pop() {
                        s.switch_project(root, cx)
                    }
                }
                Ok(Err(e)) => {
                    s.error = Some(e.to_string().into());
                    cx.notify()
                }
                _ => {}
            });
        })
        .detach()
    }
}
