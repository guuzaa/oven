//! Fold deltas before publishing a snapshot. A watch receiver may skip frames.
use super::{Block, BlockKind, outcome::TaskSource};
use oven_app::{AnswerTool, StreamEvent, ToolCallId, ToolEvent};
use std::{collections::HashMap, sync::Arc};

impl Block {
    // Keep the first event's time across subsequent deltas and redraws.
    pub(super) fn at(mut self, timestamp_ms: u64) -> Arc<Self> {
        self.timestamp_ms = Some(timestamp_ms);
        Arc::new(self)
    }
}

#[derive(Default)]
pub(super) struct Turn {
    pub model: Option<Arc<str>>,
    calls: HashMap<ToolCallId, usize>,
    question: Option<Arc<Block>>,
    pub end: Option<oven_client::TurnEnd>,
}

impl Turn {
    pub fn sync_approval(&self, rows: &mut [Arc<Block>], pending: Option<ToolCallId>) {
        for (&id, &index) in &self.calls {
            let Some(row) = rows.get_mut(index) else {
                continue;
            };
            let status = (pending == Some(id)).then_some(crate::i18n::Key::AwaitingApproval);
            if row.tool_status != status {
                Arc::make_mut(row).tool_status = status;
            }
        }
    }

    pub fn tool(&mut self, rows: &mut Vec<Arc<Block>>, at: u64, event: &ToolEvent) {
        match event {
            ToolEvent::Started {
                call_id,
                name,
                view,
            } => {
                finish_stream(rows, None);
                // The exclusive answer request carries the full structured question.
                if name != AnswerTool::NAME {
                    self.calls.insert(*call_id, rows.len());
                    let mut row = Block::tool(name, view.clone(), TaskSource::Live(*call_id));
                    row.running = true;
                    rows.push(Arc::new(row));
                }
            }
            ToolEvent::QuestionAsked { question, .. } => {
                let mut row = Block::question(question.clone());
                row.model.clone_from(&self.model);
                self.question = Some(row.at(at));
            }
            ToolEvent::OutputDelta { call_id, text, .. } => {
                if let Some(&index) = self.calls.get(call_id) {
                    Arc::make_mut(&mut rows[index]).body.push_str(text);
                }
            }
            ToolEvent::Finished {
                call_id,
                name,
                result,
                detail,
                ..
            } => {
                if name == AnswerTool::NAME {
                    if let Some(q) = self.question.take() {
                        rows.push(q);
                    }
                    if result.is_success()
                        && let Some(reply) = Block::answer(result.output())
                    {
                        rows.push(reply.at(at));
                        return;
                    }
                }
                let index = self.calls.remove(call_id).unwrap_or_else(|| {
                    rows.push(Arc::new(Block::new(BlockKind::Tool(name.clone()), "")));
                    rows.len() - 1
                });
                let row = Arc::make_mut(&mut rows[index]);
                row.running = false;
                row.tool_status = match result {
                    oven_app::ToolResult::Rejected { .. } => Some(crate::i18n::Key::TraceRejected),
                    oven_app::ToolResult::Cancelled => Some(crate::i18n::Key::Stopped),
                    _ => None,
                };
                row.failed = !result.is_success();
                if !result.output().is_empty() {
                    row.body = result.output().into();
                }
                if (row.detail.is_none() || (name == oven_app::PTC_TOOL && detail.is_some()))
                    && detail.as_deref() != Some(row.body.as_str())
                {
                    row.detail = detail.clone();
                }
            }
            ToolEvent::ApprovalRequested { .. } => {}
        }
    }
}

pub(super) fn finish_stream(rows: &mut [Arc<Block>], duration: Option<u64>) {
    if let Some(last) = rows.last_mut()
        && last.running
        && matches!(last.kind, BlockKind::Assistant | BlockKind::Thinking(_))
    {
        let row = Arc::make_mut(last);
        row.running = false;
        if let BlockKind::Thinking(ms) = &mut row.kind {
            *ms = duration;
        }
    }
}

impl Turn {
    pub(super) fn stream(&self, rows: &mut Vec<Arc<Block>>, at: u64, event: &StreamEvent) {
        let (kind, text) = match event {
            StreamEvent::ThinkingDone { duration_ms } => {
                return finish_stream(rows, Some(*duration_ms));
            }
            StreamEvent::ThinkingDelta { text } => (BlockKind::Thinking(None), text),
            StreamEvent::TextDelta { text } => (BlockKind::Assistant, text),
        };
        if text.is_empty() {
            return;
        }
        if let Some(last) = rows.last_mut()
            && last.running
            && last.kind == kind
        {
            Arc::make_mut(last).body.push_str(text);
        } else {
            // Very short thinking spans have no ThinkingDone event.
            finish_stream(rows, None);
            let mut row = Block::new(kind, text);
            if row.kind == BlockKind::Assistant {
                row.model.clone_from(&self.model);
            }
            row.running = true;
            rows.push(row.at(at));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use oven_app::{ToolOutputStream, ToolResult, ToolView};

    #[test]
    fn streaming_preserves_the_first_delta_time() {
        let mut rows = vec![];
        let delta = StreamEvent::TextDelta { text: "a".into() };
        let turn = Turn {
            model: Some("vendor/first".into()),
            ..Turn::default()
        };
        turn.stream(&mut rows, 1234, &delta);
        turn.stream(&mut rows, 5678, &delta);
        finish_stream(&mut rows, None);
        assert_eq!(rows[0].body, "aa");
        assert_eq!(rows[0].timestamp_ms, Some(1234));
        assert_eq!(rows[0].model.as_deref(), Some("vendor/first"));
    }

    #[test]
    fn untimed_thought_ends_before_text() {
        let turn = Turn::default();
        let mut rows = vec![];
        turn.stream(
            &mut rows,
            1000,
            &StreamEvent::ThinkingDelta {
                text: "first".into(),
            },
        );
        let snapshot = rows.clone();
        turn.stream(
            &mut rows,
            1000,
            &StreamEvent::TextDelta {
                text: "second".into(),
            },
        );
        assert!(snapshot[0].running);
        assert_eq!(rows[0].kind, BlockKind::Thinking(None));
        assert!(!rows[0].running);
        assert_eq!(rows[1].kind, BlockKind::Assistant);
        assert!(rows[1].running);
    }

    #[test]
    fn parallel_tools_stream_and_finish_in_start_order() {
        let mut tools = Turn::default();
        let mut rows = vec![];
        tools.stream(
            &mut rows,
            1000,
            &StreamEvent::TextDelta {
                text: "before".into(),
            },
        );
        let a = ToolCallId::next();
        let b = ToolCallId::next();
        for (call_id, name) in [(a, "first"), (b, "second")] {
            tools.tool(
                &mut rows,
                1000,
                &ToolEvent::Started {
                    call_id,
                    name: name.into(),
                    view: ToolView::named(name),
                },
            );
        }
        assert!(!rows[0].running);
        tools.sync_approval(&mut rows, Some(b));
        assert_eq!(rows[1].tool_status, None);
        assert_eq!(
            rows[2].tool_status,
            Some(crate::i18n::Key::AwaitingApproval)
        );
        tools.sync_approval(&mut rows, None);
        assert_eq!(rows[2].tool_status, None);
        tools.tool(
            &mut rows,
            1000,
            &ToolEvent::OutputDelta {
                call_id: a,
                stream: ToolOutputStream::Stdout,
                text: "partial".into(),
            },
        );
        let old = rows.clone();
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
            tools.tool(
                &mut rows,
                1000,
                &ToolEvent::Finished {
                    call_id,
                    name: "tool".into(),
                    result,
                    detail: None,
                    duration_ms: 3,
                },
            );
        }
        assert_eq!(rows[0].body, "before");
        assert_eq!(old[1].body, "partial");
        assert!(old[1].running);
        assert_eq!(rows[1].body, "complete");
        assert!(!rows[1].running);
        assert_eq!(rows[2].body, "refused");
        assert_eq!(rows[2].tool_status, Some(crate::i18n::Key::TraceRejected));
        assert!(rows[2].failed);
    }
}
