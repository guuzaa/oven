use super::Desktop;
use crate::i18n::{Caption, Key, error::describe};
use gpui::{Context, Keystroke, Task};
use oven_app::trace::{UsageSummary, usage_summaries};

// Keep these in the snapshot order returned by usage_summaries.
pub(super) const PERIODS: [Key; 4] = [
    Key::UsageWeek,
    Key::UsageMonth,
    Key::UsageYear,
    Key::NoteAll,
];
const LAST_SEVEN_DAYS: usize = 0;

pub(super) struct UsagePanel {
    pub period: usize,
    pub data: Option<Result<[UsageSummary; PERIODS.len()], Caption>>,
    _load: Task<()>,
}

impl Desktop {
    pub(super) fn show_usage(&mut self, cx: &mut Context<Self>) {
        self.dismiss_transient_controls();
        self.clear_search(cx);
        let period = self
            .usage
            .as_ref()
            .map_or(LAST_SEVEN_DAYS, |panel| panel.period);
        let job = self.workers.read(usage_summaries());
        let load = cx.spawn(async move |view, cx| {
            let result = job
                .await
                .map_err(anyhow::Error::from)
                .and_then(|r| r.map_err(Into::into));
            let _ = view.update(cx, |s, cx| {
                if let Some(panel) = &mut s.usage {
                    panel.data = Some(result.map_err(|e| describe(Key::UsageFailed, e)));
                    cx.notify();
                }
            });
        });
        self.usage = Some(UsagePanel {
            period,
            data: None,
            _load: load,
        });
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn close_usage(&mut self, cx: &mut Context<Self>) {
        self.usage = None;
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn usage_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.usage else { return };
        match k.key.as_str() {
            "escape" => self.close_usage(cx),
            "r" if panel.data.is_some() => self.show_usage(cx),
            "left" | "right" | "tab" => {
                let back = k.key == "left" || (k.key == "tab" && k.modifiers.shift);
                let count = PERIODS.len();
                panel.period = (panel.period + if back { count - 1 } else { 1 }) % count;
                cx.notify();
            }
            _ => {}
        }
    }
}
