use super::{Block, Desktop, Key, Session, TranscriptContext, bar, column, ui};
use gpui::{AnyElement, Div, Role, WeakEntity, div, prelude::*, px, rgb};

pub(super) fn load_visible(
    view: &WeakEntity<Desktop>,
    style: TranscriptContext,
    cx: &mut gpui::App,
) {
    let target = view.clone();
    cx.defer(move |cx| {
        let _ = target.update(cx, |app, cx| {
            if style.current(app).is_some() {
                app.read_archive(style.session, false, true, cx);
            }
        });
    });
}

pub(super) fn navigation(c: &Session, view: &WeakEntity<Desktop>, style: TranscriptContext) -> Div {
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
        let target = view.clone();
        let label = style.lang.get(key);
        controls = controls.child(
            style
                .theme
                .base_control(id, style.theme.pressed)
                .debug_selector(move || id.into())
                .aria_label(label)
                .px_3()
                .py_1()
                .child(label)
                .on_click(move |_, _, cx| {
                    let _ = target.update(cx, |app, cx| {
                        if style.current(app).is_some() {
                            app.read_archive(style.session, newer, false, cx);
                        }
                    });
                }),
        );
    }
    controls
}

pub(super) fn summary(
    c: &Session,
    row: &Block,
    raw: usize,
    item: usize,
    view: &WeakEntity<Desktop>,
    style: TranscriptContext,
) -> AnyElement {
    let expanded = c.archive.expanded == Some(raw);
    let target = view.clone();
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
                .gap_2()
                .py_1()
                .child(line())
                .child(if expanded { "▾" } else { "▸" })
                .child(label)
                .child(line())
                .on_click(move |_, _, cx| {
                    let _ = target.update(cx, |app, cx| {
                        if let Some(session) = style.current(app) {
                            session.toggle_summary(raw, item, cx);
                            cx.notify();
                        }
                    });
                }),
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
