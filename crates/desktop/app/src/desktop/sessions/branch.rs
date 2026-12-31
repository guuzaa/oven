use crate::desktop::session::MessageEdit;
use crate::desktop::{Activity, Desktop, Field, Key, Panel, Session, images};
use crate::i18n::error::{Localized, describe, diagnostic};
use crate::model::{Block, BlockKind, Page};
use crate::ui::input::inline::Item;
use gpui::{ClipboardEntry, ClipboardItem, Context, Window};
use oven_app::{Command, Input};
use std::sync::Arc;

struct Branch {
    index: usize,
    answer: Option<String>,
    timestamp: u64,
}

impl Block {
    pub(in crate::desktop) fn branch_action(&self) -> Option<Key> {
        self.message_index?;
        match self.kind {
            BlockKind::User | BlockKind::Reply => Some(Key::Edit),
            BlockKind::Assistant => Some(Key::Fork),
            _ => None,
        }
    }
}

impl Branch {
    // A question tool and its reply form one exchange. At that boundary,
    // turn the question into assistant text so no unresolved call is replayed.
    fn at(rows: &[Arc<Block>], raw: usize, edit: bool) -> Option<Self> {
        let row = rows.get(raw)?;
        let expected = if edit { Key::Edit } else { Key::Fork };
        if row.branch_action()? != expected {
            return None;
        }
        if !edit {
            return Self::answer(rows, raw);
        };
        if row.kind == BlockKind::Reply {
            let question = rows[..raw]
                .iter()
                .rposition(|r| matches!(r.kind, BlockKind::Question(_)))?;
            Self::answer(rows, question)
        } else {
            Some(Self {
                index: row.message_index?,
                answer: None,
                timestamp: row.timestamp_ms?,
            })
        }
    }

    fn answer(rows: &[Arc<Block>], raw: usize) -> Option<Self> {
        let row = rows.get(raw)?;
        let index = row.message_index?;
        Some(Self {
            index,
            answer: Some(Page::answer_source(rows, raw)),
            timestamp: row.timestamp_ms?,
        })
    }
}

impl Desktop {
    pub(in crate::desktop) fn can_branch(&self, session: &Session) -> bool {
        session.composer.edit.is_none() && self.can_change_history(session)
    }

    fn can_change_history(&self, session: &Session) -> bool {
        // Only rows in the saved prefix carry a message_index. A later turn
        // can keep streaming while we copy that prefix into a new session.
        !session.read_only()
            && !self.branching
            && self.deleting.is_none()
            && session.saved_id().is_some()
            && !matches!(
                session.frame.levels.phase,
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
        let Some(c) = self.reading_id().and_then(|id| self.sessions.get(&id)) else {
            return;
        };
        if c.frame.history.deferred_message(index).is_some() {
            return;
        }
        let Some(row) = Activity::block(&c.frame, index) else {
            if let Some(prompt) = c.pending() {
                self.copy_text(prompt.text.render(self.lang).to_string(), cx);
            }
            return;
        };
        if c.activity.is_final_reply(index) {
            let answer = Page::answer_source(&c.frame.history.blocks, index);
            self.copy_text(answer, cx);
        } else if row.kind == BlockKind::User
            && !row.body.is_empty()
            && (!row.images.is_empty() || row.body.contains("@\""))
        {
            let clip = row
                .message_fragment(&c.root)
                .message_clipboard(row.body.clone(), cx);
            self.copy_item(clip, cx);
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
                Err(e) => s.error = Some(diagnostic(Key::CopyImageFailed, e).into()),
            });
        } else if let BlockKind::Tool(title) = &row.kind {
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
        let Some(id) = self.reading_id() else { return };
        let c = &self.sessions[&id];
        if self.active != Some(id) && !matches!(action, Key::Quote | Key::Copy) {
            return;
        }
        if c.panel() != Panel::Session {
            return;
        }
        if action == Key::SideChat {
            if c.can_ask_side(index)
                && !c.composer.draft.read(cx).composing()
                && let Some(anchor) = c.selection_quote(self.theme).anchor
            {
                let at = c
                    .reading
                    .selection_point()
                    .unwrap_or_else(|| w.mouse_position());
                self.sessions.get_mut(&id).unwrap().reading.hide_popup();
                self.open_side_chat(None, anchor, at, cx);
            }
            return;
        }
        if action == Key::Quote && c.quotable(index) {
            let draft = c.composer.draft.clone();
            if draft.read(cx).composing() {
                return;
            }
            let quote = Item::Quote(c.selection_quote(self.theme));
            draft.update(cx, |f, cx| {
                if !f.items.iter().any(|item| item.item == quote) {
                    f.insert_item(quote, cx);
                }
                f.focus.focus(w, cx);
                w.notify_text_input_changed(&f.focus);
            });
            self.sessions
                .get_mut(&id)
                .unwrap()
                .reading
                .clear_selection();
            return;
        }
        if action == Key::ExportAnswer && c.activity.is_final_reply(index) {
            c.export_answer(index, cx);
            return;
        }
        if action == Key::Copy {
            self.copy_message(index, true, cx);
            return;
        }
        if c.frame.history.deferred_message(index).is_some() {
            return;
        }
        let Some(row) = Activity::block(&c.frame, index) else {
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
            let field = Field::draft(cx);
            let data = row.message_fragment(&c.root);
            field.update(cx, |f, cx| {
                f.set(data.text, cx);
                f.items = data.items;
                f.focus.clone().focus(w, cx);
            });
            self.observe_attachments(id, &field, cx);
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            let c = self.sessions.get_mut(&id).unwrap();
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
        if let Some(c) = self.active_session_mut() {
            c.close_pickers();
            c.composer.edit = None;
            c.composer.expanded = false;
            self.refocus = true;
            cx.notify();
        }
    }

    pub(in crate::desktop) fn can_confirm_edit(&self, c: &Session, cx: &gpui::App) -> bool {
        c.idle()
            && self.can_change_history(c)
            && !c.image_model_mismatch(cx)
            && c.composer.edit.as_ref().is_some_and(|edit| {
                let field = edit.field.read(cx);
                !field.composing() && !field.importing() && !field.text.trim().is_empty()
            })
    }

    pub(in crate::desktop) fn confirm_message_edit(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.active_session() else {
            return;
        };
        if !self.can_confirm_edit(c, cx) {
            return;
        }
        let edit = c.composer.edit.as_ref().unwrap();
        if !edit.history.same_generation(&c.frame.history) {
            self.error = Some(Key::Expired.into());
            cx.notify();
            return;
        }
        if c.frame.levels.provider.needs_setup() {
            self.open_panel(Panel::Providers, cx);
            return;
        }
        let index = edit.index;
        let field = edit.field.read(cx);
        let attachments = field.fragment(0..field.text.len());
        let (text, images) = match attachments.input(&c.root) {
            Input::Images { text, images } => (text, images),
            Input::Chat(text) => (text, vec![]),
            _ => unreachable!(),
        };
        let Some(target) = Branch::at(&c.frame.history.blocks, index, true) else {
            return;
        };
        let input = Input::Edit {
            index: target.index,
            timestamp: target.timestamp,
            history_len: c.frame.history.message_count,
            question: target.answer,
            images: Some(images),
            text: text.clone(),
        };
        let c = self.active_session_mut().unwrap();
        if c.command(Command::Submit { input }) {
            c.track_submission(text, attachments, Vec::new());
            self.cancel_message_edit(cx);
        }
    }

    pub(in crate::desktop) fn branch(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let c = &self.sessions[&id];
        if !self.can_branch(c) {
            return;
        }
        let Some(source) = c.saved_id().map(str::to_owned) else {
            return;
        };
        let Some(branch) = Branch::at(&c.frame.history.blocks, index, false) else {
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
            let dir = oven_app::dirs::sessions_dir().ok_or(Localized(Key::NoStore))?;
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
                Err(e) => s.error = Some(describe(Key::BranchFailed, e).into()),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Block, BlockKind, Branch};
    #[test]
    fn branch_targets_exact_question_reply_and_answer_block() {
        let rows: Vec<_> = [
            (0, BlockKind::User, "ask"),
            (1, BlockKind::Question(vec![]), "which?"),
            (2, BlockKind::Reply, "A"),
            (3, BlockKind::Assistant, "first"),
            (3, BlockKind::Assistant, "last"),
        ]
        .into_iter()
        .map(|(i, kind, text)| {
            let mut row = Block::new(kind, text);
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
