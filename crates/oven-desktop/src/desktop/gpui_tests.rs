mod conversation;
mod events;
mod fixture;
mod providers;
mod questions;
mod reading;

use crate::model::{Row, RowKind};
use events::{UNDO, key};
use fixture::Ui;

use oven_app::{AnswerResponse, AppPhase, Command, TurnId, UserRequestId, UserResponse};

use super::{
    Chat, ChatId, Desktop, Dropdown, Item, Key, Locale, Panel, Section, Workers, menu, runtime,
};
use gpui::{
    Context, Entity, EntityInputHandler, KeyDownEvent, Keystroke, TestAppContext,
    VisualTestContext, Window, point, px,
};
use std::sync::Arc;
use tokio::sync::oneshot;

fn ready<T>(value: T) -> oneshot::Receiver<T> {
    let (tx, rx) = oneshot::channel();
    assert!(tx.send(value).is_ok());
    rx
}

fn desktop(cx: &mut TestAppContext) -> (Entity<Desktop>, VisualTestContext) {
    cx.set_global(Locale::En);
    cx.set_global(runtime::preferences::General::default());
    // Supply empty startup results without reading the user's projects or preferences.
    let startup = runtime::Startup {
        opening: ready(None),
        recent: ready(vec![]),
        history: ready(Ok(Default::default())),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let workers = Arc::new(Workers::new(rt));
    let window = cx.open_window(crate::minimum_size(), |w, cx| {
        Desktop::new(workers, startup, Default::default(), w, cx)
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    (window.root(&mut cx).unwrap(), cx)
}

#[gpui::test]
fn project_menu_wraps_and_escape_dismisses(cx: &mut TestAppContext) {
    let (desktop, mut cx) = desktop(cx);
    // Given a project context menu with no selection.
    desktop.update(&mut cx, |d, cx| {
        d.show_menu(
            point(px(24.), px(80.)),
            menu::Subject::Project("project".into()),
        );
        cx.notify();
    });

    // When navigating backwards, then forwards.
    cx.simulate_keystrokes("up");
    desktop.read_with(&cx, |d, _| {
        assert_eq!(d.menu.as_ref().unwrap().selected, Some(Key::DeleteProject))
    });
    cx.simulate_keystrokes("tab");
    desktop.read_with(&cx, |d, _| {
        assert_eq!(d.menu.as_ref().unwrap().selected, Some(Key::New))
    });

    // Then Escape dismisses the menu.
    cx.simulate_keystrokes("escape");
    desktop.read_with(&cx, |d, _| assert!(d.menu.is_none()));
}

#[gpui::test]
fn settings_escape_returns_one_level_at_a_time(cx: &mut TestAppContext) {
    let (desktop, mut cx) = desktop(cx);
    // Given the mode dropdown in General settings.
    cx.simulate_keystrokes("secondary-,");
    cx.simulate_keystrokes("down enter down enter");
    desktop.read_with(&cx, |d, _| {
        assert_eq!(d.preferences.dropdown, Some(Dropdown::Mode))
    });

    // When the user moves to another mode and cancels.
    cx.simulate_keystrokes("down escape");

    // Then the default is unchanged and each Escape returns one level.
    desktop.read_with(&cx, |d, cx| {
        assert_eq!(d.preferences.dropdown, None);
        assert_eq!(d.preferences.section, Some(Section::General));
        assert_eq!(d.preferences.cursor, Some(0));
        assert_eq!(cx.global::<runtime::preferences::General>().mode, None);
    });
    cx.simulate_keystrokes("escape");
    desktop.read_with(&cx, |d, _| {
        assert!(d.preferences.open);
        assert_eq!(d.preferences.section, None);
        assert_eq!(d.preferences.cursor, Some(0));
    });
    cx.simulate_keystrokes("escape");
    desktop.read_with(&cx, |d, _| assert!(!d.preferences.open));
}
