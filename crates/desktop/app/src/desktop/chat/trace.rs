use crate::desktop::{ChatId, Desktop, Key, Panel};
use crate::model::timeline::{self, Kind, Run};
use gpui::Context;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(in crate::desktop) enum Row {
    Turn {
        task: usize,
        index: Option<usize>,
        start: u64,
        end: u64,
        collapsed: bool,
        expandable: bool,
    },
    Event(usize),
}

pub(in crate::desktop) struct Detail {
    pub index: usize,
    pub body: Option<Option<String>>,
}

#[derive(Default)]
pub(in crate::desktop) struct TracePanel {
    pub loading: bool,
    pub error: Option<String>,
    pub runs: Vec<Run>,
    pub selected: usize,
    pub history: bool,
    pub usage: bool,
    pub failures: bool,
    pub slow: bool,
    pub rows: Arc<Vec<Row>>,
    pub detail: Option<Detail>,
    collapsed: HashSet<usize>,
    pub by_model: bool,
}

impl TracePanel {
    pub(in crate::desktop) fn from_runs(runs: Vec<Run>) -> Self {
        let mut panel = Self {
            selected: runs.len().saturating_sub(1),
            runs,
            ..Default::default()
        };
        panel.rebuild();
        panel
    }

    pub(in crate::desktop) fn select(&mut self, index: usize) {
        self.selected = index;
        self.history = false;
        self.collapsed.clear();
        self.rebuild();
    }

    pub(in crate::desktop) fn toggle(&mut self, task: usize) {
        if !self.collapsed.remove(&task) {
            self.collapsed.insert(task);
        }
        self.rebuild();
    }

    pub(in crate::desktop) fn rebuild(&mut self) {
        self.detail = None;
        let Some(run) = self.runs.get(self.selected) else {
            return;
        };
        let mut groups = vec![(None, Vec::new()); run.tasks.len()];
        let mut rows = Vec::new();
        for (i, s) in run.spans.iter().enumerate() {
            if !self.slow && matches!(s.kind, Kind::Turn) {
                groups[s.task].0 = Some(i);
                continue;
            }
            if self.failures && !matches!(s.status, Some(Key::Failed | Key::TraceRejected)) {
                continue;
            }
            if self.slow {
                if self.failures || !matches!(s.kind, Kind::Turn | Kind::ChildTurn) {
                    rows.push(Row::Event(i));
                }
            } else {
                groups[s.task].1.push(i);
            }
        }
        if self.slow {
            rows.sort_by_key(|r| match r {
                Row::Event(i) => std::cmp::Reverse(run.spans[*i].duration_ms),
                _ => unreachable!(),
            });
        } else {
            let end_ms = |s: &timeline::Span| s.start_ms.saturating_add(s.duration_ms);
            for (task, (index, indices)) in groups.into_iter().enumerate() {
                let turn = index.map(|i| &run.spans[i]);
                if indices.is_empty()
                    && turn.is_none_or(|s| self.failures && s.status != Some(Key::Failed))
                {
                    continue;
                }
                // A live or partial turn may only have completed child events.
                let (start, end) = if let Some(s) = turn {
                    (s.start_ms, end_ms(s))
                } else {
                    let start = run.spans[indices[0]].start_ms;
                    let end = indices
                        .iter()
                        .map(|&i| end_ms(&run.spans[i]))
                        .max()
                        .unwrap_or(start);
                    (start, end)
                };
                let collapsed = self.collapsed.contains(&task);
                rows.push(Row::Turn {
                    task,
                    index,
                    start,
                    end,
                    collapsed,
                    expandable: !indices.is_empty(),
                });
                if !collapsed {
                    rows.extend(indices.into_iter().map(Row::Event));
                }
            }
        }
        self.rows = Arc::new(rows);
    }
}

impl Desktop {
    pub(in crate::desktop) fn load_trace(&mut self, chat_id: ChatId, cx: &mut Context<Self>) {
        if self.active != Some(chat_id) {
            return;
        }
        let chat = self.chats.get_mut(&chat_id).unwrap();
        if chat.panel() != Panel::Chat {
            chat.switch_panel(Panel::Trace);
        }
        self.refocus = chat.panel() != Panel::Chat;
        cx.notify();
        let Some(session) = chat.frame.levels.session.id.clone() else {
            return;
        };
        if chat.trace.loading {
            return;
        }
        chat.trace.loading = true;
        let root = chat.root.clone();
        let expected = session.clone();
        let job = self
            .workers
            .rt
            .spawn(async move { timeline::load(&root, &session).await });
        Self::on_result(job, cx, move |s, result, _| {
            let Some(chat) = s.chats.get_mut(&chat_id) else {
                return;
            };
            if chat.frame.levels.session.id.as_ref() != Some(&expected) {
                return;
            }
            chat.trace = match result {
                Ok(runs) => TracePanel::from_runs(runs),
                Err(error) => TracePanel {
                    error: Some(error.to_string()),
                    ..Default::default()
                },
            };
        });
    }
}

impl Desktop {
    pub(in crate::desktop) fn activate_trace_row(
        &mut self,
        id: ChatId,
        row: Row,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(id) {
            return;
        }
        match row {
            Row::Turn {
                index: Some(index), ..
            } => self.inspect_event(id, index, cx),
            Row::Turn { task, .. } => {
                self.chats.get_mut(&id).unwrap().trace.toggle(task);
                cx.notify();
            }
            Row::Event(index) => self.inspect_event(id, index, cx),
        }
    }

    fn inspect_event(&mut self, id: ChatId, index: usize, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get_mut(&id) else {
            return;
        };
        let state = &mut chat.trace;
        if state.detail.as_ref().is_some_and(|d| d.index == index) {
            state.detail = None;
            cx.notify();
            return;
        }
        let Some(run) = state.runs.get(state.selected) else {
            return;
        };
        let Some(span) = run.spans.get(index) else {
            return;
        };
        let Some(session) = chat.frame.levels.session.id.clone() else {
            return;
        };
        let events = run.spans.clone();
        let event = span.event;
        let run_id = run.id.clone();
        state.detail = Some(Detail { index, body: None });
        cx.notify();
        let job = self
            .workers
            .rt
            .spawn(async move { timeline::detail(&session, &run_id, event).await });
        Self::on_result(job, cx, move |s, result, _| {
            let Some(chat) = s.chats.get_mut(&id) else {
                return;
            };
            let state = &mut chat.trace;
            if let Some(run) = state.runs.get(state.selected)
                && Arc::ptr_eq(&events, &run.spans)
                && let Some(detail) = &mut state.detail
                && detail.index == index
            {
                detail.body = Some(result.unwrap_or_default());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Key, Kind, Row, Run, TracePanel};
    use crate::model::timeline::Span;

    #[test]
    fn grouped_rows_filter_errors_and_rank_calls_without_turn_totals() {
        let run = Run {
            at: 0,
            id: "run".into(),
            damaged: 0,
            stats: Default::default(),
            total: Default::default(),
            models: Default::default(),
            tasks: Arc::new(vec![Default::default()]),
            spans: Arc::new(
                [
                    (Kind::Turn, 100, None),
                    (Kind::Step(1), 15, None),
                    (Kind::Tool("read".into()), 50, Some(Key::Failed)),
                    (Kind::Tool("write".into()), 0, Some(Key::TraceRejected)),
                    (Kind::Tool("stop".into()), 5, Some(Key::Stopped)),
                ]
                .into_iter()
                .enumerate()
                .map(|(event, (kind, duration_ms, status))| Span {
                    event,
                    kind,
                    duration_ms,
                    status,
                    task: 0,
                    start_ms: 0,
                })
                .collect(),
            ),
        };
        let mut state = TracePanel::from_runs(vec![run]);
        assert_eq!(state.rows.len(), 5);
        state.toggle(0);
        assert!(matches!(
            state.rows.as_slice(),
            [Row::Turn {
                collapsed: true,
                end: 100,
                index: Some(0),
                ..
            }]
        ));
        state.select(0);
        state.failures = true;
        state.rebuild();
        assert!(matches!(
            state.rows.as_slice(),
            [
                Row::Turn {
                    index: Some(0),
                    end: 100,
                    ..
                },
                Row::Event(2),
                Row::Event(3)
            ]
        ));
        state.slow = true;
        state.failures = false;
        state.rebuild();
        assert!(matches!(
            state.rows.as_slice(),
            [Row::Event(2), Row::Event(1), Row::Event(4), Row::Event(3)]
        ));
    }
}
