use super::{Desktop, General, Key, Locale};
use crate::runtime::preferences;
use gpui::{Context, PromptButton, PromptLevel, Window};
use std::cell::Cell;

#[derive(Clone, Copy, Default)]
enum Quit {
    #[default]
    Idle,
    Prompt,
    Stopping(Locale),
}

// GPUI's has_active_prompt doesn't include native Windows dialogs. Keep the
// request alive through notification cleanup and the end of the event loop.
thread_local! {
    static QUIT: Cell<Quit> = const { Cell::new(Quit::Idle) };
}

pub(super) fn take_stop_request() -> Option<Locale> {
    match QUIT.take() {
        Quit::Stopping(lang) => Some(lang),
        _ => None,
    }
}

impl Desktop {
    pub(super) fn confirm_stop(&self, w: &mut Window, cx: &mut Context<Self>) {
        if w.has_active_prompt() || !matches!(QUIT.get(), Quit::Idle) {
            return;
        }
        self.request_stop(false, w, cx);
    }

    fn request_stop(&self, confirmed: bool, w: &mut Window, cx: &mut Context<Self>) {
        let changes = self.unsaved_changes(cx);
        let blocked = !changes.is_empty() || self.has_active_work();
        if !blocked && (confirmed || cx.global::<General>().windows_quit_confirmed) {
            QUIT.set(Quit::Stopping(self.lang));
            if confirmed && let Err(error) = preferences::remember_quit_confirmation() {
                eprintln!("Failed to save quit confirmation: {error}");
            }
            self.quit(cx);
            return;
        }

        QUIT.set(Quit::Prompt);
        cx.activate(true);
        w.activate_window();
        let label = self.lang.get(Key::MenuQuit);
        let cancel = PromptButton::cancel(self.lang.get(Key::CancelDelete));
        let answer = if blocked {
            let mut detail = self.lang.get(Key::FinishBeforeStop).to_owned();
            for change in changes {
                detail.push('\n');
                detail.push_str(&change);
            }
            w.prompt(PromptLevel::Info, label, Some(&detail), &[cancel], cx)
        } else {
            w.prompt(
                PromptLevel::Warning,
                label,
                Some(self.lang.get(Key::PauseScheduling)),
                &[cancel, PromptButton::new(label)],
                cx,
            )
        };
        cx.spawn_in(w, async move |view, cx| {
            let answer = answer.await;
            QUIT.set(Quit::Idle);
            if !blocked && matches!(answer, Ok(1)) {
                // A draft or a running task may have appeared while the dialog was open.
                let _ = view.update_in(cx, |s, w, cx| s.request_stop(true, w, cx));
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{General, Key, Locale, preferences, take_stop_request};
    use crate::{desktop::gpui_tests::fixture::Ui, runtime::tests::in_test_home};
    use gpui::TestAppContext;

    #[gpui::test]
    fn quit_warning_is_remembered_only_after_confirmation(cx: &mut TestAppContext) {
        if !in_test_home(
            "desktop::window::quit::tests::quit_warning_is_remembered_only_after_confirmation",
        ) {
            return;
        }
        let mut ui = Ui::new(cx);
        let request = |ui: &mut Ui| ui.step(|d, w, cx| d.confirm_stop(w, cx));
        request(&mut ui);
        request(&mut ui);
        assert_eq!(
            ui.cx.pending_prompt().unwrap().1,
            Locale::En.get(Key::PauseScheduling)
        );
        ui.cx.simulate_prompt_answer("Cancel");
        ui.cx.run_until_parked();
        assert!(!ui.cx.has_pending_prompt());
        assert_eq!(take_stop_request(), None);
        assert!(!preferences::load().1.windows_quit_confirmed);

        request(&mut ui);
        ui.cx.simulate_prompt_answer(Locale::En.get(Key::MenuQuit));
        ui.cx.run_until_parked();
        assert_eq!(take_stop_request(), Some(Locale::En));
        let saved = preferences::load().1;
        assert!(saved.windows_quit_confirmed);
        ui.step(|d, w, cx| {
            cx.set_global(saved);
            d.confirm_stop(w, cx);
        });
        assert!(!ui.cx.has_pending_prompt());
        assert_eq!(take_stop_request(), Some(Locale::En));
    }

    #[gpui::test]
    fn quit_protects_late_edits_and_active_work_even_after_confirmation(cx: &mut TestAppContext) {
        if !in_test_home(
            "desktop::window::quit::tests::quit_protects_late_edits_and_active_work_even_after_confirmation",
        ) {
            return;
        }
        let mut ui = Ui::new(cx);
        ui.step(|d, w, cx| d.confirm_stop(w, cx));
        ui.session(|s, _, cx| {
            s.composer
                .draft
                .update(cx, |f, cx| f.set("draft".into(), cx));
        });
        ui.cx.simulate_prompt_answer(Locale::En.get(Key::MenuQuit));
        ui.cx.run_until_parked();
        let detail = ui.cx.pending_prompt().unwrap().1;
        assert!(detail.contains(Locale::En.get(Key::FinishBeforeStop)));
        assert!(detail.contains(Locale::En.get(Key::UnsentMessage)));
        assert!(!detail.contains("draft"));
        ui.cx.simulate_prompt_answer("Cancel");
        ui.cx.run_until_parked();
        assert_eq!(take_stop_request(), None);
        assert!(!preferences::load().1.windows_quit_confirmed);

        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        ui.session(|s, _, cx| {
            s.composer
                .draft
                .update(cx, |f, cx| f.set(String::new(), cx));
            s.tx = tx;
            s.frame.awaiting_turn = true;
            cx.global_mut::<General>().windows_quit_confirmed = true;
        });
        ui.step(|d, w, cx| d.confirm_stop(w, cx));
        assert_eq!(
            ui.cx.pending_prompt().unwrap().1,
            Locale::En.get(Key::FinishBeforeStop)
        );
        ui.cx.simulate_prompt_answer("Cancel");
        ui.cx.run_until_parked();
        assert_eq!(take_stop_request(), None);
    }
}
