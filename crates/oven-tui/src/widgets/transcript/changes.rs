//! File changes belong to a turn, even when prose splits its tool bursts.
//! Bodies stay in the row. Positions are stable because edits only append.
use oven_app::ToolView;
use std::collections::HashMap;
use std::sync::Arc;

use super::collapsible::{Collapsible, Section};
use super::kinds::{LineKind, Row};

#[derive(Default)]
struct Totals {
    added: usize,
    removed: usize,
    edits: usize,
    failed: usize,
    pending: usize,
}

impl Totals {
    fn settle(&mut self, counts: Option<(usize, usize)>) {
        self.pending -= 1;
        if let Some((added, removed)) = counts {
            self.added += added;
            self.removed += removed;
            self.edits += 1;
        } else {
            self.failed += 1;
        }
    }

    fn summary(&self, mut title: String, files: usize) -> String {
        use std::fmt::Write;
        title.reserve(48);
        if self.edits > files {
            let _ = write!(title, " · {} edits", self.edits);
        }
        if self.edits > 0 {
            let _ = write!(title, "  +{} -{}", self.added, self.removed);
        }
        if self.pending > 0 {
            let _ = write!(title, " · {} pending", self.pending);
        }
        if self.failed > 0 {
            let _ = write!(title, " · {} failed", self.failed);
        }
        title
    }
}

struct FileChange {
    label: String,
    totals: Totals,
    first_title: String,
}

#[derive(Default)]
pub(super) struct ChangeSet {
    pub row: usize,
    paths: HashMap<String, usize>,
    files: Vec<FileChange>,
    pending: HashMap<String, (usize, usize)>,
    latest: Option<usize>,
    totals: Totals,
    successful_files: usize,
    intent: Option<Arc<String>>,
}

fn item(section: &mut Section) -> (&mut String, &mut Collapsible) {
    let Section::Item { title, detail, .. } = section else {
        unreachable!("change item")
    };
    (title, detail)
}

fn diff(title: String, detail: Collapsible) -> Section {
    Section::Item {
        kind: LineKind::Diff,
        title,
        detail,
    }
}

fn edit_title(pending: &str, text: &str, status: &str) -> String {
    let mut title = pending.trim_end_matches(" · pending").to_owned();
    if let Some((line, _)) = text
        .lines()
        .next()
        .and_then(|s| s.get(2..))
        .and_then(|s| s.split_once(':'))
        && !line.is_empty()
        && line.bytes().all(|b| b.is_ascii_digit())
    {
        title.push_str(&format!(" · L{line}"));
    }
    title.push_str(status);
    title
}

impl ChangeSet {
    pub fn new(row: usize) -> Self {
        Self {
            row,
            ..Self::default()
        }
    }

    /// Returns the first file whose visible preview disappeared.
    pub fn clear_preview(&mut self, row: &mut Row) -> Option<usize> {
        let index = self.latest.take()?;
        let detail = row.collapsible.as_mut().unwrap().item_mut(index).unwrap();
        let mut visible = detail.preview && !detail.is_expanded();
        detail.preview = false;
        let open = detail.is_expanded();
        if let Some(Section::Item { detail, .. }) = detail.sections_mut().last_mut() {
            visible |= open && detail.preview && !detail.is_expanded();
            detail.preview = false;
        }
        visible.then_some(index)
    }

    pub fn start(
        &mut self,
        row: &mut Row,
        id: &str,
        path: &str,
        view: &ToolView,
        patch: &str,
    ) -> usize {
        let previous = self.clear_preview(row);
        self.intent.clone_from(&view.activity_title);
        let body = row.collapsible.as_mut().unwrap();
        let index = *self.paths.entry(path.into()).or_insert_with(|| {
            let index = self.files.len();
            self.files.push(FileChange {
                label: match view.activity_title() {
                    Some(title) => format!("{} · {title}", view.summary),
                    None => view.summary.clone(),
                },
                totals: Totals::default(),
                first_title: String::new(),
            });
            body.sections_mut()
                .push(diff(String::new(), Collapsible::collapsed(patch)));
            index
        });
        let file = &mut self.files[index];
        let detail = body.item_mut(index).unwrap();
        let edit = file.totals.edits + file.totals.failed + file.totals.pending;
        let title = match view.activity_title() {
            Some(title) => format!("{title} · pending"),
            None => format!("Edit {} · pending", edit + 1),
        };
        if edit == 0 {
            file.first_title = title;
        } else {
            // Promote the first patch into history without cloning its text.
            if edit == 1 {
                let mut first = Collapsible::from_sections(std::mem::take(detail.sections_mut()));
                first.restore_open_state(detail.open_state());
                detail
                    .sections_mut()
                    .push(diff(std::mem::take(&mut file.first_title), first));
            }
            let mut next = Collapsible::collapsed(patch);
            next.preview = true;
            detail.sections_mut().push(diff(title, next));
        }
        detail.preview = true;
        self.latest = Some(index);
        self.pending.insert(id.into(), (index, edit));
        self.totals.pending += 1;
        file.totals.pending += 1;
        self.refresh(row, index);
        previous.map_or(index, |old| old.min(index))
    }

    pub fn finish(
        &mut self,
        row: &mut Row,
        id: &str,
        ok: bool,
        output: &str,
        landed: Option<&str>,
    ) -> Option<usize> {
        let (index, edit) = self.pending.remove(id)?;
        let file = &mut self.files[index];
        let detail = row.collapsible.as_mut().unwrap().item_mut(index).unwrap();
        let (title, patch) = if detail.single_text().is_some() {
            (&mut file.first_title, detail)
        } else {
            item(&mut detail.sections_mut()[edit])
        };
        if let Some(text) = landed {
            patch.sections_mut()[0] = Section::Text(text.into());
        }
        let text = patch.single_text().unwrap();
        let numbered = landed.unwrap_or_default();
        let counts = if ok {
            let mut added = 0;
            let mut removed = 0;
            for line in text.split('\n') {
                if line.starts_with("+ ") {
                    added += 1;
                }
                if line.starts_with("- ") {
                    removed += 1;
                }
            }
            *title = edit_title(title, numbered, &format!("  +{added} -{removed}"));
            if file.totals.edits == 0 {
                self.successful_files += 1;
            }
            Some((added, removed))
        } else {
            *title = edit_title(title, numbered, " · failed");
            patch.append("\n");
            patch.append(output);
            None
        };
        self.totals.settle(counts);
        file.totals.settle(counts);
        self.refresh(row, index);
        Some(index)
    }

    fn refresh(&self, row: &mut Row, index: usize) {
        let file = &self.files[index];
        let (title, _) = item(&mut row.collapsible.as_mut().unwrap().sections_mut()[index]);
        *title = file.totals.summary(file.label.clone(), 1);
        let n = self.successful_files;
        let label = match n {
            0 => "Changes".into(),
            1 if self.files.len() == 1 && file.label.starts_with("Wrote ") => "Wrote 1 file".into(),
            1 => "Edited 1 file".into(),
            _ => format!("Edited {n} files"),
        };
        let label = match &self.intent {
            Some(intent) => format!("{intent} · {label}"),
            None => label,
        };
        row.text = self.totals.summary(label, n);
    }
}
