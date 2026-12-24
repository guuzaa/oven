use super::*;
use crate::i18n::error::describe;
use crate::{Desktop, model::Page};
use std::io::Write;

impl Session {
    fn toggle_fold(&mut self, index: usize, cx: &mut Context<Desktop>) {
        self.reading.clear_selection();
        self.activity
            .toggle_answer(index, &self.frame.history.blocks, &self.list);
        cx.notify();
    }
    pub(super) fn answer_controls(
        &self,
        actions: Div,
        index: usize,
        view: WeakEntity<Desktop>,
        style: TranscriptContext,
    ) -> (Option<Stateful<Div>>, Div) {
        let TranscriptContext { theme: t, lang, .. } = style;
        let folded = self.activity.collapsed(index);
        let mut chars = 0;
        let mut lines = 0;
        let long = Page::answer(&self.frame.history.blocks, index).any(|(_, block)| {
            let part = &block.body;
            chars += part.chars().take(601).count();
            lines += part.lines().take(12).count();
            chars > 600 || lines >= 12
        });
        let fold = (long || folded).then(|| {
            let key = if folded { Key::Expand } else { Key::Collapse };
            let target = view.clone();
            t.control(("fold-answer", index))
                .aria_label(lang.get(key))
                .aria_expanded(!folded)
                .px_2()
                .gap_1()
                .text_color(rgb(t.muted))
                .child(lang.get(key))
                .child(menu_arrow(t.muted, 13., !folded))
                .debug_selector(move || format!("fold-answer-{index}"))
                .on_click(move |_, _, cx| {
                    let _ = target.update(cx, |s, cx| {
                        let _ = style
                            .current(s)
                            .map(|session| session.toggle_fold(index, cx));
                    });
                })
        });
        let actions = actions.child(
            t.icon_button(
                ("export-answer", index),
                lang.get(Key::ExportAnswer),
                Icon::External.draw(15.).text_color(rgb(t.muted)),
            )
            .debug_selector(move || format!("export-answer-{index}"))
            .w(px(28.))
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |s, cx| {
                    let Some(session) = style
                        .current(s)
                        .filter(|c| c.activity.is_final_reply(index))
                    else {
                        return;
                    };
                    session.export_answer(index, cx);
                });
            }),
        );
        (fold, actions)
    }

    fn export_answer(&self, index: usize, cx: &mut Context<Desktop>) {
        let source = Page::answer_source(&self.frame.history.blocks, index);
        let dialog = cx.prompt_for_new_path(&self.root, Some("answer.md"));
        let executor = cx.background_executor().clone();
        Desktop::on_task(
            async move {
                let Some(path) = dialog.await?? else {
                    return Ok::<_, anyhow::Error>(());
                };
                executor
                    .spawn(async move {
                        std::fs::File::create_new(path)?.write_all(source.as_bytes())
                    })
                    .await?;
                Ok(())
            },
            cx,
            |s, result, _| {
                if let Err(e) = result {
                    s.error = Some(describe(Key::ExportFailed, e));
                }
            },
        );
    }
    pub(super) fn folded_answer(
        &self,
        index: usize,
        actions: Div,
        style: TranscriptContext,
        view: WeakEntity<Desktop>,
    ) -> Div {
        // Parse complete slices before clipping to preserve paired delimiters
        // and the original block IDs used for selection, links and quotes.
        let mut summary = Vec::new();
        for (raw, row) in Page::answer(&self.frame.history.blocks, index) {
            let Some(slice) = self.activity.render_slices(raw, row).next() else {
                continue;
            };
            let blocks = markdown(&slice.source(&row.body), style.theme);
            summary.extend(self.reading.answer_blocks(
                raw,
                slice,
                blocks.into_iter().take(3 - summary.len()),
                style,
                view.clone(),
                true,
            ));
            if summary.len() >= 3 {
                break;
            }
        }
        column()
            .px_6()
            .py_2()
            .gap_1()
            .debug_selector(move || format!("folded-answer-{index}"))
            .child(
                column()
                    .max_h(px(3. * (style.theme.session_size + 10.)))
                    .overflow_hidden()
                    .children(summary),
            )
            .child(actions)
    }
}
