//! Window controller. Chat actions submit commands, views consume snapshots.
mod activity;
mod attachments;
mod branch;
mod chat;
mod connection;
use connection::OpenRequest;
mod app_menu;
pub(crate) mod commands;
mod extensions;
#[cfg(test)]
mod gpui_tests;
mod handoff;
mod images;
mod keyboard;
#[cfg(target_os = "macos")]
mod macos;
mod mcp;
mod memory;
mod mentions;
mod menu;
mod preferences;
mod provider;
#[cfg(test)]
#[path = "../../benches/render/mod.rs"]
pub(crate) mod render_bench;
#[cfg(test)]
#[path = "../../tests/common/sample_history.rs"]
mod sample_history;
#[cfg(test)]
#[path = "../../tests/scenarios/mod.rs"]
mod scenarios;
mod sessions;
mod sidebar;
mod tasks;
mod view;
mod workspace;
use crate::{
    i18n::{Caption, Key, Locale},
    runtime::{self, Workers},
    ui::input::Field,
};
use activity::{Activity, Item};
use workspace::{Dock, Tool};
mod panels;
mod patch;
mod titles;
mod trace;
mod usage;
use chat::Chat;
use gpui::{prelude::*, *};
use panels::Panel;
use preferences::{Dropdown, MODES, Section};
use sessions::{ChatId, Navigation};
use std::{path::PathBuf, sync::Arc, time::Duration};
use view::transcript::{FileList, Reading};

const NOTICE_DURATION: Duration = Duration::from_secs(4);

pub struct Desktop {
    bar: Option<commands::Bar>,
    app_menu: Option<app_menu::Popup>,
    workers: Arc<Workers>,
    focus: FocusHandle,
    chats: std::collections::BTreeMap<ChatId, Chat>,
    active: Option<ChatId>,
    git_branch: Option<String>,
    branch_revision: u64,
    navigation: Navigation,
    #[cfg(test)]
    pub(crate) render_check: Option<render_bench::RenderCheck>,
    regions: view::Regions,
    sidebar: sidebar::Sidebar,
    #[cfg(target_os = "macos")]
    glass: Option<NativeView>,
    chat_layout: view::layout::ChatLayout,
    deleting: Option<PathBuf>,
    branching: bool,
    editor: Option<branch::Editor>,
    menu: Option<menu::Menu>,
    error: Option<Caption>,
    usage: Option<usage::UsagePanel>,
    preferences: preferences::Preferences,
    lang: Locale,
    theme: crate::ui::Theme,
    failed_open: Option<OpenRequest>,
    refocus: bool,
    workspace_return: Option<WeakFocusHandle>,
    preview: Option<oven_llm::ImageRef>,
}
impl Desktop {
    pub(crate) fn project_ready(&self) -> Option<bool> {
        if self.navigation.loading() || self.refocus {
            return None;
        }
        Some(
            self.error.is_none()
                && self
                    .active
                    .is_some_and(|id| self.chats[&id].error().is_none()),
        )
    }

    fn follow_directory(&self, cx: &mut Context<Self>) {
        let (tx, mut directory) = tokio::sync::watch::channel(Vec::new());
        self.workers.rt.spawn(async move {
            while !tx.is_closed() {
                if oven_client::directory(tx.clone()).await.is_ok() {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
        cx.spawn(async move |view, cx| {
            while directory.changed().await.is_ok() {
                let list = directory.borrow_and_update().clone();
                if view
                    .update(cx, |s, cx| {
                        let roots = s.sidebar.directory(list);
                        s.mark_active_read();
                        s.sync_saved_chats(cx);
                        s.load_history(roots, cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    fn refresh_timestamps(&mut self, cx: &mut Context<Self>) {
        if self.sidebar.timestamps_visible() {
            self.sidebar.revision += 1;
            cx.notify();
        }
    }

    pub fn new(
        owner: Arc<Workers>,
        startup: runtime::Startup,
        pins: std::collections::BTreeSet<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            view.update(cx, |s, cx| s.confirm_window_close(w, cx))
                .unwrap_or(true)
        });
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let mut desktop = Desktop {
            theme: crate::ui::current_theme(w, cx),
            lang: *cx.global::<Locale>(),
            usage: None,
            preferences: Default::default(),
            failed_open: None,
            bar: None,
            app_menu: None,
            workers: owner,
            focus,
            chats: Default::default(),
            active: None,
            git_branch: None,
            branch_revision: 0,
            navigation: Default::default(),
            #[cfg(test)]
            render_check: None,
            regions: view::Regions::new(cx),
            sidebar: sidebar::Sidebar::new(pins, cx),
            #[cfg(target_os = "macos")]
            glass: None,
            chat_layout: view::layout::ChatLayout::new(cx.global()),
            deleting: None,
            branching: false,
            editor: None,
            menu: None,
            error: None,
            preview: None,
            refocus: false,
            workspace_return: None,
        };
        #[cfg(target_os = "macos")]
        if !cx.is_test() {
            desktop.sync_display_options(w, cx);
            cx.observe_window_activation(w, |s, w, cx| {
                if w.is_window_active() {
                    s.sync_display_options(w, cx);
                }
            })
            .detach();
        }
        if !cx.is_test() {
            desktop.follow_directory(cx);
        }
        // Relative timestamps should advance even when all chats are idle.
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                if view.update(cx, Self::refresh_timestamps).is_err() {
                    break;
                }
            }
        })
        .detach();
        let runtime::Startup {
            mut opening,
            mut recent,
            mut history,
        } = startup;
        // When the project is ready, paint it in the first frame. Slow
        // lookups remain cancellable through the normal navigation path.
        if let Ok(project) = opening.try_recv() {
            if let Some(project) = project {
                let id = desktop.navigation.begin(None).unwrap();
                desktop.resume_open(id, project, cx);
            }
        } else {
            let id = desktop.navigation.begin(None).unwrap();
            Self::on_task(opening, cx, move |s, result, cx| {
                if let Ok(Some(project)) = result {
                    s.resume_open(id, project, cx);
                } else {
                    s.navigation.finish(id, None);
                }
            });
        }

        if let Ok(roots) = recent.try_recv() {
            desktop.sidebar.merge_recent(roots);
        } else {
            Self::on_task(recent, cx, |s, result, _| {
                s.sidebar.merge_recent(result.unwrap_or_default());
            });
        }
        if let Ok(result) = history.try_recv() {
            desktop.finish_startup_history(result, cx);
        } else {
            Self::on_result(history, cx, Self::finish_startup_history);
        }
        desktop
    }

    fn finish_startup_history(
        &mut self,
        result: anyhow::Result<runtime::ProjectHistory>,
        cx: &mut Context<Self>,
    ) {
        match self.sidebar.finish_startup_history(result) {
            Ok(missing) if !missing.is_empty() => self.load_history(missing, cx),
            Ok(_) => {}
            Err(error) => self.error = Some(error.to_string().into()),
        }
    }

    fn switch_language(&mut self, lang: Locale, cx: &mut Context<Self>) {
        if self.lang == lang {
            return;
        }
        self.sidebar.invalidate();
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
    // Only explicit layout changes should become defaults for future chats.
    fn remember_layout(
        &self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut runtime::preferences::Layout),
    ) {
        let previous = *cx.global::<runtime::preferences::Layout>();
        let mut layout = previous;
        change(&mut layout);
        if layout != previous {
            cx.set_global(layout);
            self.persist(
                runtime::Preference::Layout {
                    previous,
                    current: layout,
                },
                Key::SaveFailed,
                cx,
            );
        }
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
        if self.active != Some(i)
            && let Some(chat) = self.chats.get(&i)
            && chat.read_only()
            && let Some(retry) = &chat.retry_writer
        {
            retry.notify_one();
        }
        self.show_chat(i, cx);
    }

    fn show_chat(&mut self, i: ChatId, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get_mut(&i) else {
            return;
        };
        if chat.pending().is_some() {
            chat.switch_panel(Panel::Chat);
        }
        self.leave_memory();
        self.navigation.cancel();
        if let Some(previous) = self.active {
            let previous = self.chats.get_mut(&previous).unwrap();
            previous.leave_settings(cx);
            previous.close_pickers()
        }
        self.preferences.dropdown = None;
        self.preferences.open = false;
        self.clear_search(cx);
        self.editor = None;
        self.menu = None;
        self.set_active(Some(i), cx);
        self.trim_chats(cx);
        self.error = None;
        self.failed_open = None;
        cx.notify();
    }

    fn mark_active_read(&mut self) {
        if let Some(i) = self.active
            && let Some(id) = self.chats[&i].frame.levels.session.id.as_deref()
        {
            self.sidebar.mark_read(id);
        }
    }

    fn set_active(&mut self, next: Option<ChatId>, cx: &mut Context<Self>) {
        let previous = std::mem::replace(&mut self.active, next);
        self.mark_active_read();
        if previous != next {
            if let Some(chat) = previous.and_then(|i| self.chats.get(&i))
                && let Some(visible) = &chat.visible
            {
                visible.send_replace(false);
            }
            if let Some(chat) = next.and_then(|i| self.chats.get_mut(&i))
                && let Some(visible) = &chat.visible
            {
                visible.send_replace(true);
            }
        }
        self.workspace_return = None;
        self.refocus = true;
        self.git_branch = None;
        let Some(id) = next else { return };
        if self.chats[&id].tx.is_closed() {
            self.reconnect_chat(id, cx);
        }
        self.navigation.touch(id);
        let root = self.chats[&id].root.clone();
        if self.sidebar.activate(&root) {
            self.load_history(vec![root.clone()], cx);
        }
        if previous
            .and_then(|i| self.chats.get(&i))
            .is_none_or(|c| c.root != root)
        {
            self.persist(runtime::Preference::Project(root), Key::RecentFailed, cx);
        }
        self.refresh_branch(id, cx);
    }

    fn refresh_branch(&mut self, i: ChatId, cx: &mut Context<Self>) {
        let root = self.chats[&i].root.clone();
        self.branch_revision += 1;
        let revision = self.branch_revision;
        let job = self
            .workers
            .rt
            .spawn(async move { runtime::patch::branch(&root).await });
        Self::on_task(job, cx, move |s, result, _| {
            if s.active == Some(i) && revision == s.branch_revision {
                s.git_branch = result.ok().flatten();
            }
        });
    }

    fn chat_action(&mut self, id: ChatId, cx: &mut App, action: impl FnOnce(&mut Chat, &mut App)) {
        let Some(chat) = self.chats.get_mut(&id) else {
            return;
        };
        let previous = chat.submission();
        action(chat, cx);
        if previous != chat.submission() {
            self.sidebar.invalidate();
        }
        self.refocus = true;
    }

    fn reading_mut(&mut self) -> &mut Reading {
        let chat = self.chats.get_mut(&self.active.unwrap()).unwrap();
        let panel = if chat.panel() == Panel::Chat && chat.dock.open {
            chat.dock.selection
        } else {
            chat.panel()
        };
        if panel == Panel::Patch {
            &mut chat.patch.reading
        } else if panel == Panel::Files {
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
}
