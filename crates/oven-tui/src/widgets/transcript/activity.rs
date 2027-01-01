use oven_app::ToolView;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use super::collapsible::{Collapsible, Section};
use super::kinds::{LineKind, Row};
use super::tools::{TITLE_SEPARATOR, ToolBurst};
use super::wrap::RESULT_LABEL;

/// Sections live in the row, so toggles and pins survive incoming events.
/// Only the first thought changes shape when a tool joins the timeline.
#[derive(Default)]
pub(super) struct Activity {
    burst: ToolBurst,
    intent: Option<Arc<String>>,
    calls: usize,
    /// Section indices are stable until this activity is sealed.
    pub(super) pinned: BTreeSet<usize>,
    pending: HashSet<String>,
    standalone_titles: Vec<String>,
    burst_slot: Option<usize>,
    thought: Option<usize>,
    thinking_live: bool,
}

fn body(row: &mut Row) -> &mut Collapsible {
    row.collapsible.as_mut().expect("activity body")
}

fn sections(row: &mut Row) -> &mut Vec<Section> {
    body(row).sections_mut()
}

impl Activity {
    pub(super) fn thinking_live(&self) -> bool {
        self.thinking_live
    }

    pub(super) fn tools_running(&self) -> bool {
        self.burst.is_running() || !self.pending.is_empty()
    }

    pub(super) fn is_flat_thinking(&self) -> bool {
        self.thought.is_some() && self.burst_slot.is_none() && self.standalone_titles.is_empty()
    }

    pub(super) fn live_thinking_index(&self) -> Option<usize> {
        self.thought
            .filter(|_| self.thinking_live && !self.is_flat_thinking())
    }

    pub(super) fn push_thinking(&mut self, row: &mut Row, title: &str, text: &str, live: bool) {
        let index = sections(row).len();
        if index == 0 {
            self.thought = Some(0);
            row.text = title.into();
            sections(row).push(Section::Text(text.into()));
        } else if self.is_flat_thinking() {
            row.text = title.into();
            body(row).append(text);
        } else if self.thought == Some(index - 1) {
            body(row).append_item_text(index - 1, title, text);
        } else {
            self.thought = Some(index);
            sections(row).push(Section::Item {
                kind: LineKind::Thinking,
                title: title.into(),
                detail: Collapsible::new(text),
            });
        }
        self.thinking_live |= live;
    }

    pub(super) fn retire_thinking(&mut self, row: &mut Row, title: &str) -> bool {
        if !std::mem::take(&mut self.thinking_live) {
            return false;
        }
        if self.is_flat_thinking() {
            row.text = title.into();
        } else if let Some(idx) = self.thought
            && let Section::Item {
                title: current,
                detail,
                ..
            } = &mut sections(row)[idx]
        {
            *current = title.into();
            detail.collapse();
        }
        true
    }

    fn before_call(&mut self, row: &mut Row) {
        if self.is_flat_thinking() {
            let Some(Section::Text(text)) = sections(row).pop() else {
                unreachable!()
            };
            let title = std::mem::take(&mut row.text);
            sections(row).push(Section::Item {
                kind: LineKind::Thinking,
                title,
                detail: Collapsible::collapsed(text),
            });
        } else if let Some(idx) = self.thought
            && let Section::Item { detail, .. } = &mut sections(row)[idx]
        {
            detail.collapse();
        }
        self.thought = None;
    }

    fn title(&self) -> String {
        if let Some(intent) = &self.intent {
            let mut text = intent.to_string();
            if self.calls > 1 {
                text.push_str(&format!("  +{}", self.calls - 1));
            }
            if self.burst.failed > 0 {
                text.push_str(&format!(" · {} failed", self.burst.failed));
            }
            return text;
        }
        let burst = self.burst.title();
        if self.standalone_titles.is_empty() {
            return burst;
        }
        let mut parts: Vec<_> = self.standalone_titles.iter().map(String::as_str).collect();
        if let Some(slot) = self.burst_slot {
            parts.insert(slot, &burst);
        }
        parts.join(TITLE_SEPARATOR)
    }

    pub(super) fn start_call(&mut self, row: &mut Row, call_id: String, view: &ToolView) {
        self.before_call(row);
        self.calls += 1;
        if let Some(title) = &view.activity_title {
            self.intent = Some(title.clone());
        }
        if view.collapse {
            self.burst_slot.get_or_insert(self.standalone_titles.len());
            self.burst.start_call(body(row), call_id, view);
        } else {
            self.pending.insert(call_id);
            let title = match &view.activity_title {
                Some(intent) => format!("{intent} · {}", view.summary),
                None => view.summary.clone(),
            };
            self.standalone_titles.push(title.clone());
            sections(row).push(Section::Item {
                kind: if view.detail.is_some() {
                    LineKind::Diff
                } else {
                    LineKind::Tool
                },
                title,
                detail: Collapsible::collapsed(view.detail.as_deref().unwrap_or_default()),
            });
        }
        row.text = self.title();
    }

    /// None means this result belongs to another tool. A folded diff can
    /// receive its landed text without invalidating any visible lines.
    pub(super) fn finish_call(
        &mut self,
        row: &mut Row,
        call_id: &str,
        detail: Option<&str>,
        failed: bool,
        error: Option<&str>,
    ) -> Option<bool> {
        let redraw = self
            .burst
            .finish(body(row), call_id, detail, failed, error)?;
        if failed {
            row.text = self.title();
        }
        Some(redraw)
    }

    pub(super) fn finish_standalone(
        &mut self,
        row: &mut Row,
        call_id: &str,
        ok: bool,
        output: Option<String>,
    ) -> bool {
        if !self.pending.remove(call_id) {
            return false;
        }
        if !ok && self.intent.is_some() {
            self.burst.failed += 1;
            row.text = self.title();
        }
        let Some(output) = output else { return !ok };
        sections(row).push(Section::Item {
            kind: LineKind::ToolResult(ok),
            title: RESULT_LABEL.into(),
            detail: Collapsible::new(output),
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_row() -> Row {
        Row {
            kind: LineKind::Activity,
            text: String::new(),
            collapsible: Some(Collapsible::from_sections(Vec::new())),
            headers: Vec::new(),
            prompt_scroll: 0,
            prompt_body: 0,
        }
    }

    #[test]
    fn later_edits_add_to_the_same_total() {
        let mut row = empty_row();
        let mut activity = Activity::default();
        activity.push_thinking(&mut row, "Thought for 1s", "look", false);
        activity.start_call(
            &mut row,
            "1".into(),
            &ToolView {
                detail: Some("- old\n+ new".into()),
                ..ToolView::named("Edited src/a.rs")
            },
        );
        activity.push_thinking(&mut row, "Thought for 1s", "again", false);
        activity.start_call(
            &mut row,
            "2".into(),
            &ToolView {
                detail: Some("- x\n+ y".into()),
                ..ToolView::named("Edited src/b.rs")
            },
        );

        assert_eq!(row.text, "Edited 2 files");
    }

    #[test]
    fn a_thought_between_calls_stays_out_of_the_title() {
        let mut row = empty_row();
        let mut activity = Activity::default();
        activity.start_call(&mut row, "1".into(), &ToolView::named("Ran ls"));
        activity.push_thinking(&mut row, "Thought for 1.5s", "hmm", false);
        activity.start_call(&mut row, "2".into(), &ToolView::named("Ran pwd"));

        let title = &row.text;
        assert_eq!(title, "Ran 2 commands");
        assert_eq!(sections(&mut row).len(), 3);
    }
}
