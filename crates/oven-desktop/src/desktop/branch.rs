use super::*;
use crate::model::{Row, RowKind};
use oven_llm::ImageRef;

pub(super) struct Draft {
    pub text: String,
    pub images: Vec<ImageRef>,
}

pub(super) struct Editor {
    pub index: usize,
    pub field: Entity<Field>,
}

struct Branch {
    index: usize,
    answer: Option<String>,
    draft: Option<Draft>,
}

impl Branch {
    // A question tool and its reply form one exchange. At that boundary,
    // turn the question into assistant text so no unresolved call is replayed.
    fn at(rows: &[Arc<Row>], raw: usize, edited: Option<String>) -> Option<Self> {
        let row = rows.get(raw)?;
        let text = edited.unwrap_or_else(|| row.body.clone());
        let mut draft = None;
        let mut index = row.message_index?;
        let mut answer = None;
        match row.kind {
            RowKind::User => {
                draft = Some(Draft {
                    text,
                    images: row.images.clone(),
                });
            }
            RowKind::Reply => {
                let question = rows[..raw]
                    .iter()
                    .rposition(|r| matches!(r.kind, RowKind::Question(_)))?;
                let prefix = Self::at(rows, question, None)?;
                index = prefix.index;
                answer = prefix.answer;
                draft = Some(Draft {
                    text,
                    images: vec![],
                });
            }
            RowKind::Assistant | RowKind::Question(_) => {
                let mut parts: Vec<_> = rows[..raw]
                    .iter()
                    .filter(|r| r.message_index == Some(index) && r.kind == RowKind::Assistant)
                    .map(|r| r.body.as_str())
                    .collect();
                parts.push(&text);
                answer = Some(parts.join("\n\n"));
            }
            _ => return None,
        }
        Some(Self {
            index,
            answer,
            draft,
        })
    }
}

impl Desktop {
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
            cx.spawn(async move |view, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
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
                    })
                    .await;
                let _ = view.update(cx, |s, cx| match result {
                    Ok(entries) => cx.write_to_clipboard(ClipboardItem { entries }),
                    Err(e) => {
                        s.error = Some(e.into());
                        cx.notify();
                    }
                });
            })
            .detach();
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
        self.message_menu = None;
        cx.notify();
        let Some(id) = self.active else { return };
        let c = &self.chats[&id];
        if c.panel != Panel::Chat {
            return;
        }
        if action == Key::Copy {
            self.copy_message(index, true, cx);
            return;
        }
        let Some(row) = Activity::row(&c.frame, index) else {
            return;
        };
        if !c.idle() || self.branching || row.message_index.is_none() {
            return;
        }
        if action == Key::Edit {
            let field = Field::new(Key::NoteBody, false, cx);
            field.update(cx, |f, cx| f.set(row.body.clone(), cx));
            field.read(cx).focus.clone().focus(w, cx);
            self.editor = Some(Editor { index, field });
        } else {
            self.branch(index, None, cx);
        }
    }

    pub(super) fn branch(&mut self, index: usize, edited: Option<String>, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let c = &self.chats[&id];
        if !c.idle() || self.branching || self.deleting.is_some() {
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
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = view.update(cx, |s, cx| {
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
                cx.notify();
            });
        })
        .detach();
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
        let question = Branch::at(&rows, 1, None).unwrap();
        assert_eq!(question.answer.as_deref(), Some("which?"));
        let reply = Branch::at(&rows, 2, Some("B".into())).unwrap();
        assert_eq!(reply.index, 1);
        assert_eq!(reply.answer.as_deref(), Some("which?"));
        assert_eq!(reply.draft.unwrap().text, "B");
        assert_eq!(
            Branch::at(&rows, 3, None).unwrap().answer.as_deref(),
            Some("first")
        );
        assert_eq!(
            Branch::at(&rows, 4, Some("edited".into()))
                .unwrap()
                .answer
                .as_deref(),
            Some("first\n\nedited")
        );
    }
}
