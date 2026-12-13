//! Uncommitted rows keep tool calls in start order until history takes over.
use super::{Row, RowKind};
use crate::i18n::{Caption, Key};
use oven_app::{AnswerTool, Question, ToolCallId, ToolEvent};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Default)]
pub struct Activity {
    pub rows: Vec<Arc<Row>>,
    calls: HashMap<ToolCallId, usize>,
    // The answer tool is exclusive. The live prompt is rendered from pending_request.
    question: Option<Arc<Question>>,
}

impl Activity {
    pub fn event(&mut self, event: &ToolEvent, live: &mut Arc<String>, progress: &mut Caption) {
        match event {
            ToolEvent::Started {
                call_id,
                name,
                view,
            } => {
                if !live.is_empty() {
                    self.rows.push(Arc::new(Row::new(
                        RowKind::Assistant,
                        Arc::unwrap_or_clone(std::mem::take(live)),
                    )));
                }
                if name == AnswerTool::NAME {
                    *progress = Key::Waiting.into();
                    self.question = Some(Arc::new(Question {
                        question: view
                            .summary
                            .strip_prefix(AnswerTool::VERB)
                            .unwrap_or(&view.summary)
                            .trim()
                            .to_owned(),
                        options: vec![],
                    }));
                    return;
                }
                *progress = view.summary.clone().into();
                let mut row = Row::new(RowKind::Tool(view.summary.clone()), "");
                row.running = true;
                row.detail = view.detail.clone();
                self.calls.insert(*call_id, self.rows.len());
                self.rows.push(Arc::new(row));
            }
            ToolEvent::QuestionAsked { question, .. } => {
                self.question = Some(Arc::new(question.clone()))
            }
            ToolEvent::OutputDelta { call_id, text, .. } => {
                if let Some(&index) = self.calls.get(call_id) {
                    Arc::make_mut(&mut self.rows[index]).body.push_str(text);
                }
            }
            ToolEvent::Finished {
                call_id,
                name,
                result,
                detail,
                ..
            } => {
                *progress = Key::Running.into();
                if name == AnswerTool::NAME {
                    if let Some(q) = self.question.take() {
                        self.rows
                            .push(Arc::new(Row::question(Arc::unwrap_or_clone(q))));
                    }
                    if result.is_success()
                        && let Some(reply) = Row::answer(result.output())
                    {
                        self.rows.push(Arc::new(reply));
                        return;
                    }
                }
                let index = self.calls.remove(call_id).unwrap_or_else(|| {
                    self.rows
                        .push(Arc::new(Row::new(RowKind::Tool(name.clone()), "")));
                    self.rows.len() - 1
                });
                let row = Arc::make_mut(&mut self.rows[index]);
                row.running = false;
                row.failed = !result.is_success();
                if !result.output().is_empty() {
                    row.body = result.output().into();
                }
                if row.detail.is_none() && detail.as_deref() != Some(row.body.as_str()) {
                    row.detail = detail.clone();
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_app::{ToolOutputStream, ToolResult, ToolView};

    #[test]
    fn parallel_tools_stream_and_finish_in_start_order() {
        let mut tools = Activity::default();
        let mut live = Arc::new("before".to_owned());
        let mut progress = Key::Running.into();
        let a = ToolCallId::next();
        let b = ToolCallId::next();
        for (call_id, name) in [(a, "first"), (b, "second")] {
            tools.event(
                &ToolEvent::Started {
                    call_id,
                    name: name.into(),
                    view: ToolView::named(name),
                },
                &mut live,
                &mut progress,
            );
        }
        assert!(live.is_empty());
        tools.event(
            &ToolEvent::OutputDelta {
                call_id: a,
                stream: ToolOutputStream::Stdout,
                text: "partial".into(),
            },
            &mut live,
            &mut progress,
        );
        let old = tools.rows.clone();
        for (call_id, result) in [
            (
                b,
                ToolResult::Rejected {
                    reason: "refused".into(),
                },
            ),
            (
                a,
                ToolResult::Success {
                    output: "complete".into(),
                },
            ),
        ] {
            tools.event(
                &ToolEvent::Finished {
                    call_id,
                    name: "tool".into(),
                    result,
                    detail: None,
                    duration_ms: 3,
                },
                &mut live,
                &mut progress,
            );
        }
        assert_eq!(tools.rows[0].body, "before");
        assert_eq!(old[1].body, "partial");
        assert!(old[1].running);
        assert_eq!(tools.rows[1].body, "complete");
        assert!(!tools.rows[1].running);
        assert_eq!(tools.rows[2].body, "refused");
        assert!(tools.rows[2].failed);
    }
}
