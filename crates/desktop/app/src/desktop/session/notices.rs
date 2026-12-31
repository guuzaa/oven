use super::{Desktop, LocalSessionId, Session};
use crate::desktop::NOTICE_DURATION;
use crate::model::{notice, watch};
use gpui::{App, Context, Task};
use oven_app::{PermissionReceipt, PermissionSettings};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Notices {
    read_through: Option<Instant>,
    dismissed_receipt: Option<Instant>,
    received: Option<Instant>,
    timer: Option<Box<Timer>>,
}

struct Timer {
    at: Instant,
    left: Duration,
    running: Option<(Instant, Task<()>)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Lifetime {
    WhileVisible,
    Fixed(Duration),
    Manual,
}

struct Notice<'a> {
    text: &'a str,
    at: Instant,
    lifetime: Lifetime,
}

impl Session {
    // Do not start the four-second budget until a notification can actually
    // be read. Mark newly received messages even in a background session.
    pub(super) fn receive_notice(&mut self) {
        if let Some((_, at)) = self.frame.notice.as_ref()
            && self.feedback.notices.received != Some(*at)
            && at.elapsed() < NOTICE_DURATION
        {
            self.feedback.notices.received = Some(*at);
        }
    }

    fn pending_notice(&self) -> Option<Notice<'_>> {
        let (text, at) = self.frame.notice.as_ref()?;
        let at = *at;
        let state = &self.feedback.notices;
        let duration = PermissionSettings::notice_duration(text)
            .or_else(|| PermissionReceipt::from_notice(text).map(|_| NOTICE_DURATION));
        let lifetime = if let Some(duration) = duration {
            Lifetime::Fixed(duration)
        } else if watch::manual_result(text, self.frame.levels.last_manual_watch) {
            Lifetime::Manual
        } else {
            Lifetime::WhileVisible
        };
        // An active permission receipt or manual watch takes precedence.
        // Neither is replayed from the backlog of ordinary instructions.
        if lifetime != Lifetime::WhileVisible
            && state.dismissed_receipt != Some(at)
            && duration.is_none_or(|d| at.elapsed() < d)
        {
            return Some(Notice { text, at, lifetime });
        }
        if let Some((text, at)) = self.frame.earlier_notices.next(state.read_through) {
            return Some(Notice {
                text,
                at,
                lifetime: Lifetime::WhileVisible,
            });
        }
        (lifetime == Lifetime::WhileVisible
            && state.read_through.is_none_or(|read| at > read)
            && state.dismissed_receipt != Some(at)
            && (state.received == Some(at) || at.elapsed() < NOTICE_DURATION))
            .then_some(Notice { text, at, lifetime })
    }

    pub(in crate::desktop) fn notice_at(&self) -> Option<Instant> {
        self.pending_notice().map(|n| n.at)
    }

    pub(super) fn manual_watch_notice(&self) -> bool {
        self.pending_notice()
            .is_some_and(|n| n.lifetime == Lifetime::Manual)
    }

    pub(in crate::desktop) fn dismiss_notice(&mut self) {
        let Some(Notice { at, lifetime, .. }) = self.pending_notice() else {
            return;
        };
        let state = &mut self.feedback.notices;
        if lifetime == Lifetime::WhileVisible {
            state.read_through = Some(at);
        } else {
            state.dismissed_receipt = Some(at);
        }
        state.timer = None;
    }

    pub(in crate::desktop) fn current_notice(&self) -> Option<(&str, Instant)> {
        if self.error().is_some() {
            return None;
        }
        self.pending_notice().map(|n| (n.text, n.at))
    }

    pub(in crate::desktop) fn notice(&self) -> Option<&str> {
        notice::summary(self.current_notice()?.0)
    }

    pub(in crate::desktop) fn notice_details(&self) -> Option<(&str, Instant)> {
        self.current_notice()
            .filter(|(text, _)| notice::has_details(text))
    }

    pub(in crate::desktop) fn pause_notice(&mut self, cx: &App) {
        if self
            .pending_notice()
            .is_some_and(|n| n.lifetime == Lifetime::WhileVisible)
            && let Some(timer) = self.feedback.notices.timer.as_mut()
            && let Some((start, _)) = timer.running.take()
        {
            let elapsed = cx
                .background_executor()
                .now()
                .saturating_duration_since(start);
            timer.left = timer.left.saturating_sub(elapsed);
        }
    }

    pub(in crate::desktop) fn sync_notice_timer(
        &mut self,
        id: LocalSessionId,
        visible: bool,
        cx: &mut Context<Desktop>,
    ) {
        self.receive_notice();
        let Some(Notice { at, lifetime, .. }) = self.pending_notice() else {
            self.feedback.notices.timer = None;
            return;
        };
        let left = match lifetime {
            Lifetime::Manual => {
                self.feedback.notices.timer = None;
                return;
            }
            Lifetime::Fixed(duration) => duration.saturating_sub(at.elapsed()),
            Lifetime::WhileVisible if !visible => {
                self.pause_notice(cx);
                return;
            }
            Lifetime::WhileVisible => NOTICE_DURATION,
        };
        let state = &mut self.feedback.notices;
        if state.timer.as_ref().is_none_or(|timer| timer.at != at) {
            state.timer = Some(Box::new(Timer {
                at,
                left,
                running: None,
            }));
        }
        let timer = state.timer.as_mut().unwrap();
        if timer.running.is_some() {
            return;
        }
        let delay = cx.background_executor().timer(timer.left);
        let task = cx.spawn(async move |view, cx| {
            delay.await;
            let _ = view.update(cx, |d, cx| {
                if let Some(session) = d.sessions.get_mut(&id)
                    && session.notice_at() == Some(at)
                {
                    session.dismiss_notice();
                }
                if d.active == Some(id) {
                    cx.notify();
                }
            });
        });
        timer.running = Some((cx.background_executor().now(), task));
    }
}
