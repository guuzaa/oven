use super::{Caption, Desktop, Field, Key, keyboard};
use crate::i18n::error::describe;
use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, TimeZone, Timelike};
use gpui::{App, Context, Entity, Keystroke, Task, Window};
use oven_client::schedule::{self, Operation, Schedule, Timing};
use std::{path::PathBuf, time::Duration};

pub(super) struct Panel {
    pub tasks: Vec<Schedule>,
    pub form: Option<Form>,
    pub error: Option<Caption>,
    pub saving: bool,
    request: Option<Task<()>>,
    _refresh: Task<()>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Frequency {
    Daily,
    Minutes,
    Once,
}

impl Frequency {
    pub fn label(self) -> Key {
        match self {
            Self::Daily => Key::ScheduleDaily,
            Self::Minutes => Key::ScheduleInterval,
            Self::Once => Key::ScheduleOnce,
        }
    }
    pub fn example(self) -> String {
        match self {
            Self::Daily => "09:00".into(),
            Self::Minutes => "60".into(),
            Self::Once => (Local::now() + chrono::Duration::hours(1))
                .format(FORMAT)
                .to_string(),
        }
    }
    fn parse(self, value: &str) -> Option<Timing> {
        let value = value.trim();
        match self {
            Self::Daily => {
                let t = NaiveTime::parse_from_str(value, "%H:%M").ok()?;
                Some(Timing::Daily {
                    hour: t.hour(),
                    minute: t.minute(),
                })
            }
            Self::Minutes => value.parse().ok().filter(|n| *n > 0).map(Timing::Minutes),
            Self::Once => {
                let local = NaiveDateTime::parse_from_str(value, FORMAT).ok()?;
                let time = Local.from_local_datetime(&local).single()?;
                (time > Local::now()).then_some(Timing::Once(time.timestamp()))
            }
        }
    }
}

const FORMAT: &str = "%Y-%m-%d %H:%M";
pub(super) fn local(at: i64) -> String {
    DateTime::from_timestamp(at, 0)
        .map(|dt| dt.with_timezone(&Local).format(FORMAT).to_string())
        .unwrap_or_default()
}

pub(super) fn timing(timing: &Timing) -> (Frequency, String) {
    match timing {
        Timing::Once(at) => (Frequency::Once, local(*at)),
        Timing::Minutes(n) => (Frequency::Minutes, n.to_string()),
        Timing::Daily { hour, minute } => (Frequency::Daily, format!("{hour:02}:{minute:02}")),
    }
}

pub(super) struct Form {
    id: Option<String>,
    pub root: PathBuf,
    pub name: Entity<Field>,
    pub prompt: Entity<Field>,
    pub frequency: Frequency,
    pub time: Entity<Field>,
    inactive_times: std::collections::HashMap<Frequency, Entity<Field>>,
    validation: Option<gpui::Subscription>,
}

impl Form {
    fn fields(&self) -> [&Entity<Field>; 3] {
        [&self.name, &self.prompt, &self.time]
    }

    pub fn switch_frequency(&mut self, frequency: Frequency, cx: &mut App) {
        if frequency == self.frequency {
            return;
        }
        self.validation = None;
        let next = self.inactive_times.remove(&frequency).unwrap_or_else(|| {
            let field = Field::new(Key::ScheduleWhen, false, cx);
            field.update(cx, |f, cx| f.set(frequency.example(), cx));
            field
        });
        self.inactive_times
            .insert(self.frequency, std::mem::replace(&mut self.time, next));
        self.frequency = frequency;
    }

    fn validate(&self, cx: &App) -> Result<Timing, (Key, &Entity<Field>)> {
        let name = self.name.read(cx).text.trim();
        let prompt = self.prompt.read(cx).text.trim();
        if name.is_empty() {
            return Err((Key::ScheduleMissingName, &self.name));
        }
        if prompt.is_empty() {
            return Err((Key::ScheduleMissingPrompt, &self.prompt));
        }
        self.frequency
            .parse(&self.time.read(cx).text)
            .ok_or_else(|| {
                let key = match self.frequency {
                    Frequency::Daily => Key::ScheduleInvalidDaily,
                    Frequency::Minutes => Key::ScheduleInvalidMinutes,
                    Frequency::Once => Key::ScheduleInvalidOnce,
                };
                (key, &self.time)
            })
    }

    fn operation(&self, timing: Timing, cx: &App) -> Operation {
        Operation::Save {
            id: self.id.clone(),
            task: schedule::Task {
                name: self.name.read(cx).text.trim().to_owned(),
                root: self.root.clone(),
                prompt: self.prompt.read(cx).text.trim().to_owned(),
                timing,
            },
        }
    }
}

impl Desktop {
    pub(super) fn show_schedules(&mut self, cx: &mut Context<Self>) {
        self.dismiss_transient_controls();
        self.clear_search(cx);
        let refresh = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if view.update(cx, Self::refresh_schedules).is_err() {
                    break;
                }
            }
        });
        self.schedules = Some(Panel {
            tasks: vec![],
            form: None,
            error: None,
            saving: false,
            request: None,
            _refresh: refresh,
        });
        self.schedule_request(Operation::List, cx);
        self.refocus = true;
        cx.notify();
    }

    fn refresh_schedules(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &self.schedules else { return };
        let now = Local::now().timestamp();
        if panel.form.is_none()
            && panel.request.is_none()
            && panel.error.is_none()
            && panel
                .tasks
                .iter()
                .any(|t| t.running() || t.next.is_some_and(|n| n <= now))
        {
            self.schedule_request(Operation::List, cx);
        }
    }

    pub(super) fn schedule_request(&mut self, op: Operation, cx: &mut Context<Self>) {
        let Some(panel) = self.schedules.as_mut() else {
            return;
        };
        if panel.saving {
            return;
        }
        let failure = match op {
            Operation::List => Key::ScheduleLoadFailed,
            Operation::Save { .. } => Key::ScheduleSaveFailed,
            _ => Key::ScheduleRequestFailed,
        };
        let save = matches!(op, Operation::Save { .. });
        panel.saving = !matches!(op, Operation::List);
        panel.error = None;
        let job = self.workers.read(oven_client::schedules(op));
        panel.request = Some(cx.spawn(async move |view, cx| {
            let result = job.await.map_err(anyhow::Error::from).and_then(|v| v);
            let _ = view.update(cx, |s, cx| {
                let Some(panel) = s.schedules.as_mut() else {
                    return;
                };
                panel.request = None;
                panel.saving = false;
                if save && result.is_ok() {
                    panel.form = None;
                    s.refocus = true;
                }
                match result {
                    Ok(tasks) => panel.tasks = tasks,
                    Err(error) => panel.error = Some(describe(failure, error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn edit_schedule(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let root = self.active_session().map(|s| s.root.clone());
        let Some(panel) = &mut self.schedules else {
            return;
        };
        if panel.saving {
            return;
        }
        let item = index.and_then(|i| panel.tasks.get(i));
        let Some(root) = item.map(|i| i.task.root.clone()).or(root) else {
            return;
        };
        let name = Field::new(Key::ScheduleName, false, cx);
        let prompt = Field::new(Key::SchedulePrompt, false, cx);
        let time = Field::new(Key::ScheduleWhen, false, cx);
        let (frequency, value) = if let Some(item) = item {
            name.update(cx, |f, cx| f.set(item.task.name.clone(), cx));
            prompt.update(cx, |f, cx| f.set(item.task.prompt.clone(), cx));
            timing(&item.task.timing)
        } else {
            (Frequency::Daily, Frequency::Daily.example())
        };
        time.update(cx, |f, cx| f.set(value, cx));
        panel.form = Some(Form {
            id: item.map(|t| t.id.clone()),
            root,
            name,
            prompt,
            frequency,
            time,
            inactive_times: Default::default(),
            validation: None,
        });
        panel.error = None;
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn save_schedule(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.schedules else {
            return;
        };
        let Some(form) = &mut panel.form else { return };
        if panel.saving || form.fields().iter().any(|f| f.read(cx).composing()) {
            return;
        }
        form.validation = None;
        match form.validate(cx) {
            Ok(timing) => {
                let op = form.operation(timing, cx);
                self.schedule_request(op, cx);
            }
            Err((key, field)) => {
                panel.error = Some(key.into());
                field.read(cx).focus.clone().focus(w, cx);
                form.validation = Some(cx.observe(field, |s, field, cx| {
                    let Some(panel) = &mut s.schedules else {
                        return;
                    };
                    let Some(form) = &mut panel.form else { return };
                    if !field.read(cx).composing()
                        && !form
                            .validate(cx)
                            .is_err_and(|(_, invalid)| invalid == &field)
                    {
                        form.validation = None;
                        panel.error = None;
                        cx.notify();
                    }
                }));
                cx.notify();
            }
        };
    }

    pub(super) fn back_schedule(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.schedules else {
            return;
        };
        if panel.saving {
            return;
        }
        if panel.form.take().is_none() {
            self.schedules = None;
        } else {
            panel.error = None;
        }
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn schedule_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let form = self.schedules.as_ref().and_then(|p| p.form.as_ref());
        if form.is_some_and(|f| {
            f.fields().iter().any(|field| {
                let field = field.read(cx);
                field.focus.is_focused(w) && field.composing()
            })
        }) {
            return;
        }
        match k.key.as_str() {
            "escape" => self.back_schedule(cx),
            "n" if form.is_none() => self.edit_schedule(None, cx),
            "r" if form.is_none() => self.schedule_request(Operation::List, cx),
            "tab" if let Some(f) = form => {
                if keyboard::cycle_focus(&f.fields(), k.modifiers.shift, w, cx) == Some(2) {
                    f.time.update(cx, |field, cx| field.select_all(w, cx));
                }
                cx.notify();
            }
            "enter" if form.is_some() && (k.modifiers.platform || k.modifiers.control) => {
                self.save_schedule(w, cx)
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::{Key, Panel, Schedule, Task, Timing, schedule};
    use crate::desktop::gpui_tests::fixture::Ui;
    use crate::i18n::{Locale, error::describe};
    use gpui::TestAppContext;

    #[gpui::test]
    fn scheduled_errors_expose_only_safe_diagnostics(cx: &mut TestAppContext) {
        let mut ui = Ui::new(cx);
        ui.cx.simulate_resize(crate::minimum_size());
        let saved = "Task is running";
        ui.step(|d, _, _| {
            d.schedules = Some(Panel {
                tasks: vec![],
                form: None,
                error: Some(describe(Key::ScheduleSaveFailed, anyhow::Error::msg(saved))),
                saving: false,
                request: None,
                _refresh: Task::ready(()),
            });
        });
        ui.step(|d, _, _| {
            let error = d.schedules.as_ref().unwrap().error.as_ref().unwrap();
            for language in Locale::ALL {
                assert_eq!(
                    error.render(language),
                    language.get(Key::ScheduleSaveFailed)
                );
            }
        });
        let details = ui.cx.debug_bounds("view-details").unwrap();
        ui.cx.simulate_click(details.center(), Default::default());
        ui.step(|d, _, _| assert_eq!(&*d.text_preview.as_ref().unwrap().text, saved));
        ui.cx.simulate_keystrokes("escape");
        assert!(ui.cx.debug_bounds("schedules-dialog").is_some());
        ui.step(|d, _, _| {
            let panel = d.schedules.as_mut().unwrap();
            panel.error = None;
            panel.tasks.push(Schedule {
                id: "example".into(),
                task: schedule::Task {
                    name: "demo".into(),
                    root: "workspace".into(),
                    prompt: "test".into(),
                    timing: Timing::Minutes(10),
                },
                next: None,
                last: Some(schedule::Run {
                    started: 0,
                    session: Some("demo".into()),
                    outcome: schedule::Outcome::Failed("authorization: [redacted]".into()),
                }),
            });
        });
        assert!(ui.cx.debug_bounds("view-details").is_none());
        assert!(ui.cx.debug_bounds("copy-details").is_none());
        ui.step(|d, _, _| {
            let task = &mut d.schedules.as_mut().unwrap().tasks[0];
            task.last.as_mut().unwrap().outcome = schedule::Outcome::Failed("run failed".into());
        });
        let copy = ui.cx.debug_bounds("copy-details").unwrap();
        ui.cx.simulate_click(copy.center(), Default::default());
        assert_eq!(
            ui.cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("run failed")
        );
    }
}
