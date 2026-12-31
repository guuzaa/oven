//! Native status rows shared by main and side conversations.
use super::{
    Context, Desktop, Div, Icon, Key, Session, Stateful, bar, column, div, local_timestamp, px,
    relative, rgb, ui,
};
use crate::ui::{Scrollable, Theme};
use gpui::{
    Easing, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled,
    TimedTransformation, Transformation, prelude::FluentBuilder,
};
use oven_app::{PluginProgress, WatchEvent, WatchInfo};
use std::{num::NonZeroU32, time::Duration};

const ROW: f32 = 26.;
const VISIBLE_ROWS: f32 = 2.;
const MARKER: f32 = 14.;
const PULSE: Duration = Duration::from_millis(1600);

enum Stage {
    Done,
    Active,
    Pending,
}

fn loop_phase(status: &str) -> Option<(Key, NonZeroU32)> {
    let (phase, round) = status.split_once(' ')?;
    let phase = match phase {
        "Implement" => Key::LoopImplement,
        "Review" => Key::LoopReview,
        _ => return None,
    };
    Some((phase, round.parse().ok()?))
}

fn stage(t: Theme, label: &'static str, state: Stage) -> Div {
    let marker = div()
        .size(px(MARKER))
        .flex()
        .items_center()
        .justify_center();
    let ring = div().size(px(12.)).rounded_full().border_1();
    let (marker, color) = match state {
        Stage::Done => (
            marker
                .debug_selector(|| "loop-done".into())
                .child(Icon::Check.draw(MARKER).text_color(rgb(t.good))),
            t.muted,
        ),
        Stage::Active => {
            let dot = Icon::Dot
                .draw(6.)
                .text_color(rgb(t.ink))
                .with_timed_transformation(
                    TimedTransformation::new(PULSE)
                        .to(Transformation::default().with_alpha(0.45))
                        .with_easing(Easing::EaseInOut)
                        .alternate()
                        .with_max_fps(16.),
                );
            (
                marker.debug_selector(|| "loop-active".into()).child(
                    ring.border_color(rgb(t.ink))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(dot),
                ),
                t.ink,
            )
        }
        Stage::Pending => (
            marker
                .debug_selector(|| "loop-pending".into())
                .child(ring.border_color(rgb(t.muted))),
            t.muted,
        ),
    };
    bar()
        .gap_1()
        .child(marker)
        .child(t.muted(label).text_color(rgb(color)))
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
        let detail = progress
            .and_then(|p| p.detail.as_deref())
            .filter(|s| !s.is_empty());
        let describe = |mut label: String| {
            if let Some(detail) = detail {
                label.push_str(" · ");
                label.push_str(detail);
            }
            label
        };
        let icon = if id == "loop" {
            Icon::Refresh
        } else {
            Icon::Plug
        };
        let row = bar()
            .id(("workflow", index))
            .debug_selector(move || format!("workflow-{index}"))
            .h(px(ROW))
            .child(icon.draw(14.).text_color(rgb(t.muted)));
        if id == "loop"
            && let Some((phase, round)) = loop_phase(status)
        {
            let cycle = self.t(Key::LoopRound).replace("{}", &round.to_string());
            let summary = describe(format!("{id} · {cycle} · {}", self.t(phase)));
            let (implement, review) = if phase == Key::LoopImplement {
                (Stage::Active, Stage::Pending)
            } else {
                (Stage::Done, Stage::Active)
            };
            return row
                .aria_label(summary.clone())
                .tooltip(ui::hint(t, summary))
                .child(
                    t.muted(cycle)
                        .flex_shrink_0()
                        .debug_selector(move || format!("loop-round-{round}")),
                )
                .child(
                    stage(t, self.t(Key::LoopImplement), implement)
                        .debug_selector(|| "loop-implement".into()),
                )
                .child(div().w(px(18.)).h(px(1.)).flex_shrink_0().bg(rgb(t.line)))
                .child(
                    stage(t, self.t(Key::LoopReview), review)
                        .debug_selector(|| "loop-review".into()),
                )
                .when_some(detail, |b, text| {
                    b.child(
                        t.muted_marquee(text.to_owned())
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                });
        }
        let label = describe(format!("{id} · {status}"));
        let tally = progress.map(|p| format!("{} / {}", p.current, p.total));
        let summary = tally
            .as_ref()
            .map_or_else(|| label.clone(), |numbers| format!("{label} · {numbers}"));
        row.aria_label(summary.clone())
            .tooltip(ui::hint(t, summary))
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
