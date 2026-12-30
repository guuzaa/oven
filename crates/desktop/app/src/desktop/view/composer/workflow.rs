//! Native status rows shared by main and side conversations.
use super::{
    Context, Desktop, Div, Icon, Key, Locale, Session, Stateful, bar, column, div, local_timestamp,
    px, relative, rgb, ui,
};
use crate::ui::Scrollable;
use gpui::prelude::*;
use oven_app::{PluginProgress, WatchEvent, WatchInfo};

const ROW: f32 = 26.;
const VISIBLE_ROWS: f32 = 2.;

fn status_text(lang: Locale, id: &str, status: &str) -> String {
    if id == "loop"
        && let Some((phase, round)) = status.split_once(' ')
        && let Ok(round) = round.parse::<u32>()
    {
        let phase = match phase {
            "Implement" => Key::LoopImplement,
            "Review" => Key::LoopReview,
            _ => return status.to_owned(),
        };
        let cycle = lang.get(Key::LoopRound).replace("{}", &round.to_string());
        return format!("{cycle} · {}", lang.get(phase));
    }
    status.to_owned()
}

impl Desktop {
    fn plugin_row(
        &self,
        id: &str,
        status: &str,
        progress: Option<&PluginProgress>,
        index: usize,
    ) -> Stateful<Div> {
        let t = self.theme;
        let mut label = format!("{id} · {}", status_text(self.lang, id, status));
        if let Some(detail) = progress
            .and_then(|p| p.detail.as_deref())
            .filter(|s| !s.is_empty())
        {
            label.push_str(" · ");
            label.push_str(detail);
        }
        let tally = progress.map(|p| format!("{} / {}", p.current, p.total));
        let summary = tally
            .as_ref()
            .map_or_else(|| label.clone(), |numbers| format!("{label} · {numbers}"));
        let icon = if id == "loop" {
            Icon::Refresh
        } else {
            Icon::Plug
        };
        bar()
            .id(("workflow", index))
            .debug_selector(move || format!("workflow-{index}"))
            .aria_label(summary.clone())
            .tooltip(ui::hint(t, summary))
            .h(px(ROW))
            .child(icon.draw(14.).text_color(rgb(t.muted)))
            .child(t.muted_marquee(label).flex_1().min_w_0().truncate())
            .when_some(progress, |b, p| {
                let fraction = (p.current.min(p.total) as f32) / p.total.max(1) as f32;
                b.child(
                    div()
                        .w(px(76.))
                        .h(px(4.))
                        .rounded_full()
                        .bg(rgb(t.selected))
                        .debug_selector(move || format!("workflow-meter-{index}"))
                        .child(
                            div()
                                .w(relative(fraction))
                                .h_full()
                                .rounded_full()
                                .bg(rgb(t.primary)),
                        ),
                )
            })
            .when_some(tally, |b, count| b.child(t.muted(count).flex_shrink_0()))
    }

    fn watch_row(&self, c: &Session, info: &WatchInfo, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let session = c.transcript.read(cx).session;
        let id = info.id;
        let key = match info.event {
            _ if !info.ready => Key::WatchStarting,
            WatchEvent::Change => Key::WatchChange,
            WatchEvent::Create => Key::WatchCreate,
            WatchEvent::Remove => Key::WatchRemove,
            WatchEvent::After => Key::WatchAfter,
        };
        let mut label = format!("#{id} · {}", self.t(key));
        if let Some(path) = &info.path {
            label.push_str(" · ");
            label.push_str(path);
        } else if let Some(time) = local_timestamp(info.deadline_ms, "%H:%M:%S") {
            label.push_str(" · ");
            label.push_str(&time);
        }
        let hint = format!("{} · {label}", self.t(Key::WatchStop));
        bar()
            .id(("watch-row", id))
            .debug_selector(move || format!("watch-{id}"))
            .h(px(ROW))
            .aria_label(label.clone())
            .child(Icon::Clock.draw(14.).text_color(rgb(t.muted)))
            .child(t.muted_marquee(label).flex_1().min_w_0().truncate())
            .when(!c.read_only() && !c.detached(), |b| {
                b.child(
                    t.icon_button(("watch-stop", id), hint, Icon::Close.draw(14.))
                        .size(px(24.))
                        .flex_shrink_0()
                        .debug_selector(move || format!("watch-stop-{id}"))
                        .on_click(cx.listener(move |desktop, _, _, cx| {
                            if desktop.reading_id() != Some(session) {
                                return;
                            }
                            desktop.session_action(session, cx, |c, _| c.stop_watch(id));
                            cx.notify();
                        })),
                )
            })
    }

    pub(in crate::desktop::view) fn composer_activity(
        &self,
        c: &Session,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let frame = &c.frame;
        if c.access_changed || frame.plugin_status.is_empty() && frame.levels.watches.is_empty() {
            return None;
        }
        let rows = column()
            .children(
                frame
                    .levels
                    .watches
                    .iter()
                    .map(|watch| self.watch_row(c, watch, cx)),
            )
            .children(
                frame
                    .plugin_status
                    .iter()
                    .enumerate()
                    .map(|(i, (id, text))| {
                        self.plugin_row(id, text, frame.plugin_progress.get(id), i)
                    }),
            );
        Some(
            div().flex_shrink_0().child(
                rows.id("composer-activity")
                    .max_h(px(VISIBLE_ROWS * ROW))
                    .scrollable(),
            ),
        )
    }

    pub(in crate::desktop::view) fn command_hint(
        &self,
        c: &Session,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let (end, hint) = c.command_argument(cx)?;
        let id = c.transcript.read(cx).session;
        let prefix = c.composer.draft.read(cx).text[..end].to_owned();
        let t = self.theme;
        let label = self.t(Key::RemoveCommand);
        let icon = if prefix.starts_with("/watch ") {
            Icon::Clock
        } else if prefix == "/loop " {
            Icon::Refresh
        } else {
            Icon::Plug
        };
        Some(
            bar()
                .debug_selector(|| "command-hint".into())
                .h(px(ROW))
                .pr(px(30.))
                .child(icon.draw(14.).text_color(rgb(t.muted)))
                .child(t.muted_marquee(self.t(hint)).flex_1().min_w_0().truncate())
                .child(
                    t.icon_button("remove-command", label, Icon::Close.draw(14.))
                        .debug_selector(|| "remove-command".into())
                        .size(px(22.))
                        .flex_shrink_0()
                        .on_click(cx.listener(move |desktop, _, w, cx| {
                            if desktop.reading_id() != Some(id) {
                                return;
                            }
                            let c = &desktop.sessions[&id];
                            if c.command_argument(cx) != Some((end, hint))
                                || !c.composer.draft.read(cx).text.starts_with(&prefix)
                            {
                                return;
                            }
                            c.composer.draft.update(cx, |field, cx| {
                                field.replace_bytes(0..end, "", w, cx);
                                field.focus.focus(w, cx);
                            });
                            cx.notify();
                        })),
                ),
        )
    }
}
