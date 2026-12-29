use super::{Arc, TestAppContext, Ui, Workers, fixture};
use crate::runtime::{Preference, drafts::Job, tests::in_test_home};
use oven_store::drafts::Key;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

#[gpui::test]
fn unread_draft_is_preserved_across_eviction_and_first_save(cx: &mut TestAppContext) {
    if !in_test_home(
        "desktop::gpui_tests::draft_recovery::unread_draft_is_preserved_across_eviction_and_first_save",
    ) {
        return;
    }
    let mut ui = Ui::new(cx);
    let home = oven_app::dirs::config_home().unwrap();
    let old = Key {
        root: home.join("project"),
        session: None,
        origin: None,
    };
    let new = Key {
        session: Some("fresh".into()),
        ..old.clone()
    };
    // A newer client wrote a draft with an attachment type we cannot read.
    let original = br#"[{"Unknown":"unread"}]"#;
    old.save(&home, Some(original)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let workers = Arc::new(Workers::new(rt));
    let load = |key: &Key| {
        let (send, reply) = oneshot::channel();
        workers
            .rt
            .block_on(workers.save(Preference::Draft(Job::Load(key.clone(), send))))
            .unwrap()
            .unwrap();
        workers.rt.block_on(reply).unwrap()
    };
    let flush = |ui: &mut Ui| {
        ui.cx.run_until_parked();
        ui.cx.executor().advance_clock(Duration::from_millis(400));
        ui.cx.run_until_parked();
        workers
            .rt
            .block_on(workers.save(Preference::Flush))
            .unwrap()
            .unwrap();
        ui.cx.run_until_parked();
        assert_eq!(
            old.load(&home).unwrap().payload.as_deref(),
            Some(original.as_slice())
        );
    };
    let recovery = load(&old);
    assert!(matches!(&recovery, Err(e) if e.kind() == std::io::ErrorKind::InvalidData));
    let (tx, _commands) = mpsc::unbounded_channel();
    let id = ui.step(|d, _, cx| {
        d.workers = workers.clone();
        let id = d.active.unwrap();
        d.observe_composer(id, cx);
        let s = d.sessions.get_mut(&id).unwrap();
        s.root = old.root.clone();
        s.tx = tx.clone();
        s.restore_draft(old.clone(), recovery.ok(), d.theme, cx);
        id
    });
    ui.cx.simulate_input("replacement");
    ui.step(|d, _, cx| {
        for i in 0..6 {
            let previous = d.active;
            let next = fixture::add_session(d, cx);
            let s = d.sessions.get_mut(&next).unwrap();
            s.tx = tx.clone();
            s.frame.levels.session.id = Some(format!("other-{i}"));
            s.frame.levels.session.persisted = true;
            d.active = previous;
            d.activate(next, cx);
        }
        assert_eq!(d.sessions.len(), 5);
        assert_ne!(d.active, Some(id));
    });
    flush(&mut ui);
    ui.step(|d, _, cx| {
        d.activate(id, cx);
        assert_eq!(d.active, Some(id));
        let s = &d.sessions[&id];
        assert_eq!(s.composer.draft.read(cx).text, "replacement");
        assert!(s.draft_unsaved(cx));
    });
    ui.cx.simulate_keystrokes("secondary-a backspace");
    ui.session(|s, _, cx| assert!(s.composer.draft.read(cx).text.is_empty()));
    flush(&mut ui);
    ui.cx.simulate_input("replacement");
    ui.step(|d, _, cx| {
        let mut frame = d.sessions[&id].frame.clone();
        frame.levels.session.id = new.session.clone();
        frame.levels.session.persisted = true;
        d.apply_frame(id, frame, cx);
    });
    flush(&mut ui);
    let restored = load(&new).unwrap();
    assert_eq!(restored.data.text, "replacement");
    ui.step(|d, _, cx| {
        d.sessions
            .get_mut(&id)
            .unwrap()
            .restore_draft(new.clone(), Some(restored), d.theme, cx)
    });
    ui.cx.simulate_keystrokes("secondary-a");
    ui.cx.simulate_input("edited");
    flush(&mut ui);
    assert_eq!(load(&new).unwrap().data.text, "edited");
    ui.session(|s, _, cx| assert!(!s.draft_unsaved(cx)));
}
