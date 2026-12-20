use super::*;

impl Desktop {
    pub(super) fn rename_chat(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.active.and_then(|i| self.chats.get(&i)) else {
            return;
        };
        let Some(id) = chat.frame.levels.session.id.clone() else {
            return;
        };
        self.edit_title(id, chat.title(self.lang), w, cx)
    }
    pub(super) fn edit_title(
        &mut self,
        id: String,
        title: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_workspace_focus(w, cx);
        let field = Field::new(Key::RenameChat, false, cx);
        field.update(cx, |f, cx| {
            f.set(title, cx);
            f.focus.clone().focus(w, cx);
            f.select_all(w, cx);
        });
        self.editor = Some(branch::Editor {
            target: branch::EditTarget::Title(id),
            field,
        });
        self.refocus = false;
        cx.notify();
    }

    pub(super) fn save_title(&mut self, id: String, text: String, cx: &mut Context<Self>) {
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
        self.editor = None;
        self.refocus = true;
        cx.notify();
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
