//! Window controller. Chat actions submit commands, views consume snapshots.
mod chat;
mod keyboard;
mod preferences;
mod sessions;
mod view;
use crate::{
    i18n::{Caption, Key, Locale},
    runtime::{self, Workers},
    ui::input::Field,
};
use chat::{Chat, MODES, Panel};
use gpui::{prelude::*, *};
use std::{path::PathBuf, sync::Arc, time::Duration};
use view::transcript::{FileList, Reading};

impl Global for Locale {}
pub struct Desktop {
    workers: Arc<Workers>,
    focus: FocusHandle,
    chats: Vec<Chat>,
    active: Option<usize>,
    saved: runtime::ProjectHistory,
    loading: bool,
    error: Option<Caption>,
    tools: Vec<(&'static str, bool)>,
    recent: Vec<PathBuf>,
    last_chat: std::collections::HashMap<PathBuf, usize>,
    expanded: std::collections::HashSet<PathBuf>,
    filtering: bool,
    preferences: preferences::Preferences,
    search: Entity<Field>,
    lang: Locale,
    theme: crate::ui::Theme,
    sidebar_open: bool,
    failed_open: Option<(PathBuf, Option<String>)>,
    refocus: bool,
}
impl Desktop {
    pub fn new(
        owner: Arc<Workers>,
        project: Option<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let search = Field::new(Key::Search, false, cx);
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        let mut desktop = Desktop {
            theme: crate::ui::Theme::new(w.appearance()),
            search,
            lang: *cx.global::<Locale>(),
            recent: vec![],
            expanded: Default::default(),
            filtering: false,
            last_chat: Default::default(),
            preferences: preferences::Preferences::new(cx),
            sidebar_open: true,
            failed_open: None,
            workers: owner,
            focus,
            chats: vec![],
            active: None,
            saved: Default::default(),
            loading: false,
            error: None,
            tools: runtime::tools(),
            refocus: false,
        };
        // Relative timestamps should advance even when all chats are idle.
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                if view
                    .update(cx, |s, cx| {
                        if s.sidebar_open && (!s.expanded.is_empty() || s.filtering) {
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let task = desktop.workers.rt.spawn(runtime::recent());
        cx.spawn(async move |view, cx| {
            if let Ok(recent) = task.await {
                let _ = view.update(cx, |s, cx| {
                    for root in recent {
                        if !s.recent.contains(&root) {
                            s.recent.push(root)
                        }
                    }
                    s.load_history(s.recent.clone(), cx);
                    cx.notify()
                });
            }
        })
        .detach();
        if let Some(project) = project {
            desktop.switch_project(project, cx);
        }

        desktop
    }

    fn switch_language(&mut self, cx: &mut Context<Self>) {
        self.lang = self.lang.other();
        cx.set_global(self.lang);
        for chat in &self.chats {
            chat.list.remeasure();
            chat.files.state.remeasure();
        }
        self.persist(
            runtime::Preference::Language(self.lang),
            Key::SaveFailed,
            cx,
        );
        cx.refresh_windows();
        cx.notify()
    }
    fn persist(&self, change: runtime::Preference, error: Key, cx: &mut Context<Self>) {
        let save = self.workers.save(change);
        cx.spawn(async move |view, cx| {
            if !matches!(save.await, Ok(Ok(()))) {
                let _ = view.update(cx, |s, cx| {
                    s.error = Some(error.into());
                    cx.notify()
                });
            }
        })
        .detach();
    }

    fn activate(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(previous) = self.active {
            self.chats[previous].mode_cursor = None
        }
        self.preferences.open = false;
        let root = self.chats[i].root.clone();
        self.last_chat.insert(root.clone(), i);
        self.expanded.insert(root.clone());
        if !self.recent.contains(&root) {
            self.recent.insert(0, root.clone());
            self.load_history(vec![root.clone()], cx);
        }
        if self.active.is_none_or(|j| self.chats[j].root != root) {
            self.persist(runtime::Preference::Project(root), Key::RecentFailed, cx);
        }
        self.clear_search(cx);
        self.active = Some(i);
        self.refocus = true;
        self.error = None;
        self.failed_open = None;
        cx.notify();
    }

    fn reading_mut(&mut self) -> &mut Reading {
        let chat = &mut self.chats[self.active.unwrap()];
        if chat.panel == Panel::Files {
            &mut chat.changes
        } else {
            &mut chat.reading
        }
    }
    fn switch_project(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let root = root.canonicalize().unwrap_or(root);
        if let Some(&i) = self.last_chat.get(&root) {
            self.activate(i, cx)
        } else {
            self.open(root, None, cx)
        }
    }
    fn choose(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.lang.get(Key::Open).into()),
        });
        cx.spawn(async move |view, cx| {
            let picked = picker.await;
            let _ = view.update(cx, |s, cx| match picked {
                Ok(Ok(Some(mut paths))) => {
                    if let Some(root) = paths.pop() {
                        s.switch_project(root, cx)
                    }
                }
                Ok(Err(e)) => {
                    s.error = Some(e.to_string().into());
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
            self.activate(i, cx);
            return;
        }
        self.failed_open = None;
        self.loading = true;
        self.error = None;
        cx.notify();
        let workers = &self.workers;
        let rx = workers.open(root.clone(), id.clone());
        cx.spawn(async move |view, cx| {
            let result = rx.await.map_err(anyhow::Error::from).and_then(|r| r);

            let Ok(Some((i, mut frames))) = view.update(cx, |s, cx| {
                s.loading = false;
                cx.notify();
                let conn = match result {
                    Ok(c) => c,
                    Err(e) => {
                        s.error = Some(match e.downcast_ref::<runtime::OpenError>() {
                            Some(error) => error.0.into(),
                            None => e.to_string().into(),
                        });
                        s.failed_open = Some((root, id));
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
                let model = Field::new(Key::FilterModels, false, cx);
                let provider = Field::new(Key::Provider, false, cx);
                cx.observe(&provider, |_, _, cx| cx.notify()).detach();
                cx.observe(&model, |_, _, cx| cx.notify()).detach();
                if let Some(name) = &frame.levels.provider.name {
                    provider.update(cx, |s, cx| s.set(name.clone(), cx))
                }
                s.chats.push(Chat {
                    modified: s
                        .saved
                        .get(&root)
                        .and_then(|entries| {
                            entries.iter().find(|item| Some(&item.id) == id.as_ref())
                        })
                        .map(|item| item.modified),
                    root,
                    tx: conn.send,
                    files: FileList::new(&frame.history.files),
                    frame,
                    list,
                    panel,
                    provider,
                    key: Field::new(Key::ApiCredential, true, cx),
                    endpoint: Field::new(Key::Endpoint, false, cx),
                    draft: Field::new(Key::Draft, false, cx),
                    answer: Field::new(Key::AnswerHint, false, cx),
                    model,
                    selected: None,
                    mode_cursor: None,
                    replied: None,
                    question: ScrollHandle::new(),
                    options: ScrollHandle::new(),
                    configuring: false,
                    reading: Reading::default(),
                    changes: Reading::default(),
                    last: String::new(),
                });
                s.activate(i, cx);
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
                        let pending = chat.frame.pending.as_ref().map(|p| p.id);
                        let notify = frame.notice != chat.frame.notice;
                        chat.update(frame, cx);
                        if s.active == Some(i)
                            && !s.preferences.open
                            && !s.filtering
                            && (old != chat.panel
                                || pending != chat.frame.pending.as_ref().map(|p| p.id))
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
}
impl Desktop {
    // Exercise a full GUI -> worker -> snapshot round trip without a model request.
    pub fn check_window(
        &mut self,
        requested: &mut Option<oven_app::AgentMode>,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        if self.loading {
            return None;
        }
        if self.error.is_some() || self.chats.len() != 1 {
            return Some(false);
        }
        let chat = &mut self.chats[0];
        if chat.frame.error.is_some() {
            return Some(false);
        }
        if let Some(mode) = *requested {
            return (chat.frame.levels.mode == mode).then_some(true);
        }
        let next = if chat.frame.levels.mode == oven_app::AgentMode::Plan {
            oven_app::AgentMode::Agent
        } else {
            oven_app::AgentMode::Plan
        };
        chat.panel = Panel::Chat;
        chat.select_mode(next);
        *requested = Some(next);
        cx.notify();
        None
    }
}
