use super::*;
use crate::model::{Row, RowKind};
use oven_llm::ImageRef;

pub(super) struct Draft {
    pub text: String,
    pub images: Vec<ImageRef>,
}

pub(super) enum EditTarget {
    Branch(usize),
    Title(String),
}
pub(super) struct Editor {
    pub target: EditTarget,
    pub field: Entity<Field>,
}

struct Branch {
    index: usize,
    answer: Option<String>,
    draft: Option<Draft>,
}

impl Row {
    pub(super) fn branch_action(&self) -> Option<Key> {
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
    pub(super) fn can_branch(&self, chat: &Chat) -> bool {
        // Only rows in the saved prefix carry a message_index. A later turn
        // can keep streaming while we copy that prefix into a new session.
        !chat.read_only()
            && !self.branching
            && self.deleting.is_none()
            && chat.frame.levels.session.id.is_some()
            && !matches!(
                chat.frame.levels.phase,
                oven_app::AppPhase::Compacting { .. } | oven_app::AppPhase::ShuttingDown
            )
    }

    pub(super) fn copy_message(
        &mut self,
        index: usize,
        use_selection: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = self.active.and_then(|id| self.chats.get(&id)) else {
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
                    .into_iter()
                    .map(|image| {
                        let format = if image.media_type == "image/png" {
                            ImageFormat::Png
                        } else {
                            ImageFormat::Jpeg
                        };
                        Ok(ClipboardEntry::Image(Image::from_bytes(
                            format,
                            image.read()?.to_vec(),
                        )))
                    })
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

    pub(super) fn message_action(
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
            let field = Field::new(Key::NoteBody, false, cx);
            field.update(cx, |f, cx| f.set(row.body.clone(), cx));
            field.read(cx).focus.clone().focus(w, cx);
            self.editor = Some(Editor {
                target: EditTarget::Branch(index),
                field,
            });
        } else {
            self.branch(index, None, cx);
        }
    }

    pub(super) fn save_editor(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn branch(&mut self, index: usize, edited: Option<String>, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let c = &self.chats[&id];
        if !self.can_branch(c) {
            return;
        }
        let Some(source) = c.frame.levels.session.id.clone() else {
            return;
        };
        let Some(mut branch) = Branch::at(&c.frame.history.rows, index, edited) else {
            return;
        };
        let root = c.root.clone();
        let path = root.clone();
        self.branching = true;
        self.editor = None;
        self.refocus = true;
        cx.notify();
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
