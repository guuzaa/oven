use super::{Block, Key, Session, TranscriptView, bar, column, ui};
use gpui::{AnyElement, Div, Role, div, prelude::*, px, rgb};

pub(super) fn navigation(c: &Session, pane: &TranscriptView) -> Div {
    let style = &pane.style;
    let target = style.target;
    let mut controls = bar()
        .w_full()
        .justify_center()
        .gap_3()
        .text_size(px(ui::LABEL))
        .text_color(rgb(style.theme.muted));
    if c.archive.loading {
        return controls.child(style.lang.get(Key::LoadingSession));
    }
    for (show, newer, key, id) in [
        (
            c.archive.has_earlier(),
            false,
            Key::EarlierMessages,
            "archive-earlier",
        ),
        (
            c.archive.has_newer(),
            true,
            Key::NewerMessages,
            "archive-newer",
        ),
    ] {
        if !show {
            continue;
        }
        let label = style.lang.get(key);
        controls = controls.child(
            style
                .theme
                .base_control(id, style.theme.pressed)
                .aria_label(label)
                .px_3()
                .py_1()
                .child(label)
                .on_click(pane.click(move |app, _, cx| {
                    if target.current(app).is_some() {
                        app.read_archive(target.session, newer, false, cx);
                    }
                })),
        );
    }
    controls
}

pub(super) fn summary(
    c: &Session,
    row: &Block,
    raw: usize,
    item: usize,
    pane: &TranscriptView,
) -> AnyElement {
    let style = &pane.style;
    let expanded = c.archive.expanded == Some(raw);
    let label = style.lang.get(Key::ContextCompacted);
    let line = || {
        div()
            .flex_1()
            .h(px(1.))
            .bg(rgb(style.theme.muted).opacity(0.25))
    };
    column()
        .w_full()
        .px_4()
        .py_2()
        .gap_2()
        .text_color(rgb(style.theme.muted))
        .text_size(px(ui::LABEL))
        .child(
            bar()
                .id(("context-compacted", raw))
                .role(Role::Button)
                .debug_selector(|| "context-compacted".into())
                .aria_label(label)
                .cursor_pointer()
                .py_1()
                .child(line())
                .child(if expanded { "▾" } else { "▸" })
                .child(label)
                .child(line())
                .on_click(pane.session_click(move |session, _, cx| {
                    session.toggle_summary(raw, item, cx);
                    cx.notify();
                })),
        )
        .when(expanded, |b| {
            let body = row
                .body
                .split_once("\n\n")
                .map_or(row.body.as_str(), |(_, text)| text);
            b.child(div().whitespace_normal().child(body.to_owned()))
        })
        .into_any_element()
}
