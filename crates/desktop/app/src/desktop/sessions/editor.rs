use crate::desktop::{Desktop, Field, Key, runtime};
use crate::model::History;
use gpui::{Context, Entity, Window};
use std::{collections::HashSet, path::Path, sync::Arc};

pub(in crate::desktop) enum EditTarget {
    Message(usize, Arc<History>),
    Title(String),
}
pub(in crate::desktop) struct Editor {
    pub target: EditTarget,
    pub field: Entity<Field>,
}

impl Desktop {
    pub(in crate::desktop) fn open_editor(
        &mut self,
        target: EditTarget,
        text: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_workspace_focus(w, cx);
        let hint = match target {
            EditTarget::Title(_) => Key::RenameChat,
            EditTarget::Message(..) => Key::NoteBody,
        };
        let field = Field::new(hint, false, cx);
        field.update(cx, |f, cx| {
            f.set(text, cx);
            f.focus.clone().focus(w, cx);
            if matches!(target, EditTarget::Title(_)) {
                f.select_all(w, cx);
            }
        });
        self.editor = Some(Editor { target, field });
        self.refocus = false;
        cx.notify();
    }

    pub(in crate::desktop) fn close_editor(&mut self, cx: &mut Context<Self>) {
        self.editor = None;
        self.refocus = true;
        cx.notify();
    }

    pub(in crate::desktop) fn save_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let text = editor.field.read(cx).text.clone();
        match &editor.target {
            EditTarget::Message(index, history) => {
                if self
                    .active_chat()
                    .is_none_or(|c| !Arc::ptr_eq(history, &c.frame.history))
                {
                    self.close_editor(cx);
                    self.error = Some(Key::Expired.into());
                } else if !text.trim().is_empty() {
                    self.resend(*index, text, cx)
                }
            }
            EditTarget::Title(id) => self.save_title(id.clone(), text, cx),
        }
    }

    pub(in crate::desktop) fn rename_chat(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.active_chat() else {
            return;
        };
        let Some(id) = chat.saved_id().map(str::to_owned) else {
            return;
        };
        self.open_editor(EditTarget::Title(id), chat.title(self.lang), w, cx)
    }

    pub(in crate::desktop) fn save_title(
        &mut self,
        id: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.close_editor(cx);
        let title = (!text.is_empty()).then(|| self.rename_title(&id, &text));
        self.persist_title(id, title, cx);
    }

    fn rename_title(&self, id: &str, base: &str) -> String {
        let Some(root) = self
            .chats
            .values()
            .find(|c| c.saved_id() == Some(id))
            .map(|c| &c.root)
            .or_else(|| {
                self.sidebar
                    .recent
                    .iter()
                    .find(|p| self.sidebar.history(p).is_some_and(|h| h.contains_key(id)))
            })
        else {
            return base.to_owned();
        };
        self.unique_title(root, Some(id), base)
    }

    pub(super) fn unique_title(&self, root: &Path, exclude: Option<&str>, base: &str) -> String {
        let mut occupied = HashSet::new();
        let mut record = |title: &str| {
            if title == base {
                occupied.insert(0);
            } else if let Some(suffix) = title
                .strip_prefix(base)
                .and_then(|s| s.strip_prefix('('))
                .and_then(|s| s.strip_suffix(')'))
                && !suffix.starts_with('0')
                && let Ok(n) = suffix.parse::<usize>()
            {
                occupied.insert(n);
            }
        };
        let mut live = HashSet::new();
        for chat in self.chats.values().filter(|c| c.root == root) {
            if let Some(other) = chat.saved_id()
                && Some(other) != exclude
            {
                live.insert(other);
                record(&chat.title(self.lang));
            }
        }
        if let Some(history) = self.sidebar.history(root) {
            for (other, chat) in history {
                if Some(other.as_str()) != exclude
                    && !live.contains(other.as_str())
                    && !self.sidebar.removed(other)
                {
                    record(chat.custom_title.as_ref().unwrap_or(&chat.title));
                }
            }
        }
        let mut n = 0;
        while occupied.contains(&n) {
            n += 1;
        }
        if n == 0 {
            base.to_owned()
        } else {
            format!("{base}({n})")
        }
    }

    pub(super) fn name_new_chat(&mut self, i: super::ChatId, cx: &mut Context<Self>) {
        let chat = &self.chats[&i];
        let Some(id) = chat.saved_id() else { return };
        if chat.read_only() || chat.frame.levels.session.title.is_some() {
            return;
        }
        let base = chat.default_title(self.lang);
        let title = self.unique_title(&chat.root, Some(id), &base);
        if title != base {
            self.persist_title(id.to_owned(), Some(title), cx);
        }
    }

    fn persist_title(&mut self, id: String, title: Option<String>, cx: &mut Context<Self>) {
        // A hidden worker waits for visibility and cannot service the live
        // rename channel. The saved-session path acquires the writer lock.
        let live = self
            .chats
            .values()
            .find(|chat| !chat.detached() && chat.frame.levels.session.id.as_ref() == Some(&id));
        let task = if let Some(chat) = live {
            let Some(sender) = &chat.rename else {
                self.error = Some(Key::Closed.into());
                return;
            };
            let (result, rx) = tokio::sync::oneshot::channel();
            let _ = sender.send(runtime::Rename {
                id: id.clone(),
                title: title.clone(),
                result,
            });
            rx
        } else {
            let id = id.clone();
            let title = title.clone();
            self.workers.background(async move {
                let dir = oven_app::dirs::sessions_dir().ok_or(runtime::OpenError(Key::NoStore))?;
                oven_app::session::rename(&dir, &id, title).await?;
                Ok(())
            })
        };
        Self::on_result(task, cx, move |s, result, _| match result {
            Ok(()) => {
                for chat in s.chats.values_mut() {
                    if chat.detached() && chat.frame.levels.session.id.as_ref() == Some(&id) {
                        chat.frame.levels.session.title.clone_from(&title);
                    }
                }
                s.sidebar.update_title(&id, title);
            }
            Err(error) => s.error = Some(error.to_string().into()),
        });
    }
}
