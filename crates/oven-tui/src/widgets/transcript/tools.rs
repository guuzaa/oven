use oven_app::ToolView;
use std::collections::HashMap;

use super::collapsible::{Collapsible, Section};
use super::kinds::LineKind;

pub(super) const TITLE_SEPARATOR: &str = ", ";
const FAILED_LABEL: &str = "failed";
const SINGLE_CALL: usize = 1;

#[derive(PartialEq, Eq)]
enum ToolKind {
    Searched,
    Read,
    Ran,
    Edited,
    Wrote,
    Asked,
    Fetched,
    Other(String),
}

impl From<&str> for ToolKind {
    fn from(value: &str) -> Self {
        match value {
            "Searched" | "Found" => Self::Searched,
            "Read" => Self::Read,
            "Ran" => Self::Ran,
            "Edited" => Self::Edited,
            "Wrote" => Self::Wrote,
            "Asked" => Self::Asked,
            "Fetched" => Self::Fetched,
            _ => Self::Other(value.to_string()),
        }
    }
}

impl ToolKind {
    fn phrase(&self, count: usize) -> String {
        let (verb, noun) = match self {
            Self::Searched => ("Searched", "pattern"),
            Self::Read => ("Read", "file"),
            Self::Ran => ("Ran", "command"),
            Self::Edited => ("Edited", "file"),
            Self::Wrote => ("Wrote", "file"),
            Self::Asked => ("Asked", "question"),
            Self::Fetched => ("Fetched", "page"),
            Self::Other(action) if count == SINGLE_CALL => return action.clone(),
            Self::Other(action) => return format!("{action} ×{count}"),
        };
        let suffix = if count == SINGLE_CALL { "" } else { "s" };
        format!("{verb} {count} {noun}{suffix}")
    }
}

struct ToolGroup {
    kind: ToolKind,
    count: usize,
}

#[derive(Default)]
pub(super) struct ToolBurst {
    /// Indices point directly into the row, including intervening thoughts.
    pending: HashMap<String, (usize, bool)>,
    groups: Vec<ToolGroup>,
    pub(super) failed: usize,
}

impl ToolBurst {
    #[cfg(test)]
    fn start(
        &mut self,
        body: &mut Collapsible,
        call_id: String,
        summary: &str,
        detail: Option<&str>,
    ) {
        let mut view = ToolView::named(summary);
        view.detail = detail.map(str::to_owned);
        self.start_call(body, call_id, &view)
    }

    pub(super) fn start_call(&mut self, body: &mut Collapsible, call_id: String, view: &ToolView) {
        let intent = view.activity_title();
        let mut label = normalize(&view.summary);
        if let Some(title) = intent {
            label = format!("{title} · {label}");
        } else {
            let kind = action_of(&label).into();
            if let Some(group) = self.groups.iter_mut().find(|group| group.kind == kind) {
                group.count += 1;
            } else {
                self.groups.push(ToolGroup {
                    kind,
                    count: SINGLE_CALL,
                });
            }
        }
        self.pending
            .insert(call_id, (body.sections().len(), intent.is_none()));
        body.sections_mut().push(match view.detail.as_deref() {
            Some(text) => Section::Item {
                kind: LineKind::Diff,
                title: label,
                detail: Collapsible::collapsed(text),
            },
            None => Section::Text(label),
        });
    }

    /// Returns whether layout changed, or None for a call outside this burst.
    pub(super) fn finish(
        &mut self,
        body: &mut Collapsible,
        call_id: &str,
        landed: Option<&str>,
        failed: bool,
        error: Option<&str>,
    ) -> Option<bool> {
        let (idx, grouped) = self.pending.remove(call_id)?;
        let section = &mut body.sections_mut()[idx];
        if failed {
            self.failed += 1;
            if grouped {
                let label = match section {
                    Section::Text(label) | Section::Item { title: label, .. } => label,
                };
                self.drop_action(action_of(label).into());
            }
        }
        let mut redraw = failed;
        if let Some(text) = landed.filter(|s| !s.is_empty()) {
            match section {
                Section::Item { detail, .. } => {
                    redraw |= detail.is_expanded();
                    *detail = Collapsible::new(text).with_open_state(detail.open_state());
                }
                Section::Text(label) => {
                    // A plain call can acquire its first detail on completion.
                    *section = Section::Item {
                        kind: LineKind::Diff,
                        title: std::mem::take(label),
                        detail: Collapsible::new(text),
                    };
                    redraw = true;
                }
            }
        }
        if failed && let Some(message) = error.filter(|s| !s.is_empty()) {
            match section {
                Section::Text(label) => {
                    label.push('\n');
                    label.push_str(message);
                }
                Section::Item { detail, .. } => {
                    detail.append("\n");
                    detail.append(message);
                }
            }
        }
        Some(redraw)
    }

    /// Takes one call out of the title's action counts: a call that failed is
    /// a failure, not a tool action, so the title counts the failure and
    /// leaves out the name of the tool that did not do what it was asked.
    fn drop_action(&mut self, kind: ToolKind) {
        let Some(pos) = self.groups.iter().position(|group| group.kind == kind) else {
            return;
        };
        self.groups[pos].count -= 1;
        if self.groups[pos].count == 0 {
            self.groups.remove(pos);
        }
    }

    pub(super) fn title(&self) -> String {
        let mut parts: Vec<String> = self
            .groups
            .iter()
            .map(|group| group.kind.phrase(group.count))
            .collect();
        if self.failed > 0 {
            parts.push(format!("{} {FAILED_LABEL}", self.failed));
        }
        parts.join(TITLE_SEPARATOR)
    }

    /// Whether any call of the burst has yet to report a result.
    pub(super) fn is_running(&self) -> bool {
        !self.pending.is_empty()
    }
}

fn normalize(summary: &str) -> String {
    summary.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn action_of(label: &str) -> &str {
    match label {
        "Run script" => label,
        _ => label.split_once(' ').map_or(label, |(action, _)| action),
    }
}

#[cfg(test)]
mod tests {
    use super::{Collapsible, Section, ToolBurst};

    fn titles(sections: &[Section]) -> Vec<String> {
        sections
            .iter()
            .map(|section| match section {
                Section::Text(text) => format!("text:{text}"),
                Section::Item { title, .. } => format!("item:{title}"),
            })
            .collect()
    }

    fn started(summary: &str, detail: Option<&str>) -> (ToolBurst, Collapsible) {
        let mut burst = ToolBurst::default();
        let mut body = Collapsible::from_sections(vec![]);
        burst.start(&mut body, "1".into(), summary, detail);
        (burst, body)
    }

    fn edited() -> (ToolBurst, Collapsible) {
        started("Edited src/main.rs", Some("- old\n+ new"))
    }

    #[track_caller]
    fn fail(burst: &mut ToolBurst, body: &mut Collapsible, id: &str, error: &str) {
        assert!(burst.finish(body, id, None, true, Some(error)).is_some());
    }

    #[test]
    fn groups_calls_by_kind_with_call_details_as_body() {
        let (mut burst, mut body) = started("Searched todo in src", None);
        burst.start(&mut body, "2".into(), "Searched\n config in src", None);
        burst.start(&mut body, "3".into(), "Found **/*.rs in src", None);
        burst.start(&mut body, "4".into(), "Read src/main.rs", None);
        assert!(burst.finish(&mut body, "2", None, true, None).is_some());

        assert_eq!(burst.title(), "Searched 2 patterns, Read 1 file, 1 failed");
        assert_eq!(
            body.body(),
            "Searched todo in src\nSearched config in src\nFound **/*.rs in src\nRead src/main.rs"
        );
    }

    #[test]
    fn unknown_tool_carries_its_count_only_when_repeated() {
        let (mut burst, mut body) = started("web_search", None);
        assert_eq!(burst.title(), "web_search");
        burst.start(&mut body, "2".into(), "web_search", None);
        assert_eq!(burst.title(), "web_search ×2");
    }

    #[test]
    fn finish_ignores_calls_outside_the_burst() {
        let mut burst = ToolBurst::default();
        let mut body = Collapsible::from_sections(vec![]);
        assert!(
            burst
                .finish(&mut body, "missing", None, true, None)
                .is_none()
        );
        assert_eq!(burst.title(), "");
    }

    #[test]
    fn file_edits_read_as_edited_files() {
        let (mut burst, mut body) = edited();
        burst.start(&mut body, "2".into(), "Wrote out.txt", Some("+ hi"));
        assert!(burst.finish(&mut body, "1", None, false, None).is_some());
        assert_eq!(burst.title(), "Edited 1 file, Wrote 1 file");
        assert_eq!(
            titles(body.sections()),
            ["item:Edited src/main.rs", "item:Wrote out.txt"]
        );
        assert_eq!(body.body(), "");
    }

    #[test]
    fn a_diff_waits_folded() {
        let (_burst, body) = edited();

        let [Section::Item { detail, .. }] = body.sections() else {
            panic!("expected one item with a detail");
        };
        assert!(!detail.is_expanded(), "the reader opens the diff");
    }

    #[test]
    fn a_landed_detail_replaces_what_the_call_ran_with() {
        let (mut burst, mut body) = started("Asked which database?", None);
        assert!(
            burst
                .finish(&mut body, "1", Some("postgres"), false, None)
                .is_some()
        );

        let [Section::Item { title, detail, .. }] = body.sections() else {
            panic!("expected one item with a detail");
        };
        assert_eq!(title, "Asked which database?");
        assert_eq!(detail.body(), "postgres");
    }

    #[test]
    fn fetches_are_counted_in_the_burst_title() {
        let (mut burst, mut body) = started("Fetched https://example.com", None);
        assert_eq!(burst.title(), "Fetched 1 page");
        burst.start(
            &mut body,
            "2".into(),
            "Fetched https://example.com/docs",
            None,
        );
        assert_eq!(burst.title(), "Fetched 2 pages");
    }

    #[test]
    fn questions_are_counted_in_the_burst_title() {
        let (mut burst, mut body) = started("Asked which database?", None);
        assert_eq!(burst.title(), "Asked 1 question");
        burst.start(&mut body, "2".into(), "Asked sqlite or postgres?", None);
        assert_eq!(burst.title(), "Asked 2 questions");
    }

    #[test]
    fn a_failed_plain_call_keeps_its_error_in_the_body() {
        let (mut burst, mut body) = started("write", None);
        fail(&mut burst, &mut body, "1", "unknown tool: write");

        assert_eq!(burst.title(), "1 failed");
        assert_eq!(titles(body.sections()), ["text:write\nunknown tool: write"]);
    }

    #[test]
    fn a_failed_call_names_no_tool_in_the_title() {
        let (mut burst, mut body) = started("Ran ls", None);
        fail(&mut burst, &mut body, "1", "no such file");

        assert_eq!(burst.title(), "1 failed");
    }

    #[test]
    fn a_failed_call_leaves_the_title_with_the_failure_alone() {
        let (mut burst, mut body) = edited();
        burst.start(&mut body, "2".into(), "edit", None);
        fail(&mut burst, &mut body, "2", "unknown tool: edit");
        burst.start(&mut body, "3".into(), "edit", None);
        fail(&mut burst, &mut body, "3", "unknown tool: edit");

        assert_eq!(burst.title(), "Edited 1 file, 2 failed");
    }

    #[test]
    fn a_failed_call_shares_no_count_with_the_call_it_mimics() {
        let (mut burst, mut body) = edited();
        burst.start(&mut body, "2".into(), "Edited", None);
        fail(&mut burst, &mut body, "2", "unknown tool: Edited");

        assert_eq!(burst.title(), "Edited 1 file, 1 failed");
    }

    #[test]
    fn failed_diff_keeps_its_error_inside_the_item() {
        let (mut burst, mut body) = edited();
        fail(&mut burst, &mut body, "1", "old_string not found");

        assert_eq!(burst.title(), "1 failed");
        let [Section::Item { detail, .. }] = body.sections() else {
            panic!("expected one diff item");
        };
        assert_eq!(detail.body(), "- old\n+ new\nold_string not found");
    }

    #[test]
    fn plain_calls_stay_body_lines_between_diff_items() {
        let (mut burst, mut body) = started("Ran cargo test", None);
        burst.start(&mut body, "2".into(), "Edited src/main.rs", Some("- old"));
        assert_eq!(
            titles(body.sections()),
            ["text:Ran cargo test", "item:Edited src/main.rs"]
        );
    }
}
