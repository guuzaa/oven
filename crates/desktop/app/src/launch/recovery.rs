use crate::i18n::{Key, Locale};
use crate::ui::{self, Theme, bar, column};
use anyhow::Result;
use gpui::prelude::FluentBuilder;
use gpui::{
    AppContext, AsyncApp, Bounds, Context, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, Role, StatefulInteractiveElement, Styled,
    Window, WindowBounds, WindowOptions, div, px, rgb, size,
};
use oven_client::ProtocolMismatch;
use std::env;
use tokio::sync::mpsc;

const STATUS: Key = if oven_client::wire::DEVELOPMENT {
    Key::DevelopmentServiceStatus
} else {
    Key::ReleaseServiceStatus
};

pub(super) fn interactive_error(error: anyhow::Error) -> Result<ProtocolMismatch> {
    if cfg!(test)
        || env::var_os("GPUI_HEADLESS").is_some()
        || (cfg!(target_os = "linux")
            && ["DISPLAY", "WAYLAND_DISPLAY"]
                .iter()
                .all(|name| env::var_os(name).is_none_or(|v| v.is_empty())))
    {
        return Err(error);
    }
    error
        .downcast_ref::<ProtocolMismatch>()
        .copied()
        .ok_or(error)
}

struct Recovery {
    issue: Option<ProtocolMismatch>,
    lang: Locale,
    focus: FocusHandle,
    cancel_selected: bool,
    retry: mpsc::Sender<()>,
    connecting: bool,
}

// The registration result still decides whether to create a workspace or
// forward this launch to another instance. Never start a second event loop.
pub(super) async fn show(
    issue: ProtocolMismatch,
    lang: Locale,
    mut register: impl AsyncFnMut() -> Result<bool>,
    cx: &mut AsyncApp,
) -> Result<bool> {
    let bounds = cx.update(|cx| Bounds::centered(None, size(px(540.), px(388.)), cx));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(bounds.size),
        is_minimizable: false,
        #[cfg(target_os = "linux")]
        app_id: Some(super::APP_ID.into()),
        ..Default::default()
    };
    let (retry, mut requested) = mpsc::channel(1);
    let window = cx
        .open_window(options, move |w, cx| {
            w.set_window_title("Oven");
            cx.new(|cx| {
                let focus = cx.focus_handle();
                focus.focus(w, cx);
                Recovery {
                    issue: Some(issue),
                    lang,
                    focus,
                    cancel_selected: false,
                    retry,
                    connecting: false,
                }
            })
        })
        .await?;
    cx.update(|cx| cx.activate(true));
    while requested.recv().await.is_some() {
        // Retry stays disabled until this attempt finishes. Closing the
        // window drops its only sender, even while registration is pending.
        let result = tokio::select! {
            _ = requested.recv() => return Ok(false),
            result = register() => result,
        };
        let error = match result {
            Ok(primary) => {
                let open = window.update(cx, |_, w, _| w.remove_window()).is_ok();
                return Ok(open && primary);
            }
            Err(error) => error,
        };
        eprintln!("Oven Desktop registration failed: {error:#}");
        if window
            .update(cx, |view, _, cx| {
                view.issue = error.downcast_ref().copied();
                view.connecting = false;
                cx.notify();
            })
            .is_err()
        {
            break;
        }
    }
    Ok(false)
}

impl Recovery {
    fn retry(&mut self, cx: &mut Context<Self>) {
        if !self.connecting && self.retry.try_send(()).is_ok() {
            self.connecting = true;
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if event.is_held {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => w.remove_window(),
            "enter" | "space" if self.cancel_selected => w.remove_window(),
            "enter" | "space" => self.retry(cx),
            "tab" | "left" | "right" => {
                self.cancel_selected = !self.cancel_selected;
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Render for Recovery {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::new(w.appearance());
        let lang = self.lang;
        let title = if self.issue.is_some() {
            Key::LocalProtocolMismatch
        } else {
            Key::LocalServiceRetryFailed
        };
        let mut body = column()
            .id("service-help")
            .flex_1()
            .overflow_y_scroll()
            .gap_3()
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(lang.get(title)),
            );
        if let Some(issue) = self.issue {
            body = body
                .child(
                    div()
                        .debug_selector(|| "service-protocol".into())
                        .text_color(rgb(theme.muted))
                        .child(format!(
                            "{} v{}   ·   {} v{}",
                            lang.get(Key::LocalProtocol),
                            issue.found,
                            lang.get(Key::RequiredProtocol),
                            issue.expected
                        )),
                )
                .when(issue.busy, |body| {
                    body.child(
                        div()
                            .debug_selector(|| "service-busy".into())
                            .text_color(rgb(theme.bad))
                            .child(lang.get(Key::LocalServiceBusy)),
                    )
                });
        }
        let action = if self.connecting {
            let label = lang.get(Key::LocalServiceConnecting);
            bar()
                .id("service-connecting")
                .debug_selector(|| "service-connecting".into())
                .role(Role::Status)
                .aria_label(label)
                .h(px(ui::CONTROL))
                .justify_center()
                .rounded(px(ui::RADIUS))
                .bg(rgb(theme.faint))
                .text_size(px(ui::LABEL))
                .child(label)
        } else {
            theme
                .button("service-retry", lang.get(Key::Retry), !self.cancel_selected)
                .debug_selector(|| "service-retry".into())
                .on_click(cx.listener(|s, _, _, cx| s.retry(cx)))
        };
        column()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .bg(rgb(theme.page))
            .text_color(rgb(theme.ink))
            .text_size(px(ui::BODY))
            .line_height(px(20.))
            .p_6()
            .gap_4()
            .child(
                body.child(lang.get(STATUS))
                    .when(self.issue.is_some(), |body| {
                        body.child(
                            div()
                                .debug_selector(|| "service-stop".into())
                                .child(lang.get(Key::LocalServiceStop)),
                        )
                    }),
            )
            .child(
                bar()
                    .justify_end()
                    .child(
                        theme
                            .button("service-cancel", lang.get(Key::CancelDelete), false)
                            .debug_selector(|| "service-cancel".into())
                            .when(self.cancel_selected, |b| b.bg(rgb(theme.selected)))
                            .on_click(|_, w, _| w.remove_window()),
                    )
                    .child(action.min_w(px(116.))),
            )
    }
}

#[cfg(test)]
mod tests {
    #[cfg(debug_assertions)]
    use super::Key;
    use super::{Locale, ProtocolMismatch, Recovery, interactive_error, show};
    use gpui::{TestAppContext, VisualTestContext};
    use tokio::sync::mpsc;

    const OLD: ProtocolMismatch = ProtocolMismatch {
        found: 4,
        expected: 5,
        busy: true,
    };

    #[test]
    fn noninteractive_launch_propagates_the_original_error() {
        let error = anyhow::Error::new(OLD).context("registration");
        let error = interactive_error(error).unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&OLD));
        assert_eq!(error.to_string(), "registration");
    }

    #[gpui::test]
    async fn retry_serializes_registration_and_refreshes_the_warning(cx: &mut TestAppContext) {
        let (reply, mut replies) = mpsc::unbounded_channel();
        let result = cx.spawn(|mut cx| async move {
            show(
                OLD,
                Locale::Zh,
                async || replies.recv().await.unwrap(),
                &mut cx,
            )
            .await
            .unwrap()
        });
        cx.run_until_parked();
        let window = cx.windows()[0].downcast::<Recovery>().unwrap();
        let state = |cx: &TestAppContext| {
            assert_eq!(cx.windows().len(), 1);
            window
                .read_with(cx, |s, _| (s.issue, !s.connecting))
                .unwrap()
        };
        let mut ui = VisualTestContext::from_window(window.into(), cx);
        assert_eq!(state(cx), (Some(OLD), true));
        #[cfg(debug_assertions)]
        let retry = ui.debug_bounds("service-retry").unwrap();
        ui.simulate_keystrokes("enter enter");
        assert_eq!(state(cx), (Some(OLD), false));
        #[cfg(debug_assertions)]
        {
            assert!(ui.debug_bounds("service-retry").is_none());
            assert_eq!(ui.debug_bounds("service-connecting"), Some(retry));
            ui.simulate_click(retry.center(), Default::default());
        }

        let newer = ProtocolMismatch {
            found: 6,
            busy: false,
            ..OLD
        };
        reply
            .send(Err(anyhow::Error::new(newer).context("registration")))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(state(cx), (Some(newer), true));
        #[cfg(debug_assertions)]
        assert_eq!(ui.debug_bounds("service-retry"), Some(retry));
        #[cfg(debug_assertions)]
        assert!(ui.debug_bounds("service-busy").is_none());
        reply.send(Err(anyhow::anyhow!("connection lost"))).unwrap();
        ui.simulate_keystrokes("enter");
        assert_eq!(state(cx), (None, true));
        #[cfg(debug_assertions)]
        assert!(ui.debug_bounds("service-stop").is_none());
        reply.send(Ok(true)).unwrap();
        ui.simulate_keystrokes("enter");
        assert!(result.await);
        assert!(cx.windows().is_empty());
    }

    #[gpui::test]
    async fn cancellation_does_not_reopen_a_window_after_a_late_success(cx: &mut TestAppContext) {
        let (reply, mut replies) = mpsc::unbounded_channel();
        let result = cx.spawn(|mut cx| async move {
            show(
                OLD,
                Locale::En,
                async || replies.recv().await.unwrap(),
                &mut cx,
            )
            .await
            .unwrap()
        });
        cx.run_until_parked();
        let mut ui = VisualTestContext::from_window(cx.windows()[0], cx);
        ui.simulate_keystrokes("enter escape");
        assert!(cx.windows().is_empty());
        assert!(!result.await);
        assert!(reply.send(Ok(true)).is_err());
    }

    #[cfg(debug_assertions)]
    #[gpui::test]
    async fn localized_buttons_allow_cancel_or_forwarding_to_an_existing_instance(
        cx: &mut TestAppContext,
    ) {
        for lang in Locale::ALL {
            for key in [Key::DevelopmentServiceStatus, Key::ReleaseServiceStatus] {
                assert!(lang.get(key).contains("oven server-status"));
            }
            assert!(lang.get(Key::LocalServiceStop).contains("oven stop-server"));
            for retry in [false, true] {
                let result = cx.spawn(|mut cx| async move {
                    let mut calls = 0;
                    let primary = show(
                        OLD,
                        lang,
                        async || {
                            calls += 1;
                            Ok(false)
                        },
                        &mut cx,
                    )
                    .await
                    .unwrap();
                    (primary, calls)
                });
                cx.run_until_parked();
                let mut ui = VisualTestContext::from_window(cx.windows()[0], cx);
                let cancel = ui.debug_bounds("service-cancel").unwrap();
                let attempt = ui.debug_bounds("service-retry").unwrap();
                assert!(cancel.right() < attempt.left());
                let versions = ui.debug_bounds("service-protocol").unwrap();
                let busy = ui.debug_bounds("service-busy").unwrap();
                let safety = ui.debug_bounds("service-stop").unwrap();
                assert!(versions.bottom() < busy.top() && busy.bottom() < safety.top());
                assert!(safety.bottom() < cancel.top(), "{lang:?}: {safety:?}");
                ui.simulate_click(
                    if retry { attempt } else { cancel }.center(),
                    Default::default(),
                );
                assert_eq!(result.await, (false, i32::from(retry)));
                assert!(cx.windows().is_empty());
            }
        }
    }
}
