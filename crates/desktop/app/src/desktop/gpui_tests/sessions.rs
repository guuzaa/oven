use super::*;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};

fn cached_chat(cx: &mut TestAppContext) -> (Ui, ChatId, std::path::PathBuf) {
    let root = std::env::current_dir().unwrap();
    let dir = oven_app::dirs::sessions_dir().unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("saved.jsonl");
    // Match the session writer, including verbatim Windows paths.
    let canonical = oven_app::session::canonical_root(&root);
    let meta = serde_json::json!({
        "type": "session_meta", "root": canonical, "working_dir": canonical,
        "created_at": 1, "format_version": 3, "title": "original"
    });
    let user = serde_json::json!({"type":"message","role":"user","timestamp":2,"content":[{"type":"text","text":"hi"}]});
    std::fs::write(&path, format!("{meta}\n{user}\n")).unwrap();
    let mut ui = Ui::new(cx);
    let id = ui.step(|d, _, cx| {
        d.workers = Arc::new(Workers::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        ));
        let id = d.active.unwrap();
        let chat = d.chats.get_mut(&id).unwrap();
        chat.root = root;
        chat.frame.levels.session.id = Some("saved".into());
        chat.frame.levels.session.title = Some("original".into());
        chat.visible = Some(watch::channel(false).0);
        fixture::add_chat(d, cx);
        id
    });
    (ui, id, path)
}

fn wait_for(ui: &mut Ui, done: impl Fn(&Desktop) -> bool) {
    let start = Instant::now();
    // GPUI checks that its futures are awakened on the test thread.
    let workers = ui.step(|d, _, _| d.workers.clone());
    loop {
        workers.rt.block_on(tokio::task::yield_now());
        ui.cx.run_until_parked();
        if ui.step(|d, _, _| done(d)) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "worker did not reply"
        );
    }
}

#[gpui::test]
fn hidden_rename_obeys_writer_lock_and_updates_cached_title(cx: &mut TestAppContext) {
    if !runtime::tests::in_test_home(
        "desktop::gpui_tests::sessions::hidden_rename_obeys_writer_lock_and_updates_cached_title",
    ) {
        return;
    }
    let (mut ui, id, path) = cached_chat(cx);
    let (sender, mut requests) = mpsc::unbounded_channel();
    let (visible, _visibility) = watch::channel(false);
    let lock = std::fs::File::create(path.with_extension("lock")).unwrap();
    lock.try_lock().unwrap();
    ui.step(|d, _, cx| {
        let chat = d.chats.get_mut(&id).unwrap();
        chat.visible = Some(visible);
        chat.rename = Some(sender);
        d.save_title("saved".into(), "denied".into(), cx);
    });
    assert!(
        requests.try_recv().is_err(),
        "rename sent to a sleeping worker"
    );
    wait_for(&mut ui, |d| d.error.is_some());
    assert!(std::fs::read_to_string(&path).unwrap().contains("original"));
    drop(lock);
    ui.step(|d, _, cx| {
        d.error = None;
        d.save_title("saved".into(), "new title".into(), cx);
    });
    wait_for(&mut ui, |d| d.chats[&id].title(d.lang) == "new title");
    assert!(std::fs::read_to_string(path).unwrap().contains("new title"));
    ui.step(|d, _, _| {
        assert_ne!(d.active, Some(id));
        assert!(d.error.is_none());
    });
}

#[gpui::test]
fn reopening_closed_chat_retries_after_failure_without_losing_draft(cx: &mut TestAppContext) {
    if !runtime::tests::in_test_home(
        "desktop::gpui_tests::sessions::reopening_closed_chat_retries_after_failure_without_losing_draft",
    ) {
        return;
    }
    let (mut ui, id, _) = cached_chat(cx);
    let root = std::env::current_dir().unwrap();
    ui.step(|d, _, cx| {
        let chat = d.chats.get_mut(&id).unwrap();
        chat.root = root.join("missing");
        chat.frame.levels.session.read_only = true;
        chat.composer
            .draft
            .update(cx, |field, cx| field.set("keep me".into(), cx));
        d.activate(id, cx);
    });
    wait_for(&mut ui, |d| d.chats[&id].error().is_some());
    let other = ui.step(|d, _, cx| {
        d.chats.get_mut(&id).unwrap().root = root.clone();
        d.open(root, Some("saved".into()), cx);
        assert!(d.chats[&id].reconnecting);
        d.activate(id, cx);
        assert!(!d.chats[&id].idle());
        let other = *d.chats.keys().find(|i| **i != id).unwrap();
        d.activate(other, cx);
        other
    });
    wait_for(&mut ui, |d| !d.chats[&id].tx.is_closed());
    ui.step(|d, _, cx| {
        assert_eq!(d.active, Some(other));
        assert!(d.chats[&id].detached());
        d.activate(id, cx);
        let chat = &d.chats[&id];
        assert!(!chat.detached());
        assert_eq!(chat.error(), None);
        assert!(!chat.read_only());
        assert_eq!(chat.frame.levels.session.id.as_deref(), Some("saved"));
        assert_eq!(chat.composer.draft.read(cx).text, "keep me");
        assert_eq!(d.active, Some(id));
        assert_eq!(d.chats.len(), 2);
    });
}
