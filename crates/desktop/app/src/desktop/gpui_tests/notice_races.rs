use super::{TestAppContext, Ui, fixture::add_session};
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
