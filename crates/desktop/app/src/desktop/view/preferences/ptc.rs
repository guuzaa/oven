use super::*;
use crate::desktop::preferences::ConfigForm;
use oven_app::{
    PtcIsolation,
    ptc::{Isolation, Preference},
};
use std::rc::Rc;

impl ConfigForm {
    fn windows_ptc(&self) -> bool {
        #[cfg(test)]
        if self.preview_windows_ptc {
            return true;
        }
        cfg!(windows)
    }
}

#[derive(Clone)]
struct Change {
    controller: Option<(LocalSessionId, u64)>,
    preference: Rc<Preference>,
    target: Isolation,
}

impl Change {
    fn current(&self, desktop: &Desktop) -> bool {
        let prefs = &desktop.preferences;
        self.controller == desktop.ptc_controller()
            && !desktop.active_session().is_some_and(Session::read_only)
            && desktop.project_review.is_none()
            && prefs.open
            && !prefs.busy
            && prefs.section == Some(Section::Config)
            && prefs.config.as_ref().is_some_and(|form| {
                (self.target != Isolation::Process || form.windows_ptc())
                    && form
                        .ptc
                        .as_ref()
                        .is_some_and(|p| Rc::ptr_eq(p, &self.preference))
            })
            && self.target != self.preference.isolation()
    }
}

impl Desktop {
    fn ptc_controller(&self) -> Option<(LocalSessionId, u64)> {
        let id = self.active?;
        Some((
            id,
            self.sessions[&id].frame.levels.permissions.controller_epoch,
        ))
    }

    fn change_ptc(&mut self, change: Change, w: &mut Window, cx: &mut Context<Self>) {
        if !change.current(self) {
            return;
        }
        if change.target == Isolation::Process {
            self.confirm_warning(
                Key::PtcConfirm,
                self.lang.get(Key::PtcConsent),
                Key::PtcAllow,
                w,
                cx,
                move |s, _, cx| s.save_ptc(&change, cx),
            );
        } else {
            self.save_ptc(&change, cx);
        }
    }

    fn save_ptc(&mut self, change: &Change, cx: &mut Context<Self>) {
        if !change.current(self) {
            return;
        }
        let previous = (*change.preference).clone();
        let target = change.target;
        let job = self.workers.background(async move {
            tokio::task::spawn_blocking(move || runtime::settings::save_ptc(&previous, target))
                .await
                .unwrap_or(Err(Key::ConfigFailed))
        });
        self.preferences.busy = true;
        self.preferences.status = None;
        cx.notify();
        Self::on_config(job, cx, |s, result, _| {
            let p = &mut s.preferences;
            p.busy = false;
            p.status = Some(match result {
                Ok(saved) => {
                    // Never replace unrelated, potentially dirty fields.
                    if let Some(form) = &mut p.config {
                        form.ptc = Some(Rc::new(saved));
                    }
                    Key::PtcSaved
                }
                Err(error) => error,
            });
        });
    }

    pub(super) fn ptc_settings(&self, form: &ConfigForm, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut body = column()
            .debug_selector(|| "ptc-isolation".into())
            .mt_4()
            .gap_2()
            .flex_shrink_0()
            .child(self.group_title(Key::PtcIsolation));
        if let Some(session) = self.active_session() {
            let active = session.frame.modes.contains(&AgentMode::Ptc);
            let status = match (active, session.frame.levels.ptc_isolation) {
                (true, Some(PtcIsolation::Process)) => Key::PtcActiveProcess,
                (true, Some(PtcIsolation::System)) => Key::PtcActiveSystem,
                _ => Key::PtcInactive,
            };
            body = body.child(
                self.settings_hint(status)
                    .debug_selector(move || format!("ptc-current-{status:?}")),
            );
        }
        let Some(preference) = &form.ptc else {
            return body.child(self.settings_hint(Key::PtcStorage));
        };
        let saved = preference.isolation();
        let process = saved == Isolation::Process;
        let windows = form.windows_ptc();
        let change = |target| Change {
            controller: self.ptc_controller(),
            preference: preference.clone(),
            target,
        };
        let option = |id: &'static str, title, target| {
            let change = change(target);
            self.config_button(id, t.segment(id, self.t(title), saved == target), cx)
                .on_click(cx.listener(move |s, _, w, cx| s.change_ptc(change.clone(), w, cx)))
        };
        let mut settings = column()
            .px(px(ROW_INSET))
            .py_3()
            .gap_2()
            .child(self.settings_hint(Key::PtcScope));
        if self.active_session().is_some_and(Session::read_only) {
            return body.child(self.settings_hint(Key::PtcObserver));
        }
        settings = settings.child(
            bar().child(
                t.segmented()
                    .child(option("ptc-auto", Key::PtcAuto, Isolation::Auto))
                    .child(option(
                        "ptc-required",
                        Key::PtcRequired,
                        Isolation::Required,
                    )),
            ),
        );
        if windows || process {
            let (id, title, target) = if process {
                ("ptc-revoke", Key::PtcRevoke, Isolation::Required)
            } else {
                ("ptc-compatibility", Key::PtcReview, Isolation::Process)
            };
            let change = change(target);
            settings = settings
                .child(self.settings_hint(if process {
                    Key::PtcAllowed
                } else {
                    Key::PtcProcess
                }))
                .child(
                    bar().child(
                        self.config_button(id, t.button(id, self.t(title), false), cx)
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.change_ptc(change.clone(), w, cx)),
                            ),
                    ),
                );
        }
        body.child(self.settings_card([settings]))
    }
}
