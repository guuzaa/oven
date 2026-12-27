use super::{Desktop, Icon, Key, bar, column, ui};
use crate::desktop::schedules::{Form, Frequency, Panel, local, timing};
use crate::ui::Scrollable;
use gpui::{Context, Div, FontWeight, Window, div, prelude::*, px, relative, rgb};
use oven_client::schedule::{Operation, Outcome, Schedule, Timing};
use oven_host::display_path;

impl Desktop {
    pub(super) fn schedule_overlay(&self, panel: &Panel, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let header = bar()
            .px_4()
            .h(px(ui::HEADER))
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgb(t.line))
            .child(Icon::Clock.draw(18.))
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(16.))
                    .child(self.t(Key::Schedules)),
            )
            .when(panel.form.is_none(), |b| {
                b.child(
                    t.icon_button(
                        "schedules-refresh",
                        self.t(Key::Reload),
                        Icon::Refresh.draw(16.),
                    )
                    .w(px(32.))
                    .on_click(cx.listener(|s, _, _, cx| s.schedule_request(Operation::List, cx))),
                )
                .child(if self.active.is_some() {
                    t.button("schedule-new", self.t(Key::ScheduleNew), true)
                        .debug_selector(|| "schedule-new".into())
                        .on_click(cx.listener(|s, _, _, cx| s.edit_schedule(None, cx)))
                } else {
                    t.button("schedule-open", self.t(Key::Open), true)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.back_schedule(cx);
                            s.choose(cx)
                        }))
                })
            })
            .child(
                t.icon_button(
                    "schedules-close",
                    self.t(Key::Dismiss),
                    Icon::Close.draw(18.),
                )
                .w(px(32.))
                .on_click(cx.listener(|s, _, _, cx| s.back_schedule(cx))),
            );
        let body = if let Some(form) = &panel.form {
            self.schedule_form(form, w, cx)
        } else if panel.tasks.is_empty() {
            column()
                .min_h(px(150.))
                .items_center()
                .justify_center()
                .child(t.muted(self.t(Key::ScheduleEmpty)))
        } else {
            column().children(
                panel
                    .tasks
                    .iter()
                    .enumerate()
                    .map(|(i, item)| self.schedule_row(i, item, cx)),
            )
        };
        ui::overlay()
            .child(
                ui::backdrop(0x00000066)
                    .id("schedules-backdrop")
                    .occlude()
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.schedules.as_ref().is_some_and(|p| p.form.is_none()) {
                            s.back_schedule(cx)
                        }
                    })),
            )
            .child(
                t.modal_surface()
                    .id("schedules-dialog")
                    .debug_selector(|| "schedules-dialog".into())
                    .occlude()
                    .max_w(px(680.))
                    .max_h(relative(1.))
                    .overflow_hidden()
                    .rounded(px(ui::PANEL_RADIUS))
                    .border_1()
                    .border_color(rgb(t.line))
                    .child(header)
                    .child(
                        div()
                            .id("schedules-scroll")
                            .min_h_0()
                            .scrollable()
                            .child(body),
                    )
                    .when_some(panel.error.as_ref(), |b, error| {
                        b.child(t.muted(error.clone()).text_color(rgb(t.bad)).px_4().py_2())
                    })
                    .when(panel.form.is_some(), |b| {
                        b.child(
                            bar()
                                .justify_end()
                                .px_4()
                                .pb_3()
                                .flex_shrink_0()
                                .child(
                                    t.button("schedule-cancel", self.t(Key::CancelDelete), false)
                                        .on_click(cx.listener(|s, _, _, cx| s.back_schedule(cx))),
                                )
                                .child(
                                    t.button(
                                        "schedule-save",
                                        self.t(if panel.saving {
                                            Key::Running
                                        } else {
                                            Key::ScheduleSave
                                        }),
                                        true,
                                    )
                                    .debug_selector(|| "schedule-save".into())
                                    .on_click(cx.listener(|s, _, w, cx| s.save_schedule(w, cx))),
                                ),
                        )
                    }),
            )
    }

    fn schedule_form(&self, form: &Form, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let frequencies = bar()
            .p_1()
            .gap_1()
            .rounded(px(ui::RADIUS))
            .bg(rgb(t.surface))
            .children(
                [Frequency::Daily, Frequency::Minutes, Frequency::Once]
                    .into_iter()
                    .enumerate()
                    .map(|(i, freq)| {
                        let active = form.frequency == freq;
                        t.button(("schedule-frequency", i), self.t(freq.label()), false)
                            .debug_selector(move || format!("schedule-frequency-{i}"))
                            .aria_selected(active)
                            .flex_1()
                            .when(active, |b| b.bg(rgb(t.page)).shadow_sm())
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if let Some(panel) = s.schedules.as_mut()
                                    && let Some(f) = panel.form.as_mut()
                                    && f.frequency != freq
                                {
                                    panel.error = None;
                                    f.switch_frequency(freq, cx);
                                    f.time.read(cx).focus.clone().focus(w, cx);
                                    f.time.update(cx, |field, cx| field.select_all(w, cx));
                                    cx.notify();
                                }
                            }))
                    }),
            );
        let when = match form.frequency {
            Frequency::Minutes => self.t(Key::ScheduleMinutes).to_owned(),
            Frequency::Daily => format!("{} · HH:MM", self.t(Key::ScheduleWhen)),
            Frequency::Once => format!("{} · YYYY-MM-DD HH:MM", self.t(Key::ScheduleWhen)),
        };
        column()
            .p_4()
            .gap_3()
            .child(
                bar().child(Icon::Folder.draw(16.)).child(
                    t.muted_marquee(display_path(&form.root))
                        .min_w_0()
                        .truncate(),
                ),
            )
            .child(t.field(&form.name, w, cx))
            .child(t.field(&form.prompt, w, cx).min_h(px(82.)))
            .child(frequencies)
            .child(
                bar()
                    .child(t.muted(when).flex_1())
                    .child(t.field(&form.time, w, cx).w(px(208.))),
            )
            .child(t.muted(self.t(Key::ScheduleHint)))
    }

    fn schedule_row(&self, i: usize, item: &Schedule, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let (frequency, value) = timing(&item.task.timing);
        let cadence = match frequency {
            Frequency::Minutes => format!("{} · {value}", self.t(Key::ScheduleMinutes)),
            _ => format!("{} {value}", self.t(frequency.label())),
        };
        let next = match item.next {
            Some(at) => format!(" · {} {}", self.t(Key::ScheduleNext), local(at)),
            None if matches!(item.task.timing, Timing::Once(_)) && item.last.is_some() => {
                String::new()
            }
            None => format!(" · {}", self.t(Key::SchedulePaused)),
        };
        let id = item.id.clone();
        let start = id.clone();
        let delete = id.clone();
        let name = item.task.name.clone();
        let enable = item.next.is_none();
        let expired =
            matches!(item.task.timing,Timing::Once(at) if at<=chrono::Local::now().timestamp());
        let actions = bar()
            .gap_1()
            .flex_shrink_0()
            .when(!item.running(), |b| {
                b.child(
                    t.button(("run", i), self.t(Key::ScheduleNow), false)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.schedule_request(Operation::Run(start.clone()), cx)
                        })),
                )
                .child(
                    t.icon_button(
                        ("schedule-edit", i),
                        self.t(Key::Edit),
                        Icon::NotebookPen.draw(16.),
                    )
                    .w(px(32.))
                    .on_click(cx.listener(move |s, _, _, cx| s.edit_schedule(Some(i), cx))),
                )
            })
            .when(!expired, |b| {
                let (label, icon) = if enable {
                    (Key::ScheduleEnable, Icon::Play)
                } else {
                    (Key::SchedulePause, Icon::Pause)
                };
                b.child(
                    t.icon_button(("schedule-toggle", i), self.t(label), icon.draw(17.))
                        .w(px(32.))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.schedule_request(Operation::Enable(id.clone(), enable), cx)
                        })),
                )
            })
            .when(!item.running(), |b| {
                b.child(
                    t.icon_button(
                        ("schedule-delete", i),
                        self.t(Key::ScheduleDelete),
                        Icon::Trash.draw(16.),
                    )
                    .w(px(32.))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let delete = delete.clone();
                        s.confirm_warning(
                            Key::ScheduleDelete,
                            &name,
                            Key::ScheduleDelete,
                            w,
                            cx,
                            move |s, _, cx| s.schedule_request(Operation::Delete(delete), cx),
                        );
                    })),
                )
            });
        column()
            .px_4()
            .py_3()
            .gap_1()
            .border_b_1()
            .border_color(rgb(t.line))
            .child(
                bar()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(t.marquee(item.task.name.clone())),
                    )
                    .child(actions),
            )
            .child(t.muted_marquee(display_path(&item.task.root)).truncate())
            .child(t.muted(format!("{cadence}{next}")))
            .when_some(item.last.as_ref(), |row, last| {
                let status = match &last.outcome {
                    Outcome::Running => self
                        .t(last
                            .session
                            .as_deref()
                            .and_then(|id| self.sidebar.remote_status(&item.task.root, id))
                            .unwrap_or(Key::Running))
                        .to_owned(),
                    Outcome::Completed => self.t(Key::TodoDone).to_owned(),
                    Outcome::Cancelled => self.t(Key::TodoCancelled).to_owned(),
                    Outcome::Interrupted => self.t(Key::ScheduleInterrupted).to_owned(),
                    Outcome::Failed(e) => format!("{} · {e}", self.t(Key::Failed)),
                };
                row.child(
                    bar()
                        .child(
                            t.muted_marquee(format!("{} · {status}", local(last.started)))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when(matches!(last.outcome, Outcome::Failed(_)), |d| {
                                    d.text_color(rgb(t.bad))
                                }),
                        )
                        .when_some(last.session.clone(), |b, session| {
                            let root = item.task.root.clone();
                            b.child(
                                t.button(
                                    ("schedule-session", i),
                                    self.t(Key::ScheduleSession),
                                    false,
                                )
                                .on_click(cx.listener(
                                    move |s, _, _, cx| {
                                        s.back_schedule(cx);
                                        s.open(root.clone(), Some(session.clone()), cx);
                                    },
                                )),
                            )
                        }),
                )
            })
    }
}
