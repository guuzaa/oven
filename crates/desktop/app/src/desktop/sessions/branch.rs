use super::EditTarget;
use crate::desktop::{Activity, Chat, Desktop, Key, Panel, images, runtime};
use crate::model::{Row, RowKind};
use gpui::{ClipboardEntry, ClipboardItem, Context, Window};
use oven_llm::ImageRef;
use std::sync::Arc;

pub(super) struct Draft {
    pub text: String,
    pub images: Vec<ImageRef>,
}

struct Branch {
    index: usize,
    answer: Option<String>,
    draft: Option<Draft>,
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
    fn at(rows: &[Arc<Row>], raw: usize, edited: Option<String>) -> Option<Self> {
        let row = rows.get(raw)?;
        let expected = if edited.is_some() {
            Key::Edit
        } else {
            Key::Fork
        };
        if row.branch_action()? != expected {
            return None;
        }
        let Some(text) = edited else {
            return Self::answer(rows, raw);
        };
        let mut branch = if row.kind == RowKind::Reply {
            let question = rows[..raw]
                .iter()
                .rposition(|r| matches!(r.kind, RowKind::Question(_)))?;
            Self::answer(rows, question)?
        } else {
            Self {
                index: row.message_index?,
                answer: None,
                draft: None,
            }
        };
        branch.draft = Some(Draft {
            text,
            images: row.images.clone(),
        });
        Some(branch)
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
            draft: None,
        })
    }
}

impl Desktop {
    pub(in crate::desktop) fn can_branch(&self, chat: &Chat) -> bool {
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
        let Some(c) = self.active_chat() else {
            return;
        };
        if use_selection && let Some(text) = c.reading.selected(index) {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
            return;
        }
        let Some(row) = Activity::row(&c.frame, index) else {
            if let Some(prompt) = c.pending() {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    prompt.text.render(self.lang).to_string(),
                ));
            }
            return;
        };
        if !row.body.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(row.body.clone()));
        } else if !row.images.is_empty() {
            let images = row.images.clone();
            let job = cx.background_executor().spawn(async move {
                images
                    .iter()
                    .map(|image| images::original(image).map(ClipboardEntry::Image))
                    .collect::<Result<Vec<_>, String>>()
            });
            Self::on_task(job, cx, |s, result, cx| match result {
                Ok(entries) => cx.write_to_clipboard(ClipboardItem { entries }),
                Err(e) => s.error = Some(e.into()),
            });
        } else if let RowKind::Tool(title) = &row.kind {
            cx.write_to_clipboard(ClipboardItem::new_string(
                row.detail.as_ref().unwrap_or(title).clone(),
            ));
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
        if action == Key::Copy {
            self.copy_message(index, true, cx);
            return;
        }
        let Some(row) = Activity::row(&c.frame, index) else {
            return;
        };
        if !self.can_branch(c) || row.branch_action() != Some(action) {
            return;
        }
        if action == Key::Edit {
            self.open_editor(EditTarget::Branch(index), row.body.clone(), w, cx);
        } else {
            self.branch(index, None, cx);
        }
    }

    pub(in crate::desktop) fn branch(
        &mut self,
        index: usize,
        edited: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active else { return };
        let c = &self.chats[&id];
        if !self.can_branch(c) {
            return;
        }
        let Some(source) = c.saved_id().map(str::to_owned) else {
            return;
        };
        let Some(mut branch) = Branch::at(&c.frame.history.rows, index, edited) else {
            return;
        };
        let root = c.root.clone();
        let path = root.clone();
        self.branching = true;
        self.close_editor(cx);
        let task = self.workers.background(async move {
            let dir = oven_app::dirs::sessions_dir().ok_or(runtime::OpenError(Key::NoStore))?;
            if let Some(draft) = &mut branch.draft {
                for image in &mut draft.images {
                    *image = oven_app::images::detach(image).map_err(anyhow::Error::msg)?;
                }
            }
            let session = oven_app::session::Session::open(&dir, &source).await?;
            let key = session.branch(&path, branch.index, branch.answer).await?;
            Ok::<_, anyhow::Error>((key, branch.draft))
        });
        Self::on_result(task, cx, move |s, result, cx| {
            s.branching = false;
            match result {
                Ok((key, draft)) => {
                    s.load_history(vec![root.clone()], cx);
                    if s.active == Some(id) && !s.navigation.loading() {
                        s.open_with_draft(root, key, draft, cx);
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
            Arc::new(row)
        })
        .collect();
        let prompt = Branch::at(&rows, 0, Some("new".into())).unwrap();
        assert_eq!(prompt.index, 0);
        assert_eq!(prompt.draft.unwrap().text, "new");
        for i in [0, 1, 2] {
            assert!(Branch::at(&rows, i, None).is_none());
        }
        for i in [1, 3, 4] {
            assert!(Branch::at(&rows, i, Some("edited".into())).is_none());
        }
        let reply = Branch::at(&rows, 2, Some("B".into())).unwrap();
        assert_eq!(reply.index, 1);
        assert_eq!(reply.answer.as_deref(), Some("which?"));
        assert_eq!(reply.draft.unwrap().text, "B");
        assert_eq!(
            Branch::at(&rows, 3, None).unwrap().answer.as_deref(),
            Some("first")
        );
        assert_eq!(
            Branch::at(&rows, 4, None).unwrap().answer.as_deref(),
            Some("first\n\nlast")
        );
    }
}
