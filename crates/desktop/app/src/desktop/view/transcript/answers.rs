use super::*;
use crate::{
    Desktop,
    desktop::chat::activity::{answer_parts, answer_rows},
};
use std::io::Write;

impl Chat {
    fn toggle_fold(&mut self, index: usize, cx: &mut Context<Desktop>) {
        self.reading.clear_selection();
        self.activity
            .toggle_answer(index, &self.frame.history.rows, &self.list);
        cx.notify();
    }
    pub(super) fn answer_controls(
        &self,
        mut actions: Div,
        index: usize,
        view: WeakEntity<Desktop>,
        style: TranscriptContext,
    ) -> Div {
        let TranscriptContext { theme: t, lang, .. } = style;
        let folded = self.activity.collapsed(index);
        let mut chars = 0;
        let mut lines = 0;
        let long = answer_parts(&self.frame.history.rows, index).any(|part| {
            chars += part.chars().take(601).count();
            lines += part.lines().take(12).count();
            chars > 600 || lines >= 12
        });
        if long || folded {
            let (key, icon) = if folded {
                (Key::Expand, Icon::Down)
            } else {
                (Key::Collapse, Icon::Up)
            };
            let target = view.clone();
            actions = actions.child(
                t.icon_button(
                    ("fold-answer", index),
                    lang.get(key),
                    icon.draw(15.).text_color(rgb(t.muted)),
                )
                .debug_selector(move || format!("fold-answer-{index}"))
                .w(px(28.))
                .on_click(move |_, _, cx| {
                    let _ = target.update(cx, |s, cx| {
                        let _ = style.current(s).map(|chat| chat.toggle_fold(index, cx));
                    });
                }),
            );
        }
        actions.child(
            t.icon_button(
                ("export-answer", index),
                lang.get(Key::ExportAnswer),
                Icon::External.draw(15.).text_color(rgb(t.muted)),
            )
            .debug_selector(move || format!("export-answer-{index}"))
            .w(px(28.))
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |s, cx| {
                    let Some(chat) = style
                        .current(s)
                        .filter(|c| c.activity.is_final_reply(index))
                    else {
                        return;
                    };
                    chat.export_answer(index, cx);
                });
            }),
        )
    }

    fn export_answer(&self, index: usize, cx: &mut Context<Desktop>) {
        let source = answer_parts(&self.frame.history.rows, index)
            .collect::<Vec<_>>()
            .join("\n\n");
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
                    s.error = Some(e.to_string().into());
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
    ) -> AnyElement {
        // Parse complete pages before clipping to preserve paired delimiters
        // and the original block IDs used for selection, links and quotes.
        let mut summary = Vec::new();
        for (raw, row) in answer_rows(&self.frame.history.rows, index) {
            let Some(page) = self.activity.message_pages(raw, row).next() else {
                continue;
            };
            let blocks = markdown(&page.source(&row.body), style.theme);
            summary.extend(self.reading.answer_blocks(
                raw,
                page,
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
            .group("chat-message")
            .px_6()
            .py_2()
            .gap_1()
            .debug_selector(move || format!("folded-answer-{index}"))
            .child(
                column()
                    .max_h(px(3. * (style.theme.chat_size + 10.)))
                    .overflow_hidden()
                    .children(summary),
            )
            .child(actions.visible())
            .into_any_element()
    }
}
