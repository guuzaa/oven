use crate::desktop::{Desktop, Key, LocalSessionId, Panel, Tool};
use crate::i18n::{Caption, error::describe};
use crate::model::timeline::{self, Details, Kind, Run, Turn};
use gpui::{Context, Pixels, ScrollHandle, ScrollStrategy, UniformListScrollHandle};
use oven_client::TurnEnd;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(in crate::desktop) enum Row {
    Turn {
        task: usize,
        index: Option<usize>,
        start: u64,
        end: u64,
        collapsed: bool,
        expandable: bool,
        tools: usize,
        failed: bool,
    },
    Child {
        index: usize,
        depth: usize,
        collapsed: bool,
        expandable: bool,
    },
    Event(usize, usize),
}

impl Row {
    pub fn index(self) -> Option<usize> {
        match self {
            Self::Turn { index, .. } => index,
            Self::Event(i, _) | Self::Child { index: i, .. } => Some(i),
        }
    }
}

pub(in crate::desktop) struct Detail {
    pub index: usize,
    pub body: Option<Option<Details>>,
    pub tab: Key,
}

#[derive(Default)]
pub(in crate::desktop) struct TracePanel {
    pub loading: bool,
    pub error: Option<Caption>,
    pub runs: Vec<Run>,
    pub selected: usize,
    pub picker: Option<ScrollHandle>,
    pub usage: bool,
    pub failures: bool,
    pub slow: bool,
    pub rows: Arc<Vec<Row>>,
    pub detail: Option<Detail>,
    pub height: Option<Pixels>,
    pub drag: Option<(Pixels, Pixels)>,
    pub scroll: UniformListScrollHandle,
    collapsed: HashMap<usize, bool>,
    folded: HashSet<Turn>,
    pub by_model: bool,
    loaded: bool,
    end: Option<TurnEnd>,
    live: Option<Instant>,
    ticking: bool,
}

impl TracePanel {
    #[cfg(test)]
    pub(in crate::desktop) fn from_runs(runs: Vec<Run>) -> Self {
        let mut panel = Self {
            loaded: true,
            ..Default::default()
        };
        panel.replace(runs);
        panel
    }

    pub fn select(&mut self, index: usize) {
        self.selected = index;
        self.picker = None;
        self.collapsed.clear();
        self.folded.clear();
        self.detail = None;
        self.scroll = UniformListScrollHandle::new();
        self.rebuild();
        if !self.slow {
            self.scroll.scroll_to_bottom();
        }
    }

    pub fn toggle(&mut self, task: usize) {
        let default = task + 1 < self.runs[self.selected].tasks.len() && !self.failures;
        let collapsed = self.collapsed.entry(task).or_insert(default);
        *collapsed = !*collapsed;
        self.rebuild();
    }

    pub fn toggle_child(&mut self, index: usize) {
        let key = self.runs[self.selected].spans[index].turn;
        if !self.folded.remove(&key) {
            self.folded.insert(key);
        }
        self.rebuild();
    }

    // While the writer catches up, keep the live row visible. A saved event
    // can contain more detail than its temporary in-memory representation.
    fn merge_history(&mut self, mut runs: Vec<Run>, finished: bool) -> Option<Detail> {
        let selected_live = self
            .runs
            .get(self.selected)
            .is_some_and(|r| r.id.is_empty());
        if finished {
            self.live = None;
        } else if self.live.is_some()
            && let Some(live) = self.runs.pop()
        {
            runs.push(live);
            if selected_live {
                self.selected = runs.len() - 1;
                self.runs = runs;
                return None;
            }
        }
        self.replace(runs);
        if selected_live {
            self.detail.take()
        } else {
            None
        }
    }

    fn replace(&mut self, runs: Vec<Run>) {
        let current = self.runs.get(self.selected);
        let follow =
            self.scroll.is_scrolled_to_end() != Some(false) && !self.slow && self.detail.is_none();
        let settling = current.is_some_and(|r| r.id.is_empty());
        let next = current.and_then(|old| {
            if settling {
                let root = old.spans.iter().find(|s| matches!(s.kind, Kind::Turn))?;
                runs.iter().rposition(|run| {
                    run.at <= old.at
                        && run
                            .spans
                            .iter()
                            .any(|s| s.turn == root.turn && matches!(s.kind, Kind::Turn))
                })
            } else {
                runs.iter().position(|new| new.id == old.id)
            }
        });
        let Some(next) = next else {
            self.runs = runs;
            self.select(self.runs.len().saturating_sub(1));
            return;
        };
        if settling {
            let last = runs[next].tasks.len().saturating_sub(1);
            let folded = self.collapsed.remove(&0);
            self.collapsed.clear();
            if let Some(value) = folded {
                self.collapsed.insert(last, value);
            }
        }
        if let Some(detail) = &mut self.detail {
            let old = &self.runs[self.selected].spans[detail.index];
            if let Some(i) = runs[next].spans.iter().position(|s| {
                s.turn == old.turn && s.kind == old.kind && (settling || s.origin == old.origin)
            }) {
                detail.index = i;
            } else {
                self.detail = None;
            }
        }
        self.runs = runs;
        self.selected = next;
        self.rebuild();
        if follow {
            self.scroll.scroll_to_bottom();
        } else if settling
            && let Some(detail) = &self.detail
            && let Some(i) = self
                .rows
                .iter()
                .position(|r| r.index() == Some(detail.index))
        {
            self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
    }

    fn update_live(&mut self, live: &timeline::Live) {
        if self.live == live.updated {
            return;
        }
        let had_live = self.runs.last().is_some_and(|r| r.id.is_empty());
        let follow = self.selected + 1 >= self.runs.len()
            && self.detail.is_none()
            && self.scroll.is_scrolled_to_end() != Some(false);
        let previous = had_live.then(|| self.runs.pop().unwrap());
        let reading_history = had_live && self.selected < self.runs.len();
        self.live = live.updated;
        if self.live.is_some() {
            let new = live.project();
            if self.selected == self.runs.len()
                && let Some(old) = &previous
                && let Some(detail) = &mut self.detail
            {
                let span = &old.spans[detail.index];
                if let Some(i) = new
                    .spans
                    .iter()
                    .position(|s| s.turn == span.turn && s.origin == span.origin)
                {
                    detail.index = i;
                    detail.body = Some(timeline::describe(&live.events, new.spans[i].event));
                } else {
                    self.detail = None;
                }
            }
            self.runs.push(new);
        }
        if self.runs.len() < 2 {
            self.picker = None;
        }
        if reading_history {
            return;
        }
        if !had_live && follow || self.selected >= self.runs.len() {
            self.select(self.runs.len().saturating_sub(1));
        } else {
            self.rebuild();
            if follow && !self.slow {
                self.scroll.scroll_to_bottom();
            }
        }
    }

    pub fn extra_ms(&self) -> u64 {
        if self
            .runs
            .get(self.selected)
            .is_some_and(|run| run.id.is_empty())
        {
            return self.live.map_or(0, |t| t.elapsed().as_millis() as u64);
        }
        0
    }

    pub fn rebuild(&mut self) {
        let Some(run) = self.runs.get(self.selected) else {
            self.rows = Arc::default();
            self.detail = None;
            return;
        };
        let mut groups = vec![(None, Vec::new(), 0, false); run.tasks.len()];
        let mut rows = Vec::new();
        for (i, s) in run.spans.iter().enumerate() {
            let group = &mut groups[s.task];
            let failed = matches!(s.status, Some(Key::Failed | Key::TraceRejected));
            group.2 += usize::from(matches!(s.kind, Kind::Tool(..)));
            group.3 |= failed;
            if !self.slow && matches!(s.kind, Kind::Turn) {
                group.0 = Some(i);
            } else if self.failures && !failed {
                continue;
            } else if !self.slow {
                group.1.push(i);
            } else if self.failures || !matches!(s.kind, Kind::Turn | Kind::ChildTurn) {
                rows.push(Row::Event(i, 0));
            }
        }
        if self.slow {
            let extra = self.extra_ms();
            rows.sort_by_key(|r| {
                let s = &run.spans[r.index().unwrap()];
                std::cmp::Reverse(s.elapsed(extra))
            });
        } else {
            for (task, (index, indices, tools, failed)) in groups.into_iter().enumerate() {
                let turn = index.map(|i| &run.spans[i]);
                if indices.is_empty() && (turn.is_none() || self.failures && !failed) {
                    continue;
                }
                let start = turn.unwrap_or_else(|| &run.spans[indices[0]]).start_ms;
                let end_ms = |s: &timeline::Span| s.start_ms.saturating_add(s.duration_ms);
                let end = turn.map(end_ms).unwrap_or_else(|| {
                    indices
                        .iter()
                        .map(|&i| end_ms(&run.spans[i]))
                        .max()
                        .unwrap_or(start)
                });
                let collapsed = self
                    .collapsed
                    .get(&task)
                    .copied()
                    .unwrap_or(!self.failures && task + 1 < run.tasks.len());
                rows.push(Row::Turn {
                    task,
                    index,
                    start,
                    end,
                    collapsed,
                    expandable: !indices.is_empty(),
                    tools,
                    failed,
                });
                if !collapsed {
                    self.children(run, indices, &mut rows);
                }
            }
        }
        if self
            .detail
            .as_ref()
            .is_some_and(|d| !rows.iter().any(|row| row.index() == Some(d.index)))
        {
            self.detail = None;
        }
        self.rows = Arc::new(rows);
    }

    fn children(&self, run: &Run, indices: Vec<usize>, rows: &mut Vec<Row>) {
        let children: HashSet<_> = indices
            .iter()
            .filter_map(|&i| {
                let s = &run.spans[i];
                matches!(s.kind, Kind::ChildTurn).then_some(s.turn)
            })
            .collect();
        let mut by_parent = HashMap::<_, Vec<_>>::new();
        let mut stack = vec![];
        for i in indices {
            let s = &run.spans[i];
            let parent = if matches!(s.kind, Kind::ChildTurn) {
                s.parent
            } else {
                Some(s.turn)
            };
            if let Some(key) = parent.filter(|k| children.contains(k)) {
                by_parent.entry(key).or_default().push(i);
            } else {
                stack.push((i, 0));
            }
        }
        stack.reverse();
        while let Some((index, depth)) = stack.pop() {
            let s = &run.spans[index];
            if matches!(s.kind, Kind::ChildTurn) {
                let items = by_parent.remove(&s.turn).unwrap_or_default();
                let collapsed = self.folded.contains(&s.turn);
                rows.push(Row::Child {
                    index,
                    depth,
                    collapsed,
                    expandable: !items.is_empty(),
                });
                if !collapsed {
                    stack.extend(items.into_iter().rev().map(|i| (i, depth + 1)));
                }
            } else {
                rows.push(Row::Event(index, depth));
            }
        }
    }
}

fn schedule_tick(id: LocalSessionId, cx: &mut Context<Desktop>) {
    cx.spawn(async move |view, cx| {
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
        let _ = view.update(cx, |s, cx| {
            let Some(session) = s.sessions.get_mut(&id) else {
                return;
            };
            session.trace.ticking = false;
            if session.trace.slow && session.trace.live.is_some() && !session.trace.usage {
                session.trace.rebuild();
            }
            if s.active == Some(id) {
                cx.notify();
            }
        });
    })
    .detach();
}

fn recorded(runs: &[Run], turn: Turn) -> bool {
    runs.iter().rev().any(|r| {
        r.spans
            .iter()
            .rev()
            .any(|s| s.turn == turn && matches!(s.kind, Kind::Turn))
    })
}

impl Desktop {
    pub(in crate::desktop) fn sync_trace(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let session = self.sessions.get_mut(&id).unwrap();
        if !(session.panel() == Panel::Trace
            || session.panel() == Panel::Session
                && session.dock.open
                && session.dock.active == Some(Tool::Trace))
        {
            return;
        }
        let state = &mut session.trace;
        let settling = state.live.is_some()
            && session.frame.trace.updated.is_none()
            && session.frame.levels.session.id.is_some()
            && (state.loading || state.end != session.frame.end);
        if !settling {
            state.update_live(&session.frame.trace);
        }
        if state.live.is_some()
            && !state.ticking
            && state
                .runs
                .get(state.selected)
                .is_some_and(|r| r.id.is_empty())
        {
            state.ticking = true;
            schedule_tick(id, cx);
        }
        if (!state.loaded || state.end != session.frame.end)
            && !state.loading
            && session.frame.levels.session.id.is_some()
        {
            self.load_trace(id, cx);
        }
    }

    pub(in crate::desktop) fn load_trace(
        &mut self,
        session_id: LocalSessionId,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(session_id) {
            return;
        }
        let session = self.sessions.get_mut(&session_id).unwrap();
        let Some(saved) = session.frame.levels.session.id.clone() else {
            return;
        };
        if session.trace.loading {
            return;
        }
        session.trace.loading = true;
        let end = session.frame.end;
        let settling = end.is_some() && session.trace.end != end;
        session.trace.end = end;
        let agent = session.frame.levels.agent_id;
        let root = session.root.clone();
        let expected = saved.clone();
        let pending = end.filter(|_| settling).map(|end| match end {
            TurnEnd::Completed(turn) | TurnEnd::Cancelled(turn) | TurnEnd::Failed(turn) => {
                (agent, turn)
            }
        });
        let job = self.workers.rt.spawn(async move {
            // The writer receives the same end event asynchronously.
            let mut runs = timeline::load(&root, &saved).await?;
            for delay in [80, 240, 600] {
                if pending.is_none_or(|turn| recorded(&runs, turn)) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(delay)).await;
                runs = timeline::load(&root, &saved).await?;
            }
            Ok::<_, oven_app::trace::TraceError>(runs)
        });
        Self::on_result(job, cx, move |s, result, cx| {
            let Some(session) = s.sessions.get_mut(&session_id) else {
                return;
            };
            if session.frame.levels.session.id.as_ref() != Some(&expected) {
                return;
            }
            let state = &mut session.trace;
            state.loading = false;
            state.loaded = true;
            let runs = match result {
                Ok(runs) => runs,
                Err(error) => {
                    state.error = Some(describe(Key::TraceFailed, error));
                    return;
                }
            };
            state.error = None;
            let finished = session.frame.trace.updated.is_none() && session.frame.end == end;
            if let Some(detail) = state.merge_history(runs, finished) {
                s.inspect_event(session_id, detail.index, detail.tab, cx);
            }
        });
    }
    pub(in crate::desktop) fn activate_trace_row(
        &mut self,
        id: LocalSessionId,
        row: Row,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(id) {
            return;
        }
        match row {
            Row::Turn {
                index: Some(index), ..
            } => self.inspect_event(id, index, Key::TraceOverview, cx),
            Row::Turn { task, .. } => {
                self.sessions.get_mut(&id).unwrap().trace.toggle(task);
                cx.notify();
            }
            Row::Event(index, _) | Row::Child { index, .. } => {
                self.inspect_event(id, index, Key::TraceOverview, cx)
            }
        }
    }

    fn inspect_event(
        &mut self,
        id: LocalSessionId,
        index: usize,
        tab: Key,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        let state = &mut session.trace;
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
        state.detail = Some(Detail {
            index,
            body: None,
            tab,
        });
        cx.notify();
        if run.id.is_empty() {
            state.detail.as_mut().unwrap().body =
                Some(timeline::describe(&session.frame.trace.events, span.event));
            return;
        }
        let Some(saved) = session.frame.levels.session.id.clone() else {
            state.detail.as_mut().unwrap().body = Some(None);
            return;
        };
        let expected = run.id.clone();
        let event = span.event;
        let run_id = run.id.clone();

        let job = self
            .workers
            .rt
            .spawn(async move { timeline::detail(&saved, &run_id, event).await });
        Self::on_result(job, cx, move |s, result, _| {
            let Some(session) = s.sessions.get_mut(&id) else {
                return;
            };
            let state = &mut session.trace;
            if let Some(run) = state.runs.get(state.selected)
                && run.id == expected
                && let Some(detail) = &mut state.detail
                && run.spans[detail.index].event == event
            {
                let data = result.unwrap_or_default();
                if detail.tab == Key::TraceInput && data.as_ref().is_none_or(|d| d.input.is_empty())
                    || detail.tab == Key::TraceOutput
                        && data.as_ref().is_none_or(|d| d.output.is_empty())
                {
                    detail.tab = Key::TraceOverview;
                }
                detail.body = Some(data);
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
                    (
                        Kind::Tool("read".into(), oven_app::ToolCallId::next()),
                        50,
                        Some(Key::Failed),
                    ),
                    (
                        Kind::Tool("write".into(), oven_app::ToolCallId::next()),
                        0,
                        Some(Key::TraceRejected),
                    ),
                    (
                        Kind::Tool("stop".into(), oven_app::ToolCallId::next()),
                        5,
                        Some(Key::Stopped),
                    ),
                ]
                .into_iter()
                .enumerate()
                .map(|(event, (kind, duration_ms, status))| Span {
                    turn: (oven_app::AgentId(1), oven_app::TurnId(1)),
                    parent: None,
                    summary: String::new(),
                    origin: 0,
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
                Row::Event(2, 0),
                Row::Event(3, 0)
            ]
        ));
        state.slow = true;
        state.failures = false;
        state.rebuild();
        assert!(matches!(
            state.rows.as_slice(),
            [
                Row::Event(2, 0),
                Row::Event(1, 0),
                Row::Event(4, 0),
                Row::Event(3, 0)
            ]
        ));
    }

    #[test]
    fn live_children_fold_independently_and_selection_survives_history_refresh() {
        use crate::model::timeline::Live;
        use oven_app::{
            AgentEvent, AgentEventEnvelope, AgentId, ToolCallId, ToolEvent, ToolView, TurnEvent,
            TurnId,
        };
        let root = AgentId::next();
        let child = AgentId::next();
        let turn_id = TurnId::next();
        let call_id = ToolCallId::next();
        let mut live = Live::default();
        let context = |parent| {
            AgentEvent::Turn(TurnEvent::Context {
                model: "test".into(),
                session_id: None,
                parent,
            })
        };
        for (i, (agent_id, event)) in [
            (root, context(None)),
            (root, AgentEvent::Turn(TurnEvent::Started)),
            (
                root,
                AgentEvent::Tool(ToolEvent::Started {
                    call_id,
                    name: "task".into(),
                    view: ToolView::named("Agent review"),
                }),
            ),
            (child, context(Some((root, call_id)))),
            (child, AgentEvent::Turn(TurnEvent::Started)),
            (
                child,
                AgentEvent::Turn(TurnEvent::StepStarted {
                    index: 1,
                    model: None,
                }),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            live.push(
                &AgentEventEnvelope {
                    agent_id,
                    event,
                    turn_id,
                    at: i as u64,
                    elapsed_ms: i as u64,
                },
                root,
            );
        }
        let mut state = TracePanel::default();
        state.update_live(&live);
        assert!(matches!(
            state.rows.as_slice(),
            [
                Row::Turn { .. },
                Row::Event(1, 0),
                Row::Child { index: 2, .. },
                Row::Event(3, 1)
            ]
        ));
        state.toggle_child(2);
        assert_eq!(state.rows.len(), 3);
        state.detail = Some(super::Detail {
            index: 1,
            body: None,
            tab: Key::TraceInput,
        });
        let saved = || {
            let mut run = live.project();
            run.id = "saved".into();
            run
        };
        let event = state.merge_history(vec![saved()], true).unwrap();
        assert_eq!((event.index, event.tab), (1, Key::TraceInput));
        state.detail = Some(event);
        state.usage = true;
        state.by_model = true;
        let mut newer = saved();
        newer.id = "another".into();
        state.replace(vec![saved(), newer]);
        assert_eq!(state.selected, 0);
        assert!(state.usage && state.by_model);
        assert_eq!(state.detail.as_ref().unwrap().index, 1);
        assert!(matches!(
            state.rows[2],
            Row::Child {
                collapsed: true,
                ..
            }
        ));
        state.toggle_child(2);
        assert_eq!(state.rows.len(), 4);
    }
}
