use super::{
    Key, Panel, TestAppContext, Ui,
    fixture::{add_session, state},
};
use crate::i18n::Caption;
use crate::model::Projection;
use gpui::{point, px};
use oven_app::AppEventKind;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[gpui::test]
fn delayed_notice_clicks_do_not_open_another_message_or_session(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        let first = d.active.unwrap();
        let now = Instant::now();
        let older = now - Duration::from_millis(10);
        let expired = now - Duration::from_secs(120);
        let message = "Plugin updates pending (1)\n/plugins inspect second";
        let notice = |at| Some((message.to_owned(), at));
        d.sessions.get_mut(&first).unwrap().frame.notice = notice(older);
        assert!(d.active_session().unwrap().notice_details().is_some());
        d.sessions.get_mut(&first).unwrap().frame.notice = notice(now);
        assert!(!d.open_notice_details(Some((first, older)), cx));
        let second = add_session(d, cx);
        d.sessions.get_mut(&second).unwrap().frame.notice = notice(now);
        assert!(!d.open_notice_details(Some((first, now)), cx));
        assert!(d.text_preview.is_none());
        d.sessions.get_mut(&second).unwrap().frame.notice = notice(expired);
        assert!(!d.open_notice_details(None, cx));
        d.sessions.get_mut(&second).unwrap().frame.notice = notice(now);
        assert!(d.open_notice_details(Some((second, now)), cx));
        assert_eq!(&*d.text_preview.as_ref().unwrap().text, message);
        assert!(d.sessions[&second].notice().is_none());
        assert!(d.sessions[&first].notice().is_some());
    });
}

#[gpui::test]
fn notice_shortcut_in_the_provider_dialog_returns_to_the_dialog(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(crate::minimum_size());
    ui.step(|d, _, cx| {
        d.show_settings(cx);
        d.open_panel(Panel::Providers, cx);
        let c = d.active_session_mut().unwrap();
        c.frame.notice = Some((
            "Plugin updates pending (1)\n/plugins inspect sample".into(),
            Instant::now(),
        ));
    });
    assert!(ui.cx.debug_bounds("notice-details").is_some());
    let toast = ui.cx.debug_bounds("global-toast").unwrap();
    let dialog = ui.cx.debug_bounds("settings-dialog").unwrap();
    assert!(toast.top() > px(0.) && toast.bottom() < dialog.top());
    assert!(dialog.bottom() <= crate::minimum_size().height);
    ui.cx.simulate_keystrokes("f6");
    assert!(ui.cx.debug_bounds("text-preview").is_some());
    ui.cx.simulate_keystrokes("escape");
    assert_eq!(ui.cx.debug_bounds("settings-dialog").unwrap(), dialog);
    ui.step(|d, w, cx| {
        assert!(d.text_preview.is_none());
        assert!(d.in_settings());
        let c = d.active_session().unwrap();
        assert!(c.panel() == Panel::Providers);
        assert!(c.provider_filter.read(cx).focus.is_focused(w));
    });
}

fn click(ui: &mut Ui, selector: &'static str) {
    let bounds = ui
        .cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    ui.cx.simulate_click(bounds.center(), Default::default());
}

#[gpui::test]
fn dismissing_a_local_error_reveals_the_unread_session_error(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|c, _, _| c.local_error(Key::DraftSaveFailed));
    ui.step(|d, _, cx| {
        let id = d.active.unwrap();
        let mut frame = d.sessions[&id].frame.clone();
        frame.error = Some(Arc::new(Key::CredentialRejected.into()));
        d.apply_frame(id, frame, cx);
    });
    ui.session(|c, _, _| assert_eq!(c.error(), Some(&Key::DraftSaveFailed.into())));
    click(&mut ui, "dismiss-error");
    ui.session(|c, _, _| assert_eq!(c.error(), Some(&Key::CredentialRejected.into())));
    assert!(ui.cx.debug_bounds("view-details").is_none());
    click(&mut ui, "dismiss-error");
    assert!(ui.cx.debug_bounds("global-toast").is_none());
}

#[gpui::test]
fn notice_time_counts_only_while_visible(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        let id = d.active.unwrap();
        let mut frame = d.sessions[&id].frame.clone();
        frame.error = Some(Arc::new(Key::DraftSaveFailed.into()));
        frame.push_notice("Plugin updates pending (1)\n/plugins inspect sample".into());
        d.apply_frame(id, frame, cx);
    });
    ui.advance_frame(6000);
    ui.cx.simulate_keystrokes("f6");
    assert!(ui.cx.debug_bounds("text-preview").is_none());
    click(&mut ui, "dismiss-error");
    assert!(ui.cx.debug_bounds("notice-details").is_some());
    ui.advance_frame(1500);
    ui.step(|d, _, cx| d.show_settings(cx));
    ui.advance_frame(5000);
    assert!(ui.cx.debug_bounds("notice-details").is_none());
    ui.cx.simulate_keystrokes("f6");
    assert!(ui.cx.debug_bounds("text-preview").is_none());
    ui.cx.simulate_keystrokes("escape");
    ui.advance_frame(2100);
    assert!(ui.cx.debug_bounds("notice-details").is_some());
    ui.advance_frame(600);
    assert!(ui.cx.debug_bounds("notice-details").is_none());
}

#[gpui::test]
fn coalesced_notices_keep_instructions_and_expire_permissions_on_time(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let first = "Plugin updates pending (1)\n/plugins inspect example";
    let second = "Another notification\nsecond line";
    ui.step(|d, _, cx| {
        let id = d.active.unwrap();
        let mut projection = Projection::new(state(), None);
        for text in [
            first,
            "planning on",
            second,
            "Permissions Workspace\nDetails",
        ] {
            projection.event(&AppEventKind::Notification { text: text.into() });
        }
        d.apply_frame(id, projection.snapshot(), cx);
    });
    assert!(ui.cx.debug_bounds("permission-report").is_some());
    ui.session(|c, _, _| c.local_error(Key::DraftSaveFailed));
    ui.advance_frame(21_000);
    click(&mut ui, "dismiss-error");
    assert!(ui.cx.debug_bounds("permission-report").is_none());
    ui.cx.simulate_keystrokes("f6");
    ui.step(|d, _, _| assert_eq!(&*d.text_preview.as_ref().unwrap().text, first));
    assert!(ui.cx.debug_bounds("detail-summary").is_some());
    ui.advance_frame(6000);
    ui.cx.simulate_keystrokes("escape");
    click(&mut ui, "notice-details");
    ui.step(|d, _, _| assert_eq!(&*d.text_preview.as_ref().unwrap().text, second));
    assert!(ui.cx.debug_bounds("detail-summary").is_none());
    ui.cx.simulate_keystrokes("escape");
    ui.session(|c, _, _| assert!(c.notice().is_none()));
}

#[test]
fn a_burst_keeps_only_the_last_four_small_instructions_and_the_latest_status() {
    let mut frame = Projection::new(state(), None).snapshot();
    for index in 0..6 {
        frame.push_notice(format!("Update {index}\ninspect {index}"));
    }
    let snapshot = frame.clone();
    frame.push_notice("x".repeat(64 * 1024 + 1));
    frame.push_notice("planning on".into());
    let mut read = None;
    for index in 2..6 {
        let (text, at) = frame.earlier_notices.next(read).unwrap();
        assert_eq!(text, format!("Update {index}\ninspect {index}"));
        read = Some(at);
    }
    assert!(frame.earlier_notices.next(read).is_none());
    assert_eq!(frame.notice.unwrap().0, "planning on");
    assert_eq!(
        snapshot.earlier_notices.next(None).unwrap().0,
        "Update 1\ninspect 1"
    );
}

#[gpui::test]
fn error_details_copy_the_original_and_return_to_the_same_error(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(crate::minimum_size());
    let detail = "Could not read history.jsonl\n  caused by: path not found\n";
    ui.step(|d, _, cx| {
        d.open_failed(
            Caption::Diagnostic(Key::SessionOpenFailed, detail.into()),
            Default::default(),
        );
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("old".into()));
    });
    click(&mut ui, "view-details");
    assert!(ui.cx.debug_bounds("global-toast").is_none());
    assert!(ui.cx.debug_bounds("detail-summary").is_some());
    assert!(ui.cx.debug_bounds("copy-preview").unwrap().size.width >= px(84.));
    assert!(ui.cx.debug_bounds("close-preview").unwrap().size.width >= px(30.));
    ui.cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    });
    assert_eq!(
        ui.cx.read_from_clipboard().unwrap().text().as_deref(),
        Some(detail)
    );
    ui.step(|_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("old".into())));
    ui.cx.dispatch_action(crate::desktop::commands::CopyText);
    assert_eq!(
        ui.cx.read_from_clipboard().unwrap().text().as_deref(),
        Some(detail)
    );
    ui.cx.simulate_keystrokes("tab enter");
    assert!(ui.cx.debug_bounds("copied-toast").is_some());
    assert!(ui.cx.debug_bounds("text-preview").is_some());
    ui.cx.simulate_keystrokes("tab space");
    assert!(ui.cx.debug_bounds("text-preview").is_none());
    assert!(ui.cx.debug_bounds("retry-open").is_some());
    click(&mut ui, "view-details");
    ui.cx
        .simulate_click(point(px(14.), px(198.)), Default::default());
    assert!(ui.cx.debug_bounds("text-preview").is_none());
    assert!(ui.cx.debug_bounds("retry-open").is_some());
    ui.step(|d, _, _| d.error = None);
    let notice = "Plugin updates pending (2)\n/plugins inspect example\n/plugins inspect demo";
    ui.session(|c, _, _| c.frame.push_notice(notice.into()));
    ui.cx.simulate_keystrokes("f6");
    click(&mut ui, "copy-preview");
    assert_eq!(
        ui.cx.read_from_clipboard().unwrap().text().as_deref(),
        Some(notice)
    );
    ui.cx.simulate_keystrokes("escape");
    assert!(ui.cx.debug_bounds("notice-details").is_none());
    ui.session(|c, w, cx| assert!(c.composer.draft.read(cx).focus.is_focused(w)));
}

#[gpui::test]
fn expired_details_do_not_return_when_a_snapshot_repeats_them(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let message = "Plugin updates pending (1)\n/plugins inspect first";
    let mut projection = Projection::new(state(), None);
    let id = ui.step(|d, _, _| d.active.unwrap());
    projection.event(&AppEventKind::Notification {
        text: message.into(),
    });
    ui.step(|d, _, cx| d.apply_frame(id, projection.snapshot(), cx));
    ui.advance_frame(4100);
    assert!(ui.cx.debug_bounds("notice-details").is_none());
    projection.event(&AppEventKind::Notification {
        text: "planning on".into(),
    });
    projection.event(&AppEventKind::Notification {
        text: "planning off".into(),
    });
    ui.step(|d, _, cx| d.apply_frame(id, projection.snapshot(), cx));
    ui.session(|c, _, _| assert_eq!(c.notice(), Some("planning off")));
    click(&mut ui, "dismiss-notice");
    ui.step(|d, _, cx| d.apply_frame(id, projection.snapshot(), cx));
    assert!(ui.cx.debug_bounds("global-toast").is_none());
    // An identical message received later is a new occurrence.
    projection.event(&AppEventKind::Notification {
        text: message.into(),
    });
    ui.step(|d, _, cx| d.apply_frame(id, projection.snapshot(), cx));
    assert!(ui.cx.debug_bounds("notice-details").is_some());
}

#[gpui::test]
fn switching_sessions_pauses_the_visible_budget(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (first, second, _receiver) = ui.step(|d, _, cx| {
        let first = d.active.unwrap();
        let second = add_session(d, cx);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        d.sessions.get_mut(&first).unwrap().tx = tx.clone();
        d.sessions.get_mut(&second).unwrap().tx = tx;
        d.sessions
            .get_mut(&second)
            .unwrap()
            .frame
            .push_notice("notice\ninstructions".into());
        (first, second, rx)
    });
    ui.advance_frame(1100);
    ui.step(|d, _, cx| d.set_active(Some(first), cx));
    ui.advance_frame(7000);
    assert!(ui.cx.debug_bounds("notice-details").is_none());
    ui.step(|d, _, cx| d.set_active(Some(second), cx));
    ui.advance_frame(2500);
    assert!(ui.cx.debug_bounds("notice-details").is_some());
    ui.advance_frame(600);
    assert!(ui.cx.debug_bounds("notice-details").is_none());
}
