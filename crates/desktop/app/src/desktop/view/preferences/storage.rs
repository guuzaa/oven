use super::{Desktop, Key, ROW_INSET, bar, column, heading};
use crate::desktop::preferences::storage::size_label;
use crate::runtime::storage::{Category, Cleanup, Report};
use crate::ui::{self, Icon};
use gpui::{Context, Div, FontWeight, Role, div, prelude::*, px, relative, rgb};

impl Category {
    fn label(self) -> Key {
        match self {
            Self::Sessions => Key::StorageSessions,
            Self::Traces => Key::Trace,
            Self::Databases => Key::StorageDatabase,
            Self::Extensions => Key::StorageExtensions,
            Self::Cache => Key::StorageCache,
            Self::Logs => Key::StorageLogs,
            Self::Config => Key::StorageConfig,
            Self::Cli => Key::StorageCli,
            Self::Other => Key::TraceOther,
        }
    }
}

impl Desktop {
    fn storage_chart(&self, report: &Report, total: u64) -> Div {
        let t = self.theme;
        let mut categories = Category::ALL;
        categories.sort_by_key(|&kind| std::cmp::Reverse(report.sizes[kind as usize]));
        column()
            .debug_selector(|| "storage-chart".into())
            .px(px(ROW_INSET))
            .py_2()
            .children(categories.map(|kind| {
                let bytes = report.sizes[kind as usize];
                let size = size_label(bytes);
                let label = self.t(kind.label());
                let fraction = bytes as f32 / total.max(1) as f32;
                let percent = if bytes == 0 {
                    "0%".to_string()
                } else if fraction < 0.001 {
                    "<0.1%".to_string()
                } else {
                    format!("{:.1}%", fraction * 100.)
                };
                bar()
                    .id(("storage-category", kind as usize))
                    .role(Role::Meter)
                    .aria_label(label)
                    .aria_value(format!("{size} · {percent}"))
                    .aria_min_numeric_value(0.)
                    .aria_max_numeric_value(100.)
                    .aria_numeric_value(f64::from(fraction) * 100.)
                    .h(px(30.))
                    .text_size(px(ui::LABEL))
                    .child(div().w(relative(0.35)).truncate().child(t.marquee(label)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(8.))
                            .rounded_full()
                            .bg(rgb(t.line))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(fraction))
                                    .rounded_full()
                                    .bg(rgb(t.ink))
                                    .debug_selector(move || format!("storage-bar-{kind:?}")),
                            ),
                    )
                    .child(t.muted(percent).w(px(54.)).text_right())
                    .child(div().w(px(86.)).text_right().child(size))
            }))
    }

    pub(super) fn storage_preferences(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let p = &self.preferences;
        let state = &p.storage;
        let report = state.report.as_deref();
        let total = report.map(|r| r.sizes.iter().sum::<u64>());
        let total_label = total.map_or_else(|| "—".into(), size_label);
        let summary = bar()
            .px_1()
            .child(
                heading(total_label.clone())
                    .id("storage-total")
                    .role(Role::Label)
                    .aria_value(format!("~/.oven · {total_label}")),
            )
            .child(t.muted("~/.oven").flex_1())
            .when_some(state.pending, |row, key| row.child(t.muted(self.t(key))))
            .child(
                t.icon_button(
                    "storage-reload",
                    self.t(Key::Reload),
                    Icon::Refresh.draw(16.),
                )
                .debug_selector(|| "storage-reload".into())
                .w(px(32.))
                .when(p.cursor == Some(0), |b| t.focused_row(b))
                .when_else(
                    state.enabled(0),
                    |b| b.on_click(cx.listener(|s, _, w, cx| s.activate_storage(0, w, cx))),
                    |b| b.cursor_default().opacity(0.45),
                ),
            );
        let page = column().gap_3().child(summary);
        let Some(report) = report else {
            return page.when(state.pending.is_none(), |b| {
                b.child(self.settings_hint(Key::StorageFailed))
            });
        };
        let reclaimable = report.plans.iter().map(|plan| plan.bytes).sum();
        let reclaimable = size_label(reclaimable);
        let cleanup =
            Cleanup::ALL.map(|action| {
                let index = action as usize + 1;
                let label = self.t(action.label());
                let size = size_label(report.plans[action as usize].bytes);
                bar()
                    .id(("storage-cleanup-row", action as usize))
                    .px(px(ROW_INSET))
                    .h(px(48.))
                    .text_size(px(14.))
                    .child(div().flex_1().min_w_0().truncate().child(t.marquee(label)))
                    .child(t.muted(size.clone()))
                    .child(
                        t.button(("storage-clean", index), self.t(Key::StorageCleanup), false)
                            .debug_selector(move || format!("storage-clean-{action:?}"))
                            .aria_label(format!(
                                "{} · {label} · {size}",
                                self.t(Key::StorageCleanup)
                            ))
                            .flex_shrink_0()
                            .bg(rgb(t.surface))
                            .when(p.cursor == Some(index), |b| t.focused_row(b))
                            .when_else(
                                state.enabled(index),
                                |b| {
                                    b.on_click(cx.listener(move |s, _, w, cx| {
                                        s.activate_storage(index, w, cx)
                                    }))
                                },
                                |b| b.cursor_default().opacity(0.45),
                            ),
                    )
            });
        page.child(self.settings_card([self.storage_chart(report, total.unwrap_or_default())]))
            .child(
                bar()
                    .mt_1()
                    .child(self.group_title(Key::StorageReclaimable))
                    .child(
                        div()
                            .id("storage-reclaimable")
                            .role(Role::Label)
                            .aria_value(format!(
                                "{} · {reclaimable}",
                                self.t(Key::StorageReclaimable)
                            ))
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(14.))
                            .child(reclaimable),
                    )
                    .when_some(
                        report.removed.filter(|_| state.pending.is_none()),
                        |b, bytes| {
                            b.child(
                                t.muted(format!(
                                    "{} {}",
                                    self.t(Key::StorageRemoved),
                                    size_label(bytes)
                                ))
                                .flex_1()
                                .text_right(),
                            )
                        },
                    ),
            )
            .child(self.settings_card(cleanup))
            .when(report.skipped, |b| {
                b.child(self.settings_hint(Key::StorageSkipped))
            })
            .when(report.partial, |b| {
                b.child(self.settings_hint(Key::StoragePartial))
            })
    }
}
