use super::{Desktop, Field, Key, keyboard};
use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, TimeZone, Timelike};
use gpui::{App, Context, Entity, Keystroke, Task, Window};
use oven_client::schedule::{self, Operation, Schedule, Timing};
use std::{path::PathBuf, time::Duration};

pub(super) struct Panel {
    pub tasks: Vec<Schedule>,
    pub form: Option<Form>,
    pub error: Option<String>,
    pub saving: bool,
    request: Option<Task<()>>,
    _refresh: Task<()>,
}

#[derive(Clone, Copy, PartialEq)]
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
}

impl Form {
    fn operation(&self, cx: &App) -> Option<Operation> {
        let name = self.name.read(cx).text.trim();
        let prompt = self.prompt.read(cx).text.trim();
        if name.is_empty() || prompt.is_empty() {
            return None;
        }
        Some(Operation::Save {
            id: self.id.clone(),
            task: schedule::Task {
                name: name.to_owned(),
                root: self.root.clone(),
                prompt: prompt.to_owned(),
                timing: self.frequency.parse(&self.time.read(cx).text)?,
            },
        })
    }
}

impl Desktop {
    pub(super) fn show_schedules(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.clear_search(cx);
        if let Some(session) = self.active_session_mut() {
            session.close_pickers()
        }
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
                    Err(error) => panel.error = Some(error.to_string()),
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
        });
        panel.error = None;
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn save_schedule(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.schedules else {
            return;
        };
        let Some(op) = panel.form.as_ref().and_then(|f| f.operation(cx)) else {
            panel.error = Some(self.lang.get(Key::ScheduleInvalid).to_owned());
            cx.notify();
            return;
        };
        self.schedule_request(op, cx);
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
        match k.key.as_str() {
            "escape" => self.back_schedule(cx),
            "n" if form.is_none() => self.edit_schedule(None, cx),
            "r" if form.is_none() => self.schedule_request(Operation::List, cx),
            "tab" if let Some(f) = form => {
                keyboard::cycle_focus(&[&f.name, &f.prompt, &f.time], k.modifiers.shift, w, cx);
                cx.notify();
            }
            "enter" if form.is_some() && (k.modifiers.platform || k.modifiers.control) => {
                self.save_schedule(cx)
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}
