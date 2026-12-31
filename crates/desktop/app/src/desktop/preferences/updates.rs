use super::{Desktop, General, Key, Section, runtime};
use gpui::{Context, Window};
use runtime::update::{Package, Update};
use std::time::Duration;

const CHECK_INTERVAL: Duration = Duration::from_hours(6);

impl Desktop {
    fn showing_about(&self) -> bool {
        self.preferences.open && self.preferences.section == Some(Section::About)
    }

    pub(in crate::desktop) fn toggle_auto_updates(&mut self, cx: &mut Context<Self>) {
        let mut general = cx.global::<General>().clone();
        general.auto_download_updates = !general.auto_download_updates;
        self.apply_general(general, cx);
        self.schedule_updates(cx);
    }

    pub(in crate::desktop) fn schedule_updates(&mut self, cx: &mut Context<Self>) {
        if !cx.global::<General>().auto_download_updates {
            self.preferences.update_timer = None;
            return;
        }
        self.auto_update(cx);
        self.preferences.update_timer = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(CHECK_INTERVAL).await;
                if view.update(cx, Self::auto_update).is_err() {
                    break;
                }
            }
        }));
    }

    fn auto_update(&mut self, cx: &mut Context<Self>) {
        match &self.preferences.update {
            Update::Ready(_) => {}
            Update::Available(package) => self.download_update(package.clone(), None, cx),
            _ => self.check_updates(cx),
        }
    }

    pub(in crate::desktop) fn check_updates(&mut self, cx: &mut Context<Self>) {
        if self.preferences.update.busy() {
            return;
        }
        let previous = std::mem::replace(&mut self.preferences.update, Update::Checking);
        cx.notify();
        Self::on_result(
            self.workers.read(runtime::update::check()),
            cx,
            move |s, result, cx| {
                s.preferences.update = match (result, previous) {
                    (Err(_), ready @ Update::Ready(_)) => ready,
                    (result, _) => result.unwrap_or(Update::Failed),
                };
                if cx.global::<General>().auto_download_updates
                    && let Update::Available(package) = &s.preferences.update
                {
                    s.download_update(package.clone(), None, cx);
                }
            },
        );
    }

    pub(in crate::desktop) fn activate_update(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match &self.preferences.update {
            Update::Available(package) => self.download_update(package.clone(), Some(w), cx),
            Update::Ready(_) => self.prompt_update(w, cx),
            _ => self.check_updates(cx),
        }
    }

    fn download_update(
        &mut self,
        package: Package,
        prompt_window: Option<&Window>,
        cx: &mut Context<Self>,
    ) {
        self.preferences.update = Update::Downloading(0);
        cx.notify();
        let (tx, rx) = tokio::sync::watch::channel(0);
        Self::watch(rx, cx, |s, percent, cx| {
            if let Update::Downloading(value) = &mut s.preferences.update {
                *value = percent;
                let sidebar = !s.in_settings() && (s.sidebar.open || s.active.is_none());
                if s.showing_about() || sidebar {
                    cx.notify();
                }
            }
        });
        let download = self.workers.read(package.download(tx));
        let result = async move {
            match download.await {
                Ok(Ok(ready)) => Update::Ready(ready),
                _ => Update::DownloadFailed,
            }
        };
        if let Some(w) = prompt_window {
            cx.spawn_in(w, async move |view, cx| {
                let update = result.await;
                let _ = view.update_in(cx, |s, w, cx| {
                    s.preferences.update = update;
                    s.prompt_update(w, cx);
                    cx.notify();
                });
            })
            .detach();
        } else {
            Self::on_task(result, cx, |s, update, _| s.preferences.update = update);
        }
    }

    pub(in crate::desktop) fn has_active_work(&self) -> bool {
        self.navigation.loading() || self.sidebar.has_active_sessions(&self.sessions)
    }

    fn update_blocker(&self, cx: &Context<Self>) -> Option<Key> {
        if !self.unsaved_changes(cx).is_empty() {
            Some(Key::SaveBeforeUpdate)
        } else if self.has_active_work() {
            Some(Key::FinishBeforeUpdate)
        } else {
            None
        }
    }

    fn prompt_update(&self, w: &mut Window, cx: &mut Context<Self>) {
        let Update::Ready(ready) = &self.preferences.update else {
            return;
        };
        if w.has_active_prompt() {
            return;
        }
        if let Some(reason) = self.update_blocker(cx) {
            drop(w.prompt(
                gpui::PromptLevel::Info,
                self.lang.get(Key::UpdateReady),
                Some(self.lang.get(reason)),
                &[gpui::PromptButton::new(self.lang.get(Key::CancelDelete))],
                cx,
            ));
            return;
        }
        self.confirm_warning(
            Key::UpdateReady,
            &format!(
                "Oven v{}\n{}",
                ready.package.version,
                self.lang.get(Key::RestartDetail)
            ),
            Key::RestartUpdate,
            w,
            cx,
            |s, w, cx| {
                if !matches!(s.preferences.update, Update::Ready(_)) {
                    return;
                }
                if s.update_blocker(cx).is_some() {
                    s.prompt_update(w, cx);
                    return;
                }
                let Update::Ready(ready) =
                    std::mem::replace(&mut s.preferences.update, Update::Installing)
                else {
                    return;
                };
                cx.notify();
                let job = s.workers.read(ready.clone().prepare());
                Self::on_result(job, cx, |s, result, cx| {
                    // Verification can take several seconds. A new task or edit
                    // keeps the download available for the next explicit retry.
                    if let Some(reason) = s.update_blocker(cx) {
                        s.preferences.update = Update::Ready(ready);
                        s.error.get_or_insert(reason.into());
                        return;
                    }
                    if result.and_then(|start| start()).is_ok() {
                        s.quit(cx);
                        return;
                    }
                    s.preferences.update = Update::InstallFailed;
                    if !s.showing_about() {
                        s.error.get_or_insert(Key::InstallFailed.into());
                    }
                });
            },
        );
    }
}
