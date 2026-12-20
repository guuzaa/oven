use crate::desktop::{Desktop, Field, Key, runtime};
use gpui::{Context, Entity, Window};

pub(in crate::desktop) enum EditTarget {
    Branch(usize),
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
            EditTarget::Branch(_) => Key::NoteBody,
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
            EditTarget::Branch(index) => {
                if !text.trim().is_empty() {
                    self.branch(*index, Some(text), cx)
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
        let title = (!text.is_empty()).then_some(text);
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
        self.close_editor(cx);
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
