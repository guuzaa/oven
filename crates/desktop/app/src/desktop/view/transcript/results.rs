use super::*;
use crate::model::WorkspaceChanges;
use crate::{
    desktop::{Tool, workbench::DocumentAction},
    model::outcome::{Edits, Outcome},
};
use indexmap::IndexMap;
use oven_app::Incomplete;
use std::sync::Arc;

const EXPAND_FILES: usize = 8;

#[derive(Default)]
struct FileRow {
    source: usize,
    uncounted: bool,
    workspace: Option<Arc<WorkspaceChanges>>,
    added: usize,
    removed: usize,
    undo: Option<Vec<Edits>>,
    undo_fingerprint: Option<[u8; 32]>,
}

enum Target {
    Changes,
    Workspace(Arc<WorkspaceChanges>, Option<String>),
    Output(usize),
    Document(std::path::PathBuf, DocumentAction),
}

fn action(
    id: (&'static str, usize),
    label: String,
    target: Target,
    pane: &TranscriptView,
) -> Stateful<Div> {
    let TranscriptContext {
        target: source,
        theme: t,
        ..
    } = pane.style;
    t.control(id)
        .debug_selector(move || format!("{}-{}", id.0, id.1))
        .aria_label(label.clone())
        .tooltip(ui::hint(t, label))
        .justify_start()
        .min_w_0()
        .px_2()
        .h(px(30.))
        .on_click(pane.click(move |app, w, cx| {
            if source.current(app).is_none() {
                return;
            }
            // The workbench and its undo checks belong to the active session.
            if app.side_id() == Some(source.session) {
                app.activate(source.session, cx);
            }
            match &target {
                Target::Workspace(changes, path) => {
                    app.select_tool(Some(Tool::Changes), w, cx);
                    app.open_workspace_changes(source.session, changes.clone(), path.clone(), cx);
                }
                Target::Changes => app.select_tool(Some(Tool::Changes), w, cx),
                Target::Output(i) => app.inspect_tool(source.session, *i, w, cx),
                Target::Document(path, action) => {
                    app.open_result(path.clone(), action.clone(), w, cx)
                }
            }
        }))
}

pub(super) fn counts(t: Theme, plus: usize, minus: usize) -> Div {
    bar()
        .gap_1()
        .child(div().text_color(rgb(t.good)).child(format!("+{plus}")))
        .child(div().text_color(rgb(t.bad)).child(format!("−{minus}")))
}

fn label(t: Theme, text: String) -> Div {
    t.row_label(text).flex_1()
}

impl Session {
    pub(in crate::desktop) fn files_expanded(&self, index: usize, count: usize) -> bool {
        self.reading
            .file_lists
            .get(&index)
            .copied()
            .unwrap_or(count <= EXPAND_FILES)
    }

    fn add_edit<'a>(
        &self,
        files: &mut IndexMap<&'a str, FileRow>,
        source: usize,
        measured: bool,
        path: &'a str,
        result: &Outcome,
    ) {
        let Outcome::Edit {
            added,
            removed,
            undo,
        } = result
        else {
            return;
        };
        let file = if measured {
            // Only the original tool batches may be previewed for undo.
            // They never contribute to a measured count.
            oven_app::session::changes::tool_path(&self.root, path)
                .and_then(|key| files.get_mut(key.as_str()))
        } else {
            let file = files.entry(path).or_insert_with(|| FileRow {
                source,
                undo: Some(vec![]),
                ..Default::default()
            });
            file.added += added;
            file.removed += removed;
            Some(file)
        };
        let Some(file) = file else { return };
        match (&mut file.undo, undo) {
            (Some(batches), Some(edits)) => batches.push(edits.clone()),
            _ => file.undo = None,
        }
    }

    pub(super) fn results(
        &self,
        (index, position): (usize, usize),
        pane: &TranscriptView,
    ) -> Option<Div> {
        let style = &pane.style;
        let t = style.theme;
        let blocks = &self.frame.history.blocks;
        let turn = self.activity.reply_turn(index)?;
        let start = turn.files_from.unwrap_or(turn.user + 1);
        let rows = blocks.get(start..=index)?;
        let mut files = IndexMap::<&str, FileRow>::new();
        let workspace = blocks[index].workspace.as_ref();
        let manifest = workspace.and_then(|w| self.manifests.get(w));
        if let (Some(changes), Some(manifest)) = (workspace, manifest) {
            for (source, file) in manifest.iter().enumerate() {
                let (added, removed) = file.lines.unwrap_or_default();
                files.insert(
                    &file.path,
                    FileRow {
                        source,
                        added,
                        removed,
                        uncounted: file.lines.is_none(),
                        workspace: Some(changes.clone()),
                        undo_fingerprint: file.undo_fingerprint,
                        undo: (file.kind == oven_app::ChangeKind::Modified
                            && file.undo_fingerprint.is_some())
                        .then(Vec::new),
                    },
                );
            }
        }
        let mut other = vec![];
        for (offset, block) in rows.iter().enumerate() {
            let Some(result) = block.outcome.as_deref() else {
                continue;
            };
            let source = start + offset;
            let mut add = |path, edit| {
                if turn.files_from.is_some() && block.message_index.is_some() {
                    self.add_edit(&mut files, source, workspace.is_some(), path, edit);
                }
            };
            match result {
                Outcome::Task(_) => {}
                Outcome::Batch(items) => {
                    for (path, edit) in items {
                        add(path, edit);
                    }
                }
                Outcome::Edit { .. } => {
                    if let Some((path, true)) = &block.file {
                        add(path, result);
                    }
                }
                _ if source <= turn.user => {}
                Outcome::Findings(_) if !block.in_answer(&blocks[index], index == source) => {}
                _ => other.push((source, result)),
            }
        }
        let summary = workspace.map(|w| &w.summary);
        let partial = summary.and_then(|s| s.incomplete);
        let count = summary.map_or(files.len(), |s| s.files);
        let missing = count > 0 && manifest.is_some_and(<[_]>::is_empty);
        if count == 0 && other.is_empty() && partial.is_none() {
            return None;
        }
        let mut card = ui::named(column(), ("turn-results", index))
            .w_full()
            .rounded(px(ui::PANEL_RADIUS))
            .border_1()
            .border_color(rgb(t.line))
            .text_size(px(ui::LABEL))
            .p_1()
            .gap_1();
        if let Some(reason) = partial {
            let message = match reason {
                Incomplete::Limit => Key::ChangesLimit,
                Incomplete::Unreadable => Key::ChangesRead,
                Incomplete::Unsupported => Key::ChangesUnsupported,
                Incomplete::ScanFailed => Key::ChangesFailed,
            };
            card = card.child(t.muted(style.lang.get(message)).px_2());
        }
        if let Some(summary) = summary {
            if summary.uncounted > 0 {
                card = card.child(t.muted(style.lang.get(Key::PartialLines)).px_2());
            }
            if missing {
                card = card.child(
                    bar()
                        .px_2()
                        .child(t.muted(format!(
                            "{} · {}",
                            style.lang.get(Key::MissingDetails),
                            summary.files
                        )))
                        .child(counts(t, summary.added, summary.removed)),
                );
            }
        }
        if count > 0 && !missing {
            let open = self.files_expanded(index, count);
            card = card.child(file_header(
                (index, position),
                &files,
                workspace,
                open,
                pane,
            ));
            if open && workspace.is_some() && manifest.is_none() {
                card = card.child(t.muted(style.lang.get(Key::ChangesLoading)).px_2());
            }
            if open && !files.is_empty() {
                let can_undo = !self.read_only() && self.idle();
                let has_undo = can_undo
                    && files
                        .values()
                        .any(|file| file.undo.as_ref().is_some_and(|edits| !edits.is_empty()));
                let rows = files
                    .into_iter()
                    .map(|(path, file)| file_line(path, file, has_undo, pane));
                card = card.child(
                    column()
                        .border_t_1()
                        .border_color(rgb(t.line))
                        .pt_1()
                        .children(rows),
                );
            }
        }
        for (source, result) in other.into_iter().rev().take(6).rev() {
            card = card.child(result_group(source, result, pane));
        }
        Some(div().child(card))
    }
}

fn file_header(
    (index, position): (usize, usize),
    files: &IndexMap<&str, FileRow>,
    workspace: Option<&Arc<WorkspaceChanges>>,
    open: bool,
    pane: &TranscriptView,
) -> Div {
    let TranscriptContext { theme: t, lang, .. } = pane.style;
    let (count, added, removed) = if let Some(w) = workspace {
        (w.summary.files, w.summary.added, w.summary.removed)
    } else {
        (
            files.len(),
            files.values().map(|f| f.added).sum(),
            files.values().map(|f| f.removed).sum(),
        )
    };
    let title = format!(
        "{} · {}",
        lang.choose(workspace.is_some(), Key::TurnWorkspace, Key::ToolEdits),
        count
    );
    let toggle = lang.choose(open, Key::Collapse, Key::Expand);
    let summary = t
        .control(("turn-toggle", index))
        .aria_expanded(open)
        .aria_label(format!("{toggle} {title} +{added} −{removed}"))
        .tooltip(ui::hint(t, toggle))
        .justify_start()
        .flex_1()
        .min_w_0()
        .px_2()
        .h(px(54.))
        .child(
            bar()
                .w(px(38.))
                .h(px(38.))
                .justify_center()
                .rounded(px(ui::RADIUS))
                .bg(rgb(t.faint))
                .child(Icon::Files.tinted(18., t.muted)),
        )
        .child(
            column()
                .gap_1()
                .child(
                    bar()
                        .gap_1()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(title),
                        )
                        .child(branch_arrow(t.muted, 14., open)),
                )
                .child(counts(t, added, removed)),
        )
        .on_click(pane.session_click(move |session, _, cx| {
            if !session.activity.is_final_reply(index) {
                return;
            }
            if !open {
                session.list.pause_following_tail();
            }
            session.reading.file_lists.insert(index, !open);
            session.reading.revision += 1;
            session.list.remeasure_items(position..position + 1);
            cx.notify();
        }));
    let changes = action(
        ("turn-changes", index),
        lang.get(Key::ViewChanges).into(),
        workspace.map_or(Target::Changes, |changes| {
            Target::Workspace(changes.clone(), None)
        }),
        pane,
    )
    .border_1()
    .border_color(rgb(t.line))
    .child(lang.get(Key::ViewChanges));
    bar().pr_2().child(summary).child(changes)
}

fn file_line(path: &str, file: FileRow, has_undo: bool, pane: &TranscriptView) -> Div {
    let TranscriptContext { theme: t, lang, .. } = pane.style;
    let display = oven_host::display_path(path);
    let split = display.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let name = bar()
        .gap_0()
        .min_w_0()
        .flex_1()
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_ellipsis_start()
                .text_color(rgb(t.muted))
                .child(display[..split].to_owned()),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .flex_shrink_0()
                .max_w_full()
                .child(display[split..].to_owned()),
        );
    let mut row = bar().gap_0().w_full().child(
        action(
            (
                if file.workspace.is_some() {
                    "workspace-file"
                } else {
                    "turn-file"
                },
                file.source,
            ),
            path.to_owned(),
            file.workspace
                .map_or(Target::Output(file.source), |changes| {
                    Target::Workspace(changes, Some(path.to_owned()))
                }),
            pane,
        )
        .flex_1()
        .h(px(36.))
        .child(name)
        .children((!file.uncounted).then(|| counts(t, file.added, file.removed))),
    );
    if has_undo {
        let slot = div().w(px(30.)).flex_shrink_0();
        row = row.child(
            slot.children(file.undo.filter(|b| !b.is_empty()).map(|batches| {
                action(
                    ("turn-undo", file.source),
                    lang.get(Key::PreviewUndo).into(),
                    Target::Document(
                        path.into(),
                        DocumentAction::Undo(batches, file.undo_fingerprint),
                    ),
                    pane,
                )
                .child(Icon::Undo.tinted(14., t.muted))
            })),
        );
    }
    row
}

fn result_group(source: usize, result: &Outcome, pane: &TranscriptView) -> Stateful<Div> {
    let TranscriptContext { theme: t, lang, .. } = pane.style;
    let open = |key| {
        action(
            ("turn-output", source),
            lang.get(key).to_owned(),
            Target::Output(source),
            pane,
        )
    };
    let mut card = column().id(("result-group", source)).gap_1();
    match result {
        Outcome::Tests {
            passed,
            failed,
            skipped,
            error,
        } => {
            let text = format!(
                "{} {passed}    {} {failed}    {} {skipped}",
                lang.get(Key::TestPassed),
                lang.get(Key::Failed),
                lang.get(Key::TestSkipped)
            );
            let (icon, color) = if *error {
                (Icon::Close, t.bad)
            } else {
                (Icon::Check, t.good)
            };
            card = card.child(
                open(Key::TurnTests)
                    .child(icon.tinted(15., color))
                    .child(lang.get(Key::TurnTests))
                    .child(label(t, text))
                    .child(Icon::Terminal.tinted(14., t.muted)),
            );
        }
        Outcome::Commits(commits) => {
            card = card.child(
                open(Key::TurnCommits)
                    .child(Icon::Fork.draw(15.))
                    .child(lang.get(Key::TurnCommits))
                    .child(div().flex_1())
                    .child(Icon::Terminal.tinted(14., t.muted)),
            );
            for (i, summary) in commits.iter().enumerate() {
                card = card.child(
                    action(
                        ("turn-commit", i),
                        summary.clone(),
                        Target::Output(source),
                        pane,
                    )
                    .child(label(t, summary.clone())),
                );
            }
        }
        Outcome::Findings(findings) => {
            card = card.child(
                t.muted(format!(
                    "{} · {}",
                    lang.get(Key::TurnFindings),
                    findings.len()
                ))
                .px_2()
                .pt_1(),
            );
            for (i, finding) in findings.iter().enumerate() {
                let path = format!("{}:{}", finding.path.display(), finding.line);
                let color = if matches!(finding.severity, "[P0]" | "[P1]") {
                    t.bad
                } else {
                    t.muted
                };
                card = card.child(
                    action(
                        ("turn-finding", i),
                        path.clone(),
                        Target::Document(finding.path.clone(), DocumentAction::Line(finding.line)),
                        pane,
                    )
                    .child(div().text_color(rgb(color)).child(finding.severity))
                    .child(label(t, path)),
                );
            }
        }
        Outcome::Edit { .. } | Outcome::Batch(_) | Outcome::Task(_) => unreachable!(),
    }
    card
}
