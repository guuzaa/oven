#![cfg_attr(windows, windows_subsystem = "windows")]
mod input;
mod runtime;
mod transcript;
mod ui;

use gpui::{prelude::*, *};
use input::Field;
use oven_app::{AnswerResponse, AppPhase, Command, Input, UserResponse};
use runtime::{Frame, Row};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
};
use transcript::{FileList, Reading};
use ui::*;

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Chat,
    Setup,
    Models,
    Files,
}

struct Chat {
    root: PathBuf,
    frame: Frame,
    tx: mpsc::UnboundedSender<Command>,
    draft: Entity<Field>,
    answer: Entity<Field>,
    provider: Entity<Field>,
    key: Entity<Field>,
    endpoint: Entity<Field>,
    model: Entity<Field>,
    selected: Option<usize>,
    replied: Option<oven_app::UserRequestId>,
    options: ScrollHandle,
    list: ListState,
    files: FileList,
    reading: Reading,
    changes: Reading,
    last: String,
    panel: Panel,
}
impl Chat {
    fn title(&self) -> String {
        self.frame
            .history
            .rows
            .iter()
            .find(|r| r.label == "你")
            .map(|r| r.body.chars().take(48).collect())
            .filter(|t: &String| !t.is_empty())
            .unwrap_or_else(|| {
                if self.last.is_empty() {
                    "新会话".into()
                } else {
                    self.last.chars().take(48).collect()
                }
            })
    }
    fn update(&mut self, mut frame: Frame, cx: &mut App) {
        if frame
            .pending
            .as_ref()
            .is_some_and(|p| Some(p.id) == self.replied)
            && frame.error.is_none()
        {
            frame.pending = None;
        }
        if frame.error.is_some()
            && !self.last.is_empty()
            && self.frame.error.is_none()
            && self.frame.levels.phase.is_active()
            && self.draft.read(cx).text.is_empty()
        {
            self.draft.update(cx, |f, cx| f.set(self.last.clone(), cx));
        }
        if frame.pending.as_ref().map(|p| p.id) != self.frame.pending.as_ref().map(|p| p.id) {
            self.selected = None;
            self.options = ScrollHandle::new();
            self.answer.update(cx, |s, cx| s.set(String::new(), cx));
        }
        if self.panel == Panel::Setup
            && !frame.levels.provider.needs_setup()
            && frame.error.is_none()
            && (self.frame.levels.provider != frame.levels.provider
                || frame.notice != self.frame.notice)
        {
            self.panel = Panel::Chat;
            self.key.update(cx, |s, cx| s.set(String::new(), cx));
        }
        if !Arc::ptr_eq(&self.frame.history.files, &frame.history.files) {
            self.files.refresh(&frame.history.files);
        }
        self.frame = frame;
        let len = self.frame.history.rows.len() + usize::from(self.frame.levels.phase.is_active());
        let old = self.list.item_count();
        if len != old {
            self.list.splice(old.min(len)..old, len.saturating_sub(old))
        }
        if len > 0 {
            self.list
                .remeasure_items(old.min(len).saturating_sub(1)..len)
        }
    }
    fn command(&mut self, cmd: Command) {
        if self.tx.send(cmd).is_err() {
            self.frame.error = Some("会话已关闭".into())
        }
    }
    fn slash(&mut self, name: &str, args: String) {
        self.command(Command::Submit {
            input: Input::Slash {
                name: name.into(),
                args,
            },
        })
    }
    fn respond(&mut self, response: UserResponse) {
        if let Some(p) = self.frame.pending.take() {
            self.replied = Some(p.id);
            self.command(Command::Respond {
                request_id: p.id,
                response,
            })
        }
    }
    fn cancel(&mut self) {
        if let Some(turn_id) = self.frame.levels.phase.turn_id() {
            self.command(Command::Cancel { turn_id })
        } else if self.frame.levels.phase == AppPhase::Compacting {
            self.command(Command::CancelCompaction)
        }
    }
    fn send(&mut self, cx: &mut App) {
        if self.panel == Panel::Setup {
            let name = self.provider.read(cx).text.trim();
            let key = self.key.read(cx).text.trim();
            if name.is_empty()
                || key.is_empty()
                || name.contains(char::is_whitespace)
                || key.contains(char::is_whitespace)
            {
                self.frame.error = Some("请填写服务商和 API Key，字段内不能包含空格".into());
                return;
            }
            let endpoint = self.endpoint.read(cx).text.trim();
            if endpoint.contains(char::is_whitespace) {
                self.frame.error = Some("服务地址中不能包含空格".into());
                return;
            }
            let mut args = format!("name={name} api_key={key}");
            if !endpoint.is_empty() {
                args.push_str(&format!(" base_url={endpoint}"))
            }
            self.slash("setup", args);
            return;
        }
        if self.panel == Panel::Models {
            let model = self.model.read(cx).text.trim().to_string();
            if !model.is_empty() {
                self.slash("model", model);
                self.panel = Panel::Chat
            }
            return;
        }
        if self.panel != Panel::Chat {
            return;
        }
        if let Some(p) = &self.frame.pending {
            let text = self.answer.read(cx).text.trim();
            if p.free && !text.is_empty() {
                self.respond(UserResponse::Answer(AnswerResponse::Answered {
                    answer: text.into(),
                }))
            } else if let Some(i) = self.selected {
                self.respond(p.options[i].1.clone())
            }
            return;
        }
        if !self.frame.levels.phase.is_idle() {
            return;
        }
        if self.frame.levels.provider.needs_setup() {
            self.panel = Panel::Setup;
            return;
        }
        let text = self.draft.read(cx).text.clone();
        if text.trim().is_empty() {
            return;
        }
        self.last = text.clone();
        self.command(Command::Submit {
            input: Input::Chat(text),
        });
        self.draft.update(cx, |s, cx| s.set(String::new(), cx));
        self.list.set_follow_mode(FollowMode::Tail);
    }
}
struct Workers {
    rt: Runtime,
    quit: watch::Sender<bool>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}
impl Workers {
    fn shutdown(&self) {
        self.quit.send_replace(true);
        let tasks = std::mem::take(&mut *self.tasks.lock().unwrap());
        self.rt.block_on(async {
            for task in tasks {
                if let Err(e) = task.await {
                    eprintln!("{e}")
                }
            }
        });
    }
}
struct Desktop {
    workers: Arc<Workers>,
    focus: FocusHandle,
    chats: Vec<Chat>,
    active: Option<usize>,
    saved: Vec<(PathBuf, Vec<(String, String)>)>,
    loading: bool,
    error: Option<String>,
    tools: String,
    refocus: bool,
}
impl Desktop {
    fn reading_mut(&mut self) -> &mut Reading {
        let chat = &mut self.chats[self.active.unwrap()];
        if chat.panel == Panel::Files {
            &mut chat.changes
        } else {
            &mut chat.reading
        }
    }
    fn choose(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("打开项目".into()),
        });
        cx.spawn(async move |view, cx| {
            let picked = picker.await;
            let _ = view.update(cx, |s, cx| match picked {
                Ok(Ok(Some(mut paths))) => {
                    if let Some(root) = paths.pop() {
                        s.open(root, None, cx)
                    }
                }
                Ok(Err(e)) => {
                    s.error = Some(e.to_string());
                    cx.notify()
                }
                _ => {}
            });
        })
        .detach()
    }
    fn open(&mut self, root: PathBuf, id: Option<String>, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        if let Some(id) = &id
            && let Some(i) = self
                .chats
                .iter()
                .position(|c| c.frame.levels.session.id.as_ref() == Some(id))
        {
            self.active = Some(i);
            self.refocus = true;
            cx.notify();
            return;
        }
        self.loading = true;
        self.error = None;
        cx.notify();
        let (tx, rx) = oneshot::channel();
        let workers = &self.workers;
        workers
            .tasks
            .lock()
            .unwrap()
            .push(workers.rt.spawn(runtime::connect(
                root.clone(),
                id,
                workers.quit.subscribe(),
                tx,
            )));
        let dir = root.clone();
        let dir_copy = dir.clone();
        let saved = workers.rt.spawn(async move { runtime::saved(&dir).await });
        cx.spawn(async move |view, cx| {
            let result = saved.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = view.update(cx, |s, cx| {
                match result {
                    Ok(entries) => {
                        s.saved.retain(|(path, _)| path != &dir_copy);
                        s.saved.push((dir_copy, entries));
                    }
                    Err(e) => s.error = Some(e.to_string()),
                }
                cx.notify()
            });
        })
        .detach();
        cx.spawn(async move |view, cx| {
            let result = rx.await.map_err(anyhow::Error::from).and_then(|r| r);

            let Ok(Some((i, mut frames))) = view.update(cx, |s, cx| {
                s.loading = false;
                cx.notify();
                let conn = match result {
                    Ok(c) => c,
                    Err(e) => {
                        s.error = Some(e.to_string());
                        return None;
                    }
                };

                let frame = conn.frames.borrow().clone();
                let i = s.chats.len();
                let list = ListState::new(frame.history.rows.len(), ListAlignment::Top, px(300.));
                list.set_follow_mode(FollowMode::Tail);
                let weak = cx.weak_entity();
                list.set_scroll_handler(move |_, _, cx| {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                });
                let panel = if frame.levels.provider.needs_setup() {
                    Panel::Setup
                } else {
                    Panel::Chat
                };
                let provider = Field::new("服务商，例如 deepseek 或 openai", false, cx);
                if let Some(name) = &frame.levels.provider.name {
                    provider.update(cx, |s, cx| s.set(name.clone(), cx))
                }
                s.chats.push(Chat {
                    root,
                    tx: conn.send,
                    files: FileList::new(&frame.history.files),
                    frame,
                    list,
                    panel,
                    provider,
                    key: Field::new("API Key", true, cx),
                    endpoint: Field::new("Base URL（可选）", false, cx),
                    draft: Field::new("描述想完成的任务…", false, cx),
                    answer: Field::new("输入其他回答…", false, cx),
                    model: Field::new("输入模型 ID", false, cx),
                    selected: None,
                    replied: None,
                    options: ScrollHandle::new(),
                    reading: Reading::default(),
                    changes: Reading::default(),
                    last: String::new(),
                });
                s.active = Some(i);
                s.refocus = true;
                Some((i, conn.frames))
            }) else {
                return;
            };
            while frames.changed().await.is_ok() {
                let frame = frames.borrow_and_update().clone();
                if view
                    .update(cx, |s, cx| {
                        let chat = &mut s.chats[i];
                        let old = chat.panel;
                        let pending = chat.frame.pending.is_some();
                        let notify = frame.notice != chat.frame.notice;
                        chat.update(frame, cx);
                        if s.active == Some(i)
                            && (old != chat.panel || pending != chat.frame.pending.is_some())
                        {
                            s.refocus = true
                        }
                        if notify {
                            cx.spawn(async move |view, cx| {
                                cx.background_executor().timer(Duration::from_secs(4)).await;
                                let _ = view.update(cx, |_, cx| cx.notify());
                            })
                            .detach()
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach()
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        let c = &mut self.chats[i];
        if [
            &c.draft,
            &c.answer,
            &c.provider,
            &c.key,
            &c.endpoint,
            &c.model,
        ]
        .iter()
        .any(|f| f.read(cx).focus.is_focused(w) && f.read(cx).composing())
        {
            return;
        }
        let k = &e.keystroke;
        match k.key.as_str() {
            "escape" if c.panel != Panel::Chat => {
                c.panel = Panel::Chat;
                self.refocus = true
            }
            "escape" => c.cancel(),
            "tab" if c.panel == Panel::Setup => {
                let fields = [&c.provider, &c.key, &c.endpoint];
                let current = fields
                    .iter()
                    .position(|f| f.read(cx).focus.is_focused(w))
                    .unwrap_or(0);
                fields[(current + if k.modifiers.shift { 2 } else { 1 }) % 3]
                    .read(cx)
                    .focus
                    .clone()
                    .focus(w, cx)
            }
            "enter" if !k.modifiers.shift => {
                c.send(cx);
                self.refocus = true
            }
            "up" | "down" if c.panel == Panel::Chat && c.frame.pending.is_some() => {
                let n = c.frame.pending.as_ref().unwrap().options.len();
                c.selected = Some(match (k.key.as_str(), c.selected) {
                    ("up", Some(j)) => (j + n - 1) % n,
                    ("up", None) => n - 1,
                    (_, Some(j)) => (j + 1) % n,
                    _ => 0,
                });
                c.options.scroll_to_item(c.selected.unwrap());
            }
            "c" if k.modifiers.platform || k.modifiers.control => self.reading_mut().copy(cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify()
    }
}

fn main() -> anyhow::Result<()> {
    // Finder doesn't inherit the terminal's PATH. Set it before starting threads.
    #[cfg(target_os = "macos")]
    {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs: Vec<_> = std::env::split_paths(&path)
            .filter(|p| p.is_absolute())
            .collect();
        for bin in ["/usr/bin", "/bin", "/opt/homebrew/bin", "/usr/local/bin"] {
            let dir = PathBuf::from(bin);
            if !dirs.contains(&dir) {
                dirs.push(dir)
            }
        }
        // SAFETY: main has not started Tokio or the platform event loop yet.
        unsafe { std::env::set_var("PATH", std::env::join_paths(dirs)?) }
    }
    let rt = Runtime::new()?;
    if std::env::args().any(|a| a == "--check") {
        return rt.block_on(runtime::check());
    }
    let window_check = std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--window-check");
    let project = std::env::args_os()
        .nth(if window_check { 2 } else { 1 })
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .map(std::path::absolute)
        .transpose()?;
    let workers = Arc::new(Workers {
        rt,
        quit: watch::channel(false).0,
        tasks: Mutex::new(vec![]),
    });
    let owner = workers.clone();
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            let shutdown = owner.clone();
            cx.on_app_quit(move |_| {
                shutdown.shutdown();
                async {}
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(1080.), px(760.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(780.), px(580.))),
                    ..Default::default()
                },
                move |w, cx| {
                    w.set_window_title("Oven");
                    cx.new(move |cx| {
                        let focus = cx.focus_handle();
                        focus.focus(w, cx);
                        let mut desktop = Desktop {
                            workers: owner,
                            focus,
                            chats: vec![],
                            active: None,
                            saved: vec![],
                            loading: false,
                            error: None,
                            tools: runtime::tools(),
                            refocus: false,
                        };
                        if let Some(project) = project {
                            desktop.open(project, None, cx);
                        }
                        if window_check {
                            cx.spawn(async move |view, cx| {
                                cx.background_executor().timer(Duration::from_secs(3)).await;
                                let _ = view.update(cx, |s, cx| {
                                    assert!(
                                        !s.loading && s.error.is_none(),
                                        "window failed to load: {:?}",
                                        s.error
                                    );
                                    println!("Oven window ready, {} sessions", s.chats.len());
                                    cx.quit()
                                });
                            })
                            .detach();
                        }
                        desktop
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    workers.shutdown();
    Ok(())
}
