use super::*;
use crate::{
    desktop::{Tool, workbench::DocumentAction},
    model::outcome::{Edits, Outcome},
};
use indexmap::IndexMap;

#[derive(Default)]
struct FileRow {
    source: usize,
    added: usize,
    removed: usize,
    undo: Option<Vec<Edits>>,
}

enum Target {
    Changes,
    Output(usize),
    Document(std::path::PathBuf, DocumentAction),
}

fn action(
    id: (&'static str, usize),
    label: String,
    target: Target,
    view: &WeakEntity<crate::Desktop>,
    style: TranscriptContext,
) -> Stateful<Div> {
    let view = view.clone();
    let t = style.theme;
    t.control(id)
        .debug_selector(move || format!("{}-{}", id.0, id.1))
        .aria_label(label.clone())
        .tooltip(ui::hint(t, label))
        .justify_start()
        .min_w_0()
        .gap_2()
        .px_2()
        .h(px(30.))
        .on_click(move |_, w, cx| {
            let _ = view.update(cx, |app, cx| {
                if style.current(app).is_none() {
                    return;
                }
                // The workbench and its undo checks belong to the active session.
                if app.side_id() == Some(style.session) {
                    app.activate(style.session, cx);
                }
                match &target {
                    Target::Changes => app.select_tool(Some(Tool::Changes), w, cx),
                    Target::Output(i) => app.inspect_tool(style.session, *i, w, cx),
                    Target::Document(path, action) => {
                        app.open_result(path.clone(), action.clone(), w, cx)
                    }
                }
            });
        })
}

fn counts(t: Theme, plus: usize, minus: usize) -> Div {
    bar()
        .gap_1()
        .flex_shrink_0()
        .child(div().text_color(rgb(t.good)).child(format!("+{plus}")))
        .child(div().text_color(rgb(t.bad)).child(format!("−{minus}")))
}

fn label(t: Theme, text: String) -> Div {
    div().min_w_0().flex_1().truncate().child(t.marquee(text))
}

impl Session {
    pub(super) fn results(
        &self,
        (index, position): (usize, usize),
        view: &WeakEntity<crate::Desktop>,
        style: TranscriptContext,
    ) -> Option<Div> {
        let t = style.theme;
        let blocks = &self.frame.history.blocks;
        let turn = self.activity.reply_turn(index)?;
        let rows = blocks.get(turn.user + 1..=index)?;
        let mut files = IndexMap::<&str, FileRow>::new();
        let mut other = vec![];
        for (offset, block) in rows.iter().enumerate() {
            let Some(result) = block.outcome.as_deref() else {
                continue;
            };
            let source = turn.user + 1 + offset;
            match result {
                Outcome::Edit {
                    added,
                    removed,
                    undo,
                } => {
                    let Some((path, true)) = &block.file else {
                        continue;
                    };
                    if block.message_index.is_none() {
                        continue;
                    }
                    let file = files.entry(path).or_insert_with(|| FileRow {
                        source,
                        undo: Some(vec![]),
                        ..Default::default()
                    });
                    file.added += added;
                    file.removed += removed;
                    match (&mut file.undo, undo) {
                        (Some(batches), Some(edits)) => batches.push(edits.clone()),
                        _ => file.undo = None,
                    }
                }
                Outcome::Findings(_) if !block.in_answer(&blocks[index], index == source) => {}
                _ => other.push((source, result)),
            }
        }
        if files.is_empty() && other.is_empty() {
            return None;
        }
        let mut card = column()
            .id(("turn-results", index))
            .debug_selector(move || format!("turn-results-{index}"))
            .w_full()
            .rounded(px(ui::PANEL_RADIUS))
            .border_1()
            .border_color(rgb(t.line))
            .text_size(px(ui::LABEL))
            .p_1()
            .gap_1();
        if !files.is_empty() {
            let open = self
                .reading
                .file_lists
                .get(&index)
                .copied()
                .unwrap_or(files.len() <= 8);
            card = card.child(file_header((index, position), &files, open, view, style));
            if open {
                let can_undo = !self.read_only() && self.idle();
                let has_undo = can_undo && files.values().any(|file| file.undo.is_some());
                let rows = files
                    .into_iter()
                    .map(|(path, file)| file_line(path, file, has_undo, view, style));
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
            card = card.child(result_group(source, result, view, style));
        }
        Some(div().child(card))
    }
}

fn file_header(
    (index, position): (usize, usize),
    files: &IndexMap<&str, FileRow>,
    open: bool,
    view: &WeakEntity<crate::Desktop>,
    style: TranscriptContext,
) -> Div {
    let TranscriptContext { theme: t, lang, .. } = style;
    let title = lang.edited_files(files.len());
    let toggle = lang.get(if open { Key::Collapse } else { Key::Expand });
    let added = files.values().map(|f| f.added).sum();
    let removed = files.values().map(|f| f.removed).sum();
    let target = view.clone();
    let summary = t
        .control(("turn-toggle", index))
        .debug_selector(move || format!("turn-toggle-{index}"))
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
                .child(Icon::Files.draw(18.).text_color(rgb(t.muted))),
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
        .on_click(move |_, _, cx| {
            let _ = target.update(cx, |app, cx| {
                let Some(session) = style.current(app) else {
                    return;
                };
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
            });
        });
    let changes = action(
        ("turn-changes", index),
        lang.get(Key::ViewChanges).into(),
        Target::Changes,
        view,
        style,
    )
    .border_1()
    .border_color(rgb(t.line))
    .child(lang.get(Key::ViewChanges));
    bar().pr_2().child(summary).child(changes)
}

fn file_line(
    path: &str,
    file: FileRow,
    has_undo: bool,
    view: &WeakEntity<crate::Desktop>,
    style: TranscriptContext,
) -> Div {
    let TranscriptContext { theme: t, lang, .. } = style;
    let display = oven_host::display_path(path).to_string();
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
            ("turn-file", file.source),
            path.to_owned(),
            Target::Output(file.source),
            view,
            style,
        )
        .flex_1()
        .h(px(36.))
        .child(name)
        .child(counts(t, file.added, file.removed)),
    );
    if has_undo {
        let slot = div().w(px(30.)).flex_shrink_0();
        row = row.child(slot.when_some(file.undo, |slot, batches| {
            slot.child(
                action(
                    ("turn-undo", file.source),
                    lang.get(Key::PreviewUndo).into(),
                    Target::Document(path.into(), DocumentAction::Undo(batches)),
                    view,
                    style,
                )
                .child(Icon::Undo.draw(14.).text_color(rgb(t.muted))),
            )
        }));
    }
    row
}

fn result_group(
    source: usize,
    result: &Outcome,
    view: &WeakEntity<crate::Desktop>,
    style: TranscriptContext,
) -> Stateful<Div> {
    let TranscriptContext { theme: t, lang, .. } = style;
    let open = |key| {
        action(
            ("turn-output", source),
            lang.get(key).to_owned(),
            Target::Output(source),
            view,
            style,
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
                    .child(icon.draw(15.).text_color(rgb(color)))
                    .child(lang.get(Key::TurnTests))
                    .child(label(t, text))
                    .child(Icon::Terminal.draw(14.).text_color(rgb(t.muted))),
            );
        }
        Outcome::Commits(commits) => {
            card = card.child(
                open(Key::TurnCommits)
                    .child(Icon::Fork.draw(15.))
                    .child(lang.get(Key::TurnCommits))
                    .child(div().flex_1())
                    .child(Icon::Terminal.draw(14.).text_color(rgb(t.muted))),
            );
            for (i, summary) in commits.iter().enumerate() {
                card = card.child(
                    action(
                        ("turn-commit", i),
                        summary.clone(),
                        Target::Output(source),
                        view,
                        style,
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
                        view,
                        style,
                    )
                    .child(div().text_color(rgb(color)).child(finding.severity))
                    .child(label(t, path)),
                );
            }
        }
        Outcome::Edit { .. } => unreachable!(),
    }
    card
}
