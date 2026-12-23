//! Window controller. Chat actions submit commands, views consume snapshots.
mod chat;
pub(crate) mod commands;
mod onboarding;
mod preferences;
mod sessions;
mod tasks;
mod usage;
mod view;
mod window;
mod workspace;

#[cfg(test)]
mod gpui_tests;
#[cfg(test)]
#[path = "../../benches/render/mod.rs"]
pub(crate) mod render_bench;
#[cfg(test)]
#[path = "../../tests/common/sample_history.rs"]
mod sample_history;
#[cfg(test)]
#[path = "../../tests/scenarios/mod.rs"]
mod scenarios;

use crate::{
    i18n::{Caption, Key, Locale},
    runtime::{self, Workers},
    ui::input::Field,
};
use chat::{
    Chat,
    activity::{self, Activity, Item},
    images,
    panels::Panel,
};
use commands::{app_menu, keyboard, menu};
use gpui::{prelude::*, *};
use preferences::{Dropdown, MODES, Section};
use sessions::{ChatId, Navigation, OpenRequest, sidebar};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};
use view::transcript::{FileList, Reading};
use workspace::{Dock, Tool};

const NOTICE_DURATION: Duration = Duration::from_secs(4);

pub struct Desktop {
    window: AnyWindowHandle,
    bar: Option<commands::Bar>,
    app_menu: Option<app_menu::Popup>,
    workers: Arc<Workers>,
    focus: FocusHandle,
    chats: BTreeMap<ChatId, Chat>,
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
    editor: Option<sessions::Editor>,
    menu: Option<menu::Menu>,
    error: Option<Caption>,
    usage: Option<usage::UsagePanel>,
    guide: Option<Box<onboarding::Guide>>,
    preferences: preferences::Preferences,
    lang: Locale,
    theme: crate::ui::Theme,
    failed_open: Option<OpenRequest>,
    refocus: bool,
    workspace_return: Option<WeakFocusHandle>,
    pictures: images::Pictures,
    preview: Option<oven_llm::ImageRef>,
    text_preview: Option<view::TextPreview>,
    copy_feedback: Option<Task<()>>,
}

impl Desktop {
    fn active_chat(&self) -> Option<&Chat> {
        self.chats.get(&self.active?)
    }

    fn active_chat_mut(&mut self) -> Option<&mut Chat> {
        self.chats.get_mut(&self.active?)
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
        let chat = self.active_chat_mut().unwrap();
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
}
