use super::{Desktop, Key, Section};
use crate::runtime::storage::{self, Cleanup, Plan, Report};
use gpui::{Context, Window};

#[derive(Default)]
pub(in crate::desktop) struct Storage {
    pub report: Option<Box<Report>>,
    pub pending: Option<Key>,
}

impl Storage {
    pub fn enabled(&self, index: usize) -> bool {
        self.pending.is_none()
            && (index == 0
                || self
                    .report
                    .as_ref()
                    .is_some_and(|report| report.plans[index - 1].bytes > 0))
    }
}

impl Cleanup {
    pub fn label(self) -> Key {
        match self {
            Self::CacheAndLogs => Key::StorageDisposable,
            Self::Runs => Key::StorageRuns,
        }
    }

    fn warning(self) -> Key {
        match self {
            Self::CacheAndLogs => Key::StorageCacheWarning,
            Self::Runs => Key::StorageRunsWarning,
        }
    }
}

pub(in crate::desktop) fn size_label(bytes: u64) -> String {
    const UNITS: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let unit = bytes.ilog2() / 10;
    let value = bytes as f64 / (1u64 << (unit * 10)) as f64;
    format!("{value:.1} {}", UNITS[unit as usize])
}

impl Desktop {
    pub(super) fn load_storage(&mut self, plan: Option<Plan>, cx: &mut Context<Self>) {
        let state = &mut self.preferences.storage;
        if state.pending.is_some() {
            return;
        }
        let job = if plan.is_some() {
            state.pending = Some(Key::StorageCleaning);
            self.workers.background(storage::inspect(plan))
        } else {
            state.pending = Some(Key::StorageScanning);
            self.workers.read(storage::inspect(None))
        };
        cx.notify();
        Self::on_result(job, cx, |s, result, _| {
            let p = &mut s.preferences;
            p.storage.pending = None;
            p.storage.report = result.ok().map(Box::new);
            if p.section == Some(Section::Storage)
                && p.cursor.is_some_and(|i| !p.storage.enabled(i))
            {
                p.cursor = Some(0);
            }
        });
    }

    pub(in crate::desktop) fn activate_storage(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &self.preferences.storage;
        if !state.enabled(index) || w.has_active_prompt() {
            return;
        }
        if index == 0 {
            return self.load_storage(None, cx);
        }
        let Some(report) = &state.report else { return };
        let action = Cleanup::ALL[index - 1];
        let plan = report.plans[index - 1].clone();
        self.confirm_warning(
            action.label(),
            &format!(
                "{}\n\n{}",
                size_label(plan.bytes),
                self.lang.get(action.warning())
            ),
            Key::StorageCleanup,
            w,
            cx,
            move |s, _, cx| s.load_storage(Some(plan), cx),
        );
    }
}
