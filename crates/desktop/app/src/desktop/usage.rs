use super::Desktop;
use crate::i18n::{Caption, Key, error::describe};
use gpui::{Context, Keystroke, Task};
use oven_app::trace::{UsageSummary, usage_summaries};

pub(super) struct UsagePanel {
    pub period: usize,
    pub data: Option<Result<[UsageSummary; 4], Caption>>,
    _load: Task<()>,
}

impl Desktop {
    pub(super) fn show_usage(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.clear_search(cx);
        if let Some(id) = self.active {
            self.sessions.get_mut(&id).unwrap().close_pickers();
        }
        let period = self.usage.as_ref().map_or(3, |panel| panel.period);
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
                panel.period = (panel.period + if back { 3 } else { 1 }) % 4;
                cx.notify();
            }
            _ => {}
        }
    }
}
