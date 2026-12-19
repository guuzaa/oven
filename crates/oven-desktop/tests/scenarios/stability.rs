//! Drive the real window against controlled in-memory snapshots. The isolated
//! first_chat scenario also checks the worker-to-window path.
use super::observation::Recording;
use crate::{
    desktop::{
        Chat, Locale, Section,
        gpui_tests::fixture::{self, Ui},
        sessions::Target,
    },
    model::{Row, RowKind},
    runtime::preferences::{Appearance, General},
};
use gpui::{App, Bounds, Pixels, TestAppContext, VisualTestContext, px, size};
use std::sync::Arc;

mod streaming;

fn conversation(chat: &mut Chat, title: &str, cx: &mut App) {
    let mut frame = chat.frame.clone();
    frame.levels.provider.has_api_key = true;
    Arc::make_mut(&mut frame.history).rows = vec![Arc::new(Row::new(RowKind::User, title))];
    chat.update(frame, cx);
}

fn active(cx: &mut TestAppContext) -> Ui {
    let mut ui = Ui::new(cx);
    ui.chat(|chat, _, cx| conversation(chat, "Review", cx));
    ui
}

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    let b = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"));
    let window = cx.update(|w, _| w.viewport_size());
    assert!(
        b.size.width > px(0.)
            && b.size.height > px(0.)
            && b.left() >= px(0.)
            && b.top() >= px(0.)
            && b.right() <= window.width
            && b.bottom() <= window.height,
        "{name} {b:?} outside {window:?}"
    );
    b
}

fn toolbar(cx: &mut VisualTestContext, action: &'static str) {
    let card = bounds(cx, "composer");
    let header = bounds(cx, "chat-header");
    let sidebar = bounds(cx, "sidebar");
    let title = bounds(cx, "chat-title");
    assert!(sidebar.right() <= header.left() && header.bottom() <= card.top());
    assert!(title.is_contained_within(&header));
    let mode = bounds(cx, "mode");
    let model = bounds(cx, "model");
    let button = bounds(cx, action);
    for control in [mode, model, button] {
        assert!(
            control.is_contained_within(&card),
            "{control:?} outside {card:?}"
        );
        assert!((control.center().y - button.center().y).abs() <= px(1.));
    }
    assert!(
        mode.right() <= model.left() && model.right() <= button.left(),
        "overlapping controls: {mode:?} {model:?} {button:?}"
    );
}

fn observe(ui: &mut Ui) -> (Recording, Bounds<Pixels>) {
    let recording = Recording::start(&mut ui.cx);
    let baseline = recording.take("initial").pop().unwrap().draft.unwrap();
    assert!(baseline.size.height > px(0.));
    (recording, baseline)
}

#[gpui::test]
fn multiline_grows_up_and_clears(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    let (recording, baseline) = observe(&mut ui);
    for text in ["a\nb\nc", ""] {
        ui.chat(|c, _, cx| c.composer.draft.update(cx, |f, cx| f.set(text.into(), cx)));
        toolbar(&mut ui.cx, "send");
    }
    // Positive control: a final-state-only check misses this displacement.
    let samples = recording.take("grow and restore");
    assert!(
        samples
            .iter()
            .any(|s| s.draft.unwrap().top() < baseline.top()),
        "{samples:?}"
    );
    for sample in &samples {
        assert_eq!(
            sample.draft.unwrap().bottom(),
            baseline.bottom(),
            "{samples:?}"
        );
    }
    assert!(samples.last().unwrap().matches(baseline), "{samples:?}");
}

#[gpui::test]
fn model_picker(cx: &mut TestAppContext) {
    check_picker(active(cx));
}

#[gpui::test]
fn empty_chat_model_picker(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.chat(|_, _, _| {});
    bounds(&mut ui.cx, "intro");
    check_picker(ui);
}

fn check_picker(mut ui: Ui) {
    let (recording, baseline) = observe(&mut ui);
    let model = bounds(&mut ui.cx, "model");
    ui.cx.simulate_click(model.center(), Default::default());
    ui.chat(|chat, w, cx| {
        let field = chat.model.read(cx);
        assert!(field.focus.is_focused(w) && field.bounds().size.width >= px(80.));
    });
    assert!(bounds(&mut ui.cx, "model-menu").bottom() <= model.top());
    recording.stable("open model picker", baseline);
    ui.cx.simulate_keystrokes("escape");
    assert!(ui.cx.debug_bounds("model-menu").is_none());
    ui.chat(|chat, w, cx| assert!(chat.composer.draft.read(cx).focus.is_focused(w)));
    recording.stable("close model picker", baseline);
}

#[gpui::test]
fn slash_commands(cx: &mut TestAppContext) {
    let text = "/";
    let menu = "command-0";
    let mut ui = active(cx);
    let (recording, baseline) = observe(&mut ui);
    ui.cx.simulate_input(text);
    assert!(bounds(&mut ui.cx, menu).bottom() <= baseline.top());
    recording.stable("show suggestions", baseline);
    ui.cx.simulate_keystrokes("escape");
    assert!(ui.cx.debug_bounds(menu).is_none());
    ui.chat(|c, w, cx| {
        let draft = c.composer.draft.read(cx);
        assert_eq!(draft.text, text);
        assert!(draft.focus.is_focused(w));
    });
    recording.stable("dismiss suggestions", baseline);
}

#[gpui::test]
fn file_mentions(cx: &mut TestAppContext) {
    super::isolated(cx, module_path!(), super::common::project, |run| {
        std::fs::write("example.rs", "fn main() {}")?;
        run.step("focus draft", |d, w, cx| {
            d.chats[&d.active?]
                .composer
                .draft
                .read(cx)
                .focus
                .is_focused(w)
                .then_some(())
        })?;
        let recording = Recording::start(&mut run.app);
        let baseline = recording.take("initial").pop().unwrap().draft.unwrap();
        run.app.simulate_input("@example");
        run.step("file index", |d, _, _| {
            let m = &d.chats[&d.active?].composer.mentions;
            if m.loading {
                return None;
            }
            assert!(m.open() && m.matches.iter().any(|p| p == "example.rs"));
            Some(())
        })?;
        assert!(bounds(&mut run.app, "mention-list").bottom() <= baseline.top());
        recording.stable("load file suggestions", baseline);
        run.app.simulate_keystrokes("escape");
        assert!(run.app.debug_bounds("mention-list").is_none());
        recording.stable("dismiss file suggestions", baseline);
        Ok(())
    });
}

#[gpui::test]
fn settings_overlay(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    let (recording, baseline) = observe(&mut ui);
    let sidebar = bounds(&mut ui.cx, "sidebar");
    let settings = bounds(&mut ui.cx, "settings-nav");
    ui.cx.simulate_click(settings.center(), Default::default());
    let dialog = bounds(&mut ui.cx, "settings-dialog");
    ui.cx.simulate_keystrokes("down enter");
    ui.step(|d, _, _| assert_eq!(d.preferences.section, Some(Section::General)));
    assert_eq!(bounds(&mut ui.cx, "settings-dialog"), dialog);
    ui.cx.simulate_keystrokes("escape escape");
    assert!(ui.cx.debug_bounds("settings-dialog").is_none());
    assert_eq!(bounds(&mut ui.cx, "sidebar"), sidebar);
    recording.stable("navigate settings", baseline);
}

#[gpui::test]
fn rapid_chat_switch(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    let ids = ui.step(|d, _, cx| {
        let first = d.active.unwrap();
        let second = fixture::add_chat(d, cx);
        conversation(d.chats.get_mut(&second).unwrap(), "Second", cx);
        for (id, text) in [(first, "a"), (second, "b")] {
            d.chats[&id]
                .composer
                .draft
                .update(cx, |f, cx| f.set(text.into(), cx));
        }
        [first, second]
    });
    let (recording, baseline) = observe(&mut ui);
    let header = bounds(&mut ui.cx, "chat-header");
    for id in ids.into_iter().cycle().take(8) {
        ui.step(|d, _, cx| d.select_session(Target::Live(id), cx));
        assert_eq!(bounds(&mut ui.cx, "chat-header"), header);
        ui.step(|d, w, cx| {
            assert_eq!(d.active, Some(id));
            let draft = d.chats[&id].composer.draft.read(cx);
            assert_eq!(draft.text, if id == ids[0] { "a" } else { "b" });
            assert!(draft.focus.is_focused(w));
        });
        recording.stable("switch between live chats", baseline);
    }
}

#[gpui::test]
fn resize_and_long_labels(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    let title = "检查 Rust の 변경 사항 🦀 ".repeat(24);
    ui.chat(|chat, _, cx| {
        chat.frame.levels.model = format!("provider/{}", title.repeat(3));
        conversation(chat, &title, cx);
    });
    for lang in [Locale::En, Locale::Zh] {
        for appearance in [Appearance::Dark, Appearance::Light] {
            ui.step(|d, _, cx| {
                d.lang = lang;
                cx.set_global(lang);
                cx.set_global(General {
                    appearance,
                    ..Default::default()
                });
            });
            for window in [
                size(px(1440.), px(900.)),
                size(px(1080.), px(760.)),
                crate::minimum_size(),
            ] {
                ui.cx.simulate_resize(window);
                ui.cx.update(|w, cx| w.simulate_next_frame(cx));
                assert_eq!(ui.cx.update(|w, _| w.viewport_size()), window);
                toolbar(&mut ui.cx, "send");
            }
        }
    }
}

#[gpui::test]
fn switching_panels_unmounts_then_restores_draft(cx: &mut TestAppContext) {
    use crate::desktop::Panel;
    let mut ui = active(cx);
    let (recording, baseline) = observe(&mut ui);
    for panel in [Panel::Files, Panel::Chat] {
        ui.step(|d, _, cx| d.open_panel(panel, cx));
    }
    let samples = recording.take("switch panels at minimum size");
    assert!(samples.iter().any(|s| s.draft.is_none()), "{samples:?}");
    assert!(samples.last().unwrap().matches(baseline), "{samples:?}");
}
