//! Local display names for saved sessions. Never edit the shared history.
use super::*;

impl Desktop {
    pub(crate) fn load_titles(&mut self, titles: runtime::preferences::Titles) {
        self.sidebar.titles = titles;
        self.sidebar.invalidate();
    }

    pub(super) fn rename_chat(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.active.and_then(|i| self.chats.get(&i)) else {
            return;
        };
        let Some(id) = chat.frame.levels.session.id.clone() else {
            return;
        };
        self.edit_title(id, self.sidebar.title(chat, self.lang), w, cx)
    }
    pub(super) fn edit_title(
        &mut self,
        id: String,
        title: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    fn persist_titles(&self, cx: &mut Context<Self>) {
        self.persist(
            runtime::Preference::Titles(self.sidebar.titles.clone()),
            Key::SaveFailed,
            cx,
        );
    }

    pub(super) fn forget_titles(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let before = self.sidebar.titles.len();
        for id in ids {
            self.sidebar.titles.remove(id);
        }
        if before != self.sidebar.titles.len() {
            self.persist_titles(cx);
        }
    }

    pub(super) fn save_title(&mut self, id: String, text: String, cx: &mut Context<Self>) {
        let title = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() {
            self.sidebar.titles.remove(&id);
        } else {
            self.sidebar.titles.insert(id, title);
        }
        self.sidebar.invalidate();
        self.persist_titles(cx);
        self.editor = None;
        self.refocus = true;
        cx.notify();
    }
}
