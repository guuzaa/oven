//! Window controller. Chat actions submit commands, views consume snapshots.
mod activity;
mod branch;
mod chat;
mod extensions;
mod handoff;
mod images;
mod keyboard;
mod mentions;
mod menu;
mod preferences;
mod provider;
mod sessions;
mod view;
mod window_check;
use crate::{
    i18n::{Caption, Key, Locale},
    runtime::{self, Workers},
    ui::input::Field,
};
use activity::{Activity, Item};
use chat::{Chat, MODES, Panel};
use gpui::{prelude::*, *};
use preferences::Section;
use sessions::{ChatId, Navigation};
use std::{path::PathBuf, sync::Arc, time::Duration};
use view::transcript::{FileList, Reading};
pub(crate) use window_check::WindowCheck;

const NOTICE_DURATION: Duration = Duration::from_secs(4);

impl Global for Locale {}
pub struct Desktop {
    workers: Arc<Workers>,
    focus: FocusHandle,
    chats: std::collections::BTreeMap<ChatId, Chat>,
    active: Option<ChatId>,
    saved: runtime::ProjectHistory,
    groups: std::cell::OnceCell<Vec<sessions::Group>>,
    navigation: Navigation,
    pins: sessions::Pins,
    deleting: Option<PathBuf>,
    branching: bool,
    editor: Option<branch::Editor>,
    menu: Option<menu::Menu>,
    search_target: Option<sessions::Target>,
    tree_scroll: ScrollHandle,
    error: Option<Caption>,
    recent: Vec<PathBuf>,
    expanded: std::collections::HashSet<PathBuf>,
    session_limits: std::collections::HashMap<PathBuf, usize>,
    filtering: bool,
    preferences: preferences::Preferences,
    search: Entity<Field>,
    lang: Locale,
    theme: crate::ui::Theme,
    sidebar_open: bool,
    failed_open: Option<(PathBuf, Option<String>, Option<branch::Draft>)>,
    refocus: bool,
    preview: Option<oven_llm::ImageRef>,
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
        cx.observe(&search, |s: &mut Self, _, cx| {
            s.groups.take();
            s.search_target = None;
            s.tree_scroll.set_offset(Point::default());
            cx.notify()
        })
        .detach();
        let mut desktop = Desktop {
            theme: crate::ui::Theme::new(w.appearance()),
            search,
            lang: *cx.global::<Locale>(),
            recent: vec![],
            expanded: Default::default(),
            session_limits: Default::default(),
            filtering: false,
            preferences: preferences::Preferences::new(cx),
            sidebar_open: true,
            failed_open: None,
            workers: owner,
            focus,
            chats: Default::default(),
            active: None,
            saved: Default::default(),
            groups: Default::default(),
            navigation: Default::default(),
            pins: sessions::Pins::load(),
            deleting: None,
            branching: false,
            editor: None,
            menu: None,
            search_target: None,
            tree_scroll: ScrollHandle::new(),
            error: None,
            preview: None,
            refocus: false,
        };
        desktop.check_environment(cx);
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
                    s.groups.take();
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

    fn switch_language(&mut self, lang: Locale, cx: &mut Context<Self>) {
        if self.lang == lang {
            return;
        }
        self.groups.take();
        self.lang = lang;
        cx.set_global(self.lang);
        for chat in self.chats.values() {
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

    fn activate(&mut self, i: ChatId, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get_mut(&i) else {
            return;
        };
        if chat.pending().is_some() {
            chat.switch_panel(Panel::Chat);
        }
        let root = chat.root.clone();
        self.navigation.cancel();
        if let Some(previous) = self.active {
            let previous = self.chats.get_mut(&previous).unwrap();
            previous.leave_settings(cx);
            previous.mode_cursor = None
        }
        self.preferences.open = false;
        self.navigation.touch(i);
        self.groups.take();
        self.expanded.insert(root.clone());
        if !self.recent.contains(&root) {
            self.recent.insert(0, root.clone());
            self.load_history(vec![root.clone()], cx);
        }
        if self.active.is_none_or(|j| self.chats[&j].root != root) {
            self.persist(runtime::Preference::Project(root), Key::RecentFailed, cx);
        }
        self.clear_search(cx);
        self.editor = None;
        self.menu = None;
        self.active = Some(i);
        self.trim_chats(cx);
        self.refocus = true;
        self.error = None;
        self.failed_open = None;
        cx.notify();
    }

    fn reading_mut(&mut self) -> &mut Reading {
        let chat = self.chats.get_mut(&self.active.unwrap()).unwrap();
        if chat.panel == Panel::Patch {
            &mut chat.patch.reading
        } else if chat.panel == Panel::Files {
            &mut chat.changes
        } else {
            &mut chat.reading
        }
    }
    fn switch_project(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let root = root.canonicalize().unwrap_or(root);
        if let Some(i) = self
            .navigation
            .most_recent(|id| self.chats[&id].root == root)
        {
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
        self.open_with_draft(root, id, None, cx)
    }
    fn open_with_draft(
        &mut self,
        root: PathBuf,
        id: Option<String>,
        draft: Option<branch::Draft>,
        cx: &mut Context<Self>,
    ) {
        if self.deleting.as_ref() == Some(&root) {
            return;
        }
        if let Some(id) = &id
            && let Some(i) = self
                .chats
                .iter()
                .find_map(|(&i, c)| (c.frame.levels.session.id.as_ref() == Some(id)).then_some(i))
        {
            self.activate(i, cx);
            return;
        }
        if id
            .as_ref()
            .is_some_and(|key| self.navigation.removed.contains(key))
        {
            return;
        }
        self.failed_open = None;
        self.error = None;
        cx.notify();
        let Some(i) = self.navigation.begin(id.as_deref()) else {
            return;
        };
        let prior = self.navigation.take_shutdown(id.as_deref());
        let (rx, done) = self.workers.open(root.clone(), id.clone(), prior);
        cx.spawn(async move |view, cx| {
            let result = rx.await.map_err(anyhow::Error::from).and_then(|r| r);

            let Ok(Some((i, mut frames))) = view.update(cx, |s, cx| {
                if !s.navigation.finish(i, id.as_deref()) {
                    if result.is_ok() {
                        drop(result);
                        s.navigation.track_shutdown(id, done);
                    }
                    return None;
                }
                cx.notify();
                let conn = match result {
                    Ok(c) => c,
                    Err(e) => {
                        s.error = Some(match e.downcast_ref::<runtime::OpenError>() {
                            Some(error) => error.0.into(),
                            None => e.to_string().into(),
                        });
                        s.failed_open = Some((root, id, draft));
                        return None;
                    }
                };

                // A new branch may open before its first background history scan.
                let modified = match &id {
                    None => Some(std::time::SystemTime::now()),
                    Some(id) => s
                        .saved
                        .get(&root)
                        .and_then(|entries| entries.iter().find(|item| &item.id == id))
                        .map(|item| item.modified)
                        .or_else(|| Some(std::time::SystemTime::now())),
                };
                let frame = conn.frames.borrow().clone();
                s.chats.insert(
                    i,
                    Chat::new(root, modified, frame, conn.send, conn.memory, done, cx),
                );
                cx.subscribe(
                    &s.chats[&i].composer.draft,
                    move |s, _, event: &crate::ui::input::PasteImage, cx| {
                        s.paste_image(i, event.0.clone(), cx);
                    },
                )
                .detach();
                cx.observe(&s.chats[&i].composer.draft, move |s, _, cx| {
                    s.refresh_mentions(i, cx);
                    cx.notify();
                })
                .detach();
                if let Some(branch::Draft { text, images }) = draft {
                    s.chats.get_mut(&i).unwrap().composer.images = images;
                    s.chats[&i]
                        .composer
                        .draft
                        .update(cx, |f, cx| f.set(text, cx));
                }
                s.activate(i, cx);
                Some((i, conn.frames))
            }) else {
                return;
            };
            while frames.changed().await.is_ok() {
                let frame = frames.borrow_and_update().clone();
                if view
                    .update(cx, |s, cx| {
                        let Some(chat) = s.chats.get_mut(&i) else {
                            return;
                        };
                        let old = chat.panel;
                        let pending = chat.pending().map(|p| p.id);
                        let notify = frame.notice != chat.frame.notice;
                        if !Arc::ptr_eq(&frame.history, &chat.frame.history)
                            || frame.levels.session.id != chat.frame.levels.session.id
                        {
                            s.groups.take();
                        }
                        chat.update(frame, cx);
                        if s.active == Some(i)
                            && !s.preferences.open
                            && !s.filtering
                            && (old != chat.panel || pending != chat.pending().map(|p| p.id))
                        {
                            s.refocus = true
                        }
                        s.promote_pin(i, cx);
                        s.trim_chats(cx);
                        if notify {
                            cx.spawn(async move |view, cx| {
                                cx.background_executor().timer(NOTICE_DURATION).await;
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
