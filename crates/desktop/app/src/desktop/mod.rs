//! Window controller. Session actions submit commands, views consume snapshots.
pub(crate) mod commands;
mod drafts;
mod environment;
mod onboarding;
mod permissions;
mod preferences;
mod schedules;
mod session;
mod sessions;
mod skills;
mod tasks;
mod usage;
mod view;
mod window;
mod workbench;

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
use commands::{app_menu, keyboard, menu};
use gpui::{prelude::*, *};
use preferences::{Dropdown, Section};
use session::{
    Session,
    activity::{self, Activity, Item},
    images,
    panels::Panel,
};
use sessions::{LocalSessionId, Navigation, OpenRequest, sidebar};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};
use view::transcript::{FileList, Reading};
use workbench::{Dock, Tool};

const NOTICE_DURATION: Duration = Duration::from_secs(4);

pub struct Desktop {
    window: AnyWindowHandle,
    bar: Option<commands::Bar>,
    app_menu: Option<app_menu::Popup>,
    workers: Arc<Workers>,
    focus: FocusHandle,
    sessions: BTreeMap<LocalSessionId, Session>,
    active: Option<LocalSessionId>,
    git_branch: Option<String>,
    branch_revision: u64,
    navigation: Navigation,
    #[cfg(test)]
    pub(crate) render_check: Option<render_bench::RenderCheck>,
    regions: view::Regions,
    sidebar: sidebar::Sidebar,
    #[cfg(target_os = "macos")]
    glass: Option<NativeView>,
    session_layout: view::layout::SessionLayout,
    deleting: Option<PathBuf>,
    branching: bool,
    editor: Option<sessions::Editor>,
    menu: Option<menu::Menu>,
    error: Option<window::WindowError>,
    schedules: Option<schedules::Panel>,
    usage: Option<usage::UsagePanel>,
    skills: Option<Box<skills::Skills>>,
    guide: Option<Box<onboarding::Guide>>,
    preferences: preferences::Preferences,
    lang: Locale,
    theme: crate::ui::Theme,
    project_review: Option<Box<environment::Review>>,
    refocus: bool,
    workbench_return: Option<WeakFocusHandle>,
    pictures: images::Pictures,
    preview: Option<images::Preview>,
    text_preview: Option<view::TextPreview>,
    confirmation: Option<(Key, Task<()>)>,
}

impl Desktop {
    fn request_refocus(&mut self, cx: &mut Context<Self>) {
        self.refocus = true;
        cx.notify();
    }

    fn showing_workspace(&self) -> bool {
        self.skills.is_none() && !self.in_settings()
    }

    fn extension_root(&self) -> Option<PathBuf> {
        self.active_session()
            .filter(|s| !s.frame.guard_context())
            .map(|s| s.root.clone())
    }

    fn active_session(&self) -> Option<&Session> {
        self.sessions.get(&self.active?)
    }

    fn active_session_mut(&mut self) -> Option<&mut Session> {
        self.sessions.get_mut(&self.active?)
    }

    fn session_action(
        &mut self,
        id: LocalSessionId,
        cx: &mut App,
        action: impl FnOnce(&mut Session, &mut App),
    ) {
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        let previous = session.submission();
        let pending = session.pending().is_some();
        action(session, cx);
        if previous != session.submission() || pending != session.pending().is_some() {
            self.sidebar.invalidate();
        }
        self.refocus = true;
    }

    fn reading_mut(&mut self) -> &mut Reading {
        let id = self.reading_id().unwrap();
        let session = self.sessions.get_mut(&id).unwrap();
        let panel = if session.panel() == Panel::Session && session.dock.open {
            session.dock.selection
        } else {
            session.panel()
        };
        if panel == Panel::Patch {
            &mut session.patch.reading
        } else if panel == Panel::Files {
            &mut session.changes
        } else {
            &mut session.reading
        }
    }
}
