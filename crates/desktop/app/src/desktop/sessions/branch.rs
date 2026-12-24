use crate::desktop::chat::MessageEdit;
use crate::desktop::{Activity, Chat, Desktop, Field, Key, Panel, images, runtime};
use crate::model::{Row, RowKind};
use crate::ui::input::inline::{Fragment, Item};
use gpui::{ClipboardEntry, ClipboardItem, Context, Window};
use oven_app::{Command, Input};
use std::sync::Arc;

struct Branch {
    index: usize,
    answer: Option<String>,
    timestamp: u64,
}

impl Row {
    pub(in crate::desktop) fn branch_action(&self) -> Option<Key> {
        self.message_index?;
        match self.kind {
            RowKind::User | RowKind::Reply => Some(Key::Edit),
            RowKind::Assistant => Some(Key::Fork),
            _ => None,
        }
    }
}

impl Branch {
    // A question tool and its reply form one exchange. At that boundary,
    // turn the question into assistant text so no unresolved call is replayed.
    fn at(rows: &[Arc<Row>], raw: usize, edit: bool) -> Option<Self> {
        let row = rows.get(raw)?;
        let expected = if edit { Key::Edit } else { Key::Fork };
        if row.branch_action()? != expected {
            return None;
        }
        if !edit {
            return Self::answer(rows, raw);
        };
        if row.kind == RowKind::Reply {
            let question = rows[..raw]
                .iter()
                .rposition(|r| matches!(r.kind, RowKind::Question(_)))?;
            Self::answer(rows, question)
        } else {
            Some(Self {
                index: row.message_index?,
                answer: None,
                timestamp: row.timestamp_ms?,
            })
        }
    }

    fn answer(rows: &[Arc<Row>], raw: usize) -> Option<Self> {
        let row = rows.get(raw)?;
        let index = row.message_index?;
        let mut parts: Vec<_> = rows[..raw]
            .iter()
            .filter(|r| r.message_index == Some(index) && r.kind == RowKind::Assistant)
            .map(|r| r.body.as_str())
            .collect();
        parts.push(&row.body);
        Some(Self {
            index,
            answer: Some(parts.join("\n\n")),
            timestamp: row.timestamp_ms?,
        })
    }
}

impl Desktop {
    pub(in crate::desktop) fn can_branch(&self, chat: &Chat) -> bool {
        chat.composer.edit.is_none() && self.can_change_history(chat)
    }

    fn can_change_history(&self, chat: &Chat) -> bool {
        // Only rows in the saved prefix carry a message_index. A later turn
        // can keep streaming while we copy that prefix into a new session.
        !chat.read_only()
            && !self.branching
            && self.deleting.is_none()
            && chat.saved_id().is_some()
            && !matches!(
                chat.frame.levels.phase,
                oven_app::AppPhase::Compacting { .. } | oven_app::AppPhase::ShuttingDown
            )
    }

    pub(in crate::desktop) fn copy_message(
        &mut self,
        index: usize,
        use_selection: bool,
        cx: &mut Context<Self>,
    ) {
        if use_selection && self.copy_reading(Some(index), cx) {
            return;
        }
        let Some(c) = self.active_chat() else {
            return;
        };
        if c.frame.history.deferred_message(index).is_some() {
            return;
        }
        let Some(row) = Activity::row(&c.frame, index) else {
            if let Some(prompt) = c.pending() {
                self.copy_text(prompt.text.render(self.lang).to_string(), cx);
            }
            return;
        };
        if c.activity.is_final_reply(index) {
            let answer = crate::desktop::chat::activity::answer_parts(&c.frame.history.rows, index)
                .collect::<Vec<_>>()
                .join("\n\n");
            self.copy_text(answer, cx);
        } else if !row.body.is_empty() {
            self.copy_text(row.body.clone(), cx);
        } else if !row.images.is_empty() {
            let images = row.images.clone();
            let job = cx.background_executor().spawn(async move {
                images
                    .iter()
                    .map(|image| images::original(image).map(ClipboardEntry::Image))
                    .collect::<Result<Vec<_>, String>>()
            });
            Self::on_task(job, cx, |s, result, cx| match result {
                Ok(entries) => s.copy_item(ClipboardItem { entries }, cx),
                Err(e) => s.error = Some(e.into()),
            });
        } else if let RowKind::Tool(title) = &row.kind {
            self.copy_text(row.detail.as_ref().unwrap_or(title).clone(), cx);
        }
    }

    pub(in crate::desktop) fn message_action(
        &mut self,
        index: usize,
        action: Key,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        cx.notify();
        let Some(id) = self.active else { return };
        let c = &self.chats[&id];
        if c.panel() != Panel::Chat {
            return;
        }
        if action == Key::Quote && c.quotable(index) {
            let draft = c.composer.draft.clone();
            if draft.read(cx).composing() {
                return;
            }
            let quote = Item::Quote(c.reading.quote(draft.entity_id()));
            draft.update(cx, |f, cx| {
                if !f.items.iter().any(|item| item.item == quote) {
                    f.insert_item(quote, cx);
                }
                f.focus.focus(w, cx);
                w.notify_text_input_changed(&f.focus);
            });
            self.chats.get_mut(&id).unwrap().reading.clear_selection();
            return;
        }
        if action == Key::Copy {
            self.copy_message(index, true, cx);
            return;
        }
        if c.frame.history.deferred_message(index).is_some() {
            return;
        }
        let Some(row) = Activity::row(&c.frame, index) else {
            return;
        };
        if !self.can_branch(c) || row.branch_action() != Some(action) {
            return;
        }
        if action == Key::Edit {
            if !c.idle() {
                return;
            }
            // Keep the original draft, its undo history and attachments untouched.
            let field = Field::new(Key::Draft, false, cx);
            field.update(cx, |f, cx| {
                f.set(row.body.clone(), cx);
                f.focus.clone().focus(w, cx);
            });
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            let c = self.chats.get_mut(&id).unwrap();
            c.close_pickers();
            c.composer.edit = Some(MessageEdit {
                index,
                history: c.frame.history.clone(),
                field,
            });
            self.refocus = false;
        } else {
            self.branch(index, cx);
        }
    }

    pub(in crate::desktop) fn cancel_message_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.active_chat_mut() {
            c.composer.edit = None;
            c.composer.expanded = false;
            self.refocus = true;
            cx.notify();
        }
    }

    pub(in crate::desktop) fn can_confirm_edit(&self, c: &Chat, cx: &gpui::App) -> bool {
        c.idle()
            && self.can_change_history(c)
            && c.composer.edit.as_ref().is_some_and(|edit| {
                let field = edit.field.read(cx);
                !field.composing() && !field.text.trim().is_empty()
            })
    }

    pub(in crate::desktop) fn confirm_message_edit(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.active_chat() else { return };
        if !self.can_confirm_edit(c, cx) {
            return;
        }
        let edit = c.composer.edit.as_ref().unwrap();
        if !edit.history.same_generation(&c.frame.history) {
            self.error = Some(Key::Expired.into());
            cx.notify();
            return;
        }
        let index = edit.index;
        let text = edit.field.read(cx).text.clone();
        let Some(target) = Branch::at(&c.frame.history.rows, index, true) else {
            return;
        };
        let input = Input::Edit {
            index: target.index,
            timestamp: target.timestamp,
            history_len: c.frame.history.message_count,
            question: target.answer,
            text: text.clone(),
        };
        let mut attachments = Fragment {
            text: text.clone(),
            ..Default::default()
        };
        for image in &c.frame.history.rows[index].images {
            attachments.push(Item::Image(image.clone()));
        }
        let c = self.active_chat_mut().unwrap();
        if c.command(Command::Submit { input }) {
            c.track_submission(text, attachments);
            self.cancel_message_edit(cx);
        }
    }

    pub(in crate::desktop) fn branch(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let c = &self.chats[&id];
        if !self.can_branch(c) {
            return;
        }
        let Some(source) = c.saved_id().map(str::to_owned) else {
            return;
        };
        let Some(branch) = Branch::at(&c.frame.history.rows, index, false) else {
            return;
        };
        let base = c.default_title(self.lang);
        let title = self.unique_title(&c.root, None, &base);
        let title = (title != base).then_some(title);
        let root = c.root.clone();
        let path = root.clone();
        self.branching = true;
        self.close_editor(cx);
        let task = self.workers.background(async move {
            let dir = oven_app::dirs::sessions_dir().ok_or(runtime::OpenError(Key::NoStore))?;
            let session = oven_app::session::Session::open(&dir, &source).await?;
            let key = session
                .branch_with_title(&path, branch.index, branch.answer, title)
                .await?;
            Ok::<_, anyhow::Error>(key)
        });
        Self::on_result(task, cx, move |s, result, cx| {
            s.branching = false;
            match result {
                Ok(key) => {
                    s.load_history(vec![root.clone()], cx);
                    if s.active == Some(id) && !s.navigation.loading() {
                        s.open(root, key, cx);
                    }
                }
                Err(e) => s.error = Some(e.to_string().into()),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Branch, Row, RowKind};
    #[test]
    fn branch_targets_exact_question_reply_and_answer_block() {
        let rows: Vec<_> = [
            (0, RowKind::User, "ask"),
            (1, RowKind::Question(vec![]), "which?"),
            (2, RowKind::Reply, "A"),
            (3, RowKind::Assistant, "first"),
            (3, RowKind::Assistant, "last"),
        ]
        .into_iter()
        .map(|(i, kind, text)| {
            let mut row = Row::new(kind, text);
            row.message_index = Some(i);
            row.timestamp_ms = Some(i as u64);
            Arc::new(row)
        })
        .collect();
        let prompt = Branch::at(&rows, 0, true).unwrap();
        assert_eq!(prompt.index, 0);
        assert_eq!(prompt.timestamp, 0);
        for i in [0, 1, 2] {
            assert!(Branch::at(&rows, i, false).is_none());
        }
        for i in [1, 3, 4] {
            assert!(Branch::at(&rows, i, true).is_none());
        }
        let reply = Branch::at(&rows, 2, true).unwrap();
        assert_eq!(reply.index, 1);
        assert_eq!(reply.answer.as_deref(), Some("which?"));
        assert_eq!(reply.timestamp, 1);
        assert_eq!(
            Branch::at(&rows, 3, false).unwrap().answer.as_deref(),
            Some("first")
        );
        assert_eq!(
            Branch::at(&rows, 4, false).unwrap().answer.as_deref(),
            Some("first\n\nlast")
        );
    }
}
