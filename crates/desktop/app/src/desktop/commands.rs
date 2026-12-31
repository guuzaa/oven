//! Shared desktop menu actions. GPUI validates each action against the focused element's
//! dispatch path, so unavailable commands have no listener on that path.
pub(super) mod app_menu;
pub(crate) mod bindings;
pub(super) mod keyboard;
pub(super) mod menu;

use super::*;
use crate::i18n::error::describe;
use gpui::MenuItem as M;
use oven_app::AgentMode;
use runtime::preferences::{Appearance, General};

actions!(
    oven,
    [
        Quit,
        Hide,
        HideOthers,
        ShowAll,
        Close,
        Minimize,
        Zoom,
        Front,
        FullScreen,
        About,
        CheckUpdates,
        Settings,
        OpenFolder,
        NewSession,
        Find,
        ToggleWorkbench,
        Sidebar,
        Usage,
        OpenSkills,
        ScheduledTasks,
        Reveal,
        Terminal,
        Rename,
        Pin,
        Model,
        Attach,
        Stop,
        Emoji,
        Undo,
        Redo,
        Cut,
        CopyText,
        Paste,
        SelectAll,
        DraftBold,
        DraftItalic,
        DraftCode,
    ]
);

#[derive(Clone, PartialEq, Action)]
#[action(no_json)]
struct Recent(PathBuf);
#[derive(Clone, PartialEq, Action)]
#[action(no_json)]
pub(super) struct Mode(pub(super) AgentMode);
#[derive(Clone, PartialEq, Action)]
#[action(no_json)]
pub(super) struct ThemeChoice(pub(super) Appearance);
#[derive(Clone, Copy, PartialEq, Action)]
#[action(no_json)]
enum Link {
    Docs,
    Website,
    Repository,
    Releases,
    Feedback,
}

impl Link {
    fn url(self) -> &'static str {
        match self {
            Self::Docs => "https://github.com/guuzaa/oven/blob/master/docs/desktop.md",
            Self::Website => preferences::ABOUT_LINKS[0],
            Self::Repository => preferences::ABOUT_LINKS[1],
            Self::Releases => "https://github.com/guuzaa/oven/releases",
            Self::Feedback => "https://github.com/guuzaa/oven/issues/new",
        }
    }
}

pub(crate) fn install(cx: &mut App) {
    let mac = cfg!(target_os = "macos");
    let bindings = [
        ("secondary-z", Undo.boxed_clone()),
        ("secondary-shift-z", Redo.boxed_clone()),
        ("secondary-x", Cut.boxed_clone()),
        ("secondary-c", CopyText.boxed_clone()),
        ("secondary-v", Paste.boxed_clone()),
        ("secondary-a", SelectAll.boxed_clone()),
    ]
    .map(|(keys, action)| KeyBinding::load(keys, action, None, false, None, cx).unwrap());
    cx.bind_keys(bindings);
    if mac {
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("alt-cmd-h", HideOthers, None),
            KeyBinding::new("cmd-m", Minimize, None),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("ctrl-y", Redo, None),
            KeyBinding::new("ctrl-q", Quit, None),
        ]);
    }
    let map = bindings::current(cx).clone();
    if let Err(err) = bindings::apply(map, cx) {
        eprintln!("keybindings.toml · {err}");
        let _ = bindings::apply(
            oven_app::keybindings::Keymap::defaults(oven_app::keybindings::Client::Desktop),
            cx,
        );
    }
    cx.on_action(|_: &Quit, cx| {
        // A hidden window has no focused dispatch path, but still owns edits.
        if let Some(window) = cx.windows().iter().find_map(|w| w.downcast::<Desktop>()) {
            let _ = window.update(cx, |s, w, cx| {
                #[cfg(not(windows))]
                if !s.unsaved_changes(cx).is_empty() {
                    cx.activate(true);
                    w.activate_window();
                }
                s.confirm_quit(w, cx);
            });
        } else {
            cx.quit();
        }
    })
    .on_action(|_: &Hide, cx| cx.hide())
    .on_action(|_: &HideOthers, cx| cx.hide_other_apps())
    .on_action(|_: &ShowAll, cx| cx.unhide_other_apps())
    .on_action(|link: &Link, cx| cx.open_url(link.url()))
    .on_action(|_: &Front, cx| {
        cx.activate(true);
        for window in cx.windows() {
            let _ = window.update(cx, |_, w, _| w.activate_window());
        }
    });
}

#[derive(PartialEq)]
pub(super) struct Bar {
    lang: Locale,
    recent: Arc<Vec<PathBuf>>,
    sidebar: bool,
    fullscreen: bool,
    zoom_label: Key,
    appearance: Appearance,
    modes: Arc<Vec<AgentMode>>,
    mode: Option<AgentMode>,
    pinned: bool,
}

fn recent_menu(lang: Locale, recent: &[PathBuf]) -> M {
    let items = recent.iter().take(12).map(|path| {
        let label = if recent
            .iter()
            .any(|p| p != path && p.file_name() == path.file_name())
        {
            oven_host::display_path(path)
        } else {
            sidebar::name(path)
        };
        M::action(label, Recent(path.clone()))
    });
    M::submenu(
        Menu::new(lang.get(Key::MenuRecent))
            .items(items)
            .disabled(recent.is_empty()),
    )
}

fn appearance_menu(lang: Locale, appearance: Appearance) -> M {
    let themes = [
        (Appearance::System, Key::System),
        (Appearance::Light, Key::Light),
        (Appearance::Dark, Key::Dark),
    ]
    .map(|(value, key)| M::action(lang.get(key), ThemeChoice(value)).checked(value == appearance));
    M::submenu(Menu::new(lang.get(Key::Appearance)).items(themes))
}

impl Bar {
    fn menus(&self) -> Vec<Menu> {
        use Key::*;
        use M::Separator as Sep;
        let t = |key| self.lang.get(key);
        let modes = self.modes.iter().map(|&mode| {
            let label = match mode {
                AgentMode::Agent => "Agent",
                AgentMode::Ptc => "PTC",
                AgentMode::Plan => "Plan",
                AgentMode::Ask => "Ask",
                AgentMode::Custom(_) => mode.label(),
            };
            M::action(label.to_owned(), Mode(mode)).checked(self.mode == Some(mode))
        });
        let mut edit = vec![
            M::action(t(MenuUndo), Undo),
            M::action(t(MenuRedo), Redo),
            Sep,
            M::action(t(Cut), self::Cut),
            M::action(t(Copy), CopyText),
            M::action(t(Paste), self::Paste),
            M::action(t(MenuSelectAll), SelectAll),
            Sep,
            M::action(t(Search), Find),
        ];
        if cfg!(target_os = "macos") {
            edit.extend([Sep, M::action(t(MenuEmoji), Emoji)]);
        }
        let mut app = vec![
            M::action(t(About), self::About),
            M::action(format!("{}…", t(Preferences)), self::Settings),
            M::action(t(MenuUpdates), CheckUpdates),
            Sep,
        ];
        if cfg!(target_os = "macos") {
            app.extend([
                M::os_submenu(t(MenuServices), SystemMenuType::Services),
                Sep,
                M::action(t(MenuHide), Hide),
                M::action(t(MenuHideOthers), HideOthers),
                M::action(t(MenuShowAll), ShowAll),
                Sep,
            ]);
        }
        app.push(M::action(t(MenuQuit), Quit));
        vec![
            Menu::new("Oven").items(app),
            Menu::new(t(MenuFile)).items([
                M::action(t(New), NewSession),
                M::action(format!("{}…", t(Open)), OpenFolder),
                recent_menu(self.lang, &self.recent),
                Sep,
                M::action(
                    t(if cfg!(windows) {
                        MenuExplorer
                    } else {
                        MenuFinder
                    }),
                    self::Reveal,
                ),
                M::action(t(MenuTerminal), self::Terminal),
                Sep,
                M::action(t(MenuClose), self::Close),
            ]),
            Menu::new(t(MenuEdit)).items(edit),
            Menu::new(t(MenuView)).items([
                M::action(
                    t(if self.sidebar {
                        HideSidebar
                    } else {
                        ShowSidebar
                    }),
                    Sidebar,
                ),
                M::action(t(Workbench), ToggleWorkbench),
                M::action(t(Skills), OpenSkills),
                M::action(t(TraceUsage), Usage),
                Sep,
                appearance_menu(self.lang, self.appearance),
                Sep,
                M::action(
                    t(if self.fullscreen {
                        MenuExitFull
                    } else {
                        MenuFull
                    }),
                    FullScreen,
                ),
            ]),
            Menu::new(t(MenuSession)).items([
                M::action(t(New), NewSession),
                M::action(format!("{}…", t(RenameSession)), Rename),
                M::action(
                    t(if self.pinned {
                        UnpinSession
                    } else {
                        PinSession
                    }),
                    Pin,
                ),
                Sep,
                M::action(format!("{}…", t(Models)), Model),
                M::submenu(
                    Menu::new(t(MenuMode))
                        .items(modes)
                        .disabled(self.modes.is_empty()),
                ),
                Sep,
                M::action(format!("{}…", t(AddAttachment)), Attach),
                M::action(t(Stop), self::Stop),
            ]),
            Menu::new(t(MenuWindow)).items([
                M::action(t(MenuMinimize), Minimize),
                M::action(t(self.zoom_label), Zoom),
                Sep,
                M::action(t(MenuFront), Front),
            ]),
            Menu::new(t(MenuHelp)).items([
                M::action(t(MenuDocs), Link::Docs),
                M::action(t(Website), Link::Website),
                M::action("GitHub", Link::Repository),
                M::action(t(MenuReleases), Link::Releases),
                Sep,
                M::action(t(MenuIssue), Link::Feedback),
            ]),
        ]
    }
}

impl Desktop {
    #[cfg(any(windows, test))]
    pub(super) fn tray_menu(&self, hidden: bool, cx: &App) -> Vec<M> {
        let t = |key| self.lang.get(key);
        vec![
            if hidden {
                M::action(t(Key::MenuShowOven), Front)
            } else {
                M::action(t(Key::MenuHide), Close)
            },
            M::Separator,
            M::action(t(Key::New), NewSession),
            M::action(format!("{}…", t(Key::Open)), OpenFolder),
            recent_menu(self.lang, &self.sidebar.recent),
            M::action(t(Key::Search), Find),
            M::Separator,
            M::action(t(Key::Schedules), ScheduledTasks),
            M::action(t(Key::TraceUsage), Usage),
            M::Separator,
            appearance_menu(self.lang, cx.global::<General>().appearance),
            M::action(format!("{}…", t(Key::Preferences)), Settings),
            M::action(t(Key::MenuUpdates), CheckUpdates),
            M::Separator,
            M::action(t(Key::MenuQuit), Quit),
        ]
    }

    pub(super) fn zoom_label(w: &Window) -> Key {
        if !cfg!(windows) {
            Key::MenuZoom
        } else if w.is_maximized() {
            Key::MenuRestoreWindow
        } else {
            Key::MenuMaximize
        }
    }

    pub(super) fn menus_available(&self) -> bool {
        self.project_review.is_none()
            && self.guide.is_none()
            && self.editor.is_none()
            && self.schedules.is_none()
            && self.usage.is_none()
            && self.preview.is_none()
            && self.text_preview.is_none()
            && !self.settings_dialog_open()
    }

    // Search advertises workspace shortcuts, but its backdrop must also
    // block the Windows title bar, which sits outside the content area.
    pub(super) fn title_controls_available(&self) -> bool {
        !self.sidebar.filtering && self.menus_available()
    }

    pub(super) fn menu_bar(&mut self, root: Div, w: &Window, cx: &Context<Self>) -> Div {
        let session = self.reading_id().map(|id| &self.sessions[&id]);
        let bar = Bar {
            lang: self.lang,
            recent: self.sidebar.recent.clone(),
            sidebar: self.sidebar.open,
            fullscreen: w.is_fullscreen(),
            zoom_label: Self::zoom_label(w),
            appearance: cx.global::<General>().appearance,
            modes: session.map(|c| c.frame.modes.clone()).unwrap_or_default(),
            mode: session.map(|c| c.frame.levels.mode),
            pinned: self
                .reading_id()
                .is_some_and(|id| self.sidebar.pinned(id, &self.sessions[&id])),
        };
        if self.bar.as_ref() != Some(&bar) {
            cx.set_menus(bar.menus());
            self.bar = Some(bar);
        }

        let free = self.menus_available();
        let main_view = free && !self.in_settings() && !self.branching && self.deleting.is_none();
        let workspace = main_view && session.is_some() && !self.navigation.loading();
        let session_actions = workspace && self.skills.is_none() && !self.sidebar.filtering;
        let composer = session_actions && session.is_some_and(|c| c.showing_draft());
        let root = root
            .on_action(cx.listener(|s, _: &Close, w, cx| {
                s.dismiss_project_review(cx);
                Self::hide_window(w, cx);
            }))
            .on_action(cx.listener(|s, _: &Quit, w, cx| s.confirm_quit(w, cx)))
            .on_action(|_: &Minimize, w, _| w.minimize_window())
            .on_action(|_: &Zoom, w, _| Self::zoom_window(w))
            .on_action(|_: &FullScreen, w, _| w.toggle_fullscreen())
            .on_action(cx.listener(|s, a: &ThemeChoice, _, cx| {
                let mut general = cx.global::<General>().clone();
                general.appearance = a.0;
                s.apply_general(general, cx);
            }))
            .when(free, |r| {
                r.on_action(cx.listener(|s, _: &About, _, cx| {
                    s.show_settings(cx);
                    s.show_section(Section::About, cx);
                }))
                .on_action(cx.listener(|s, _: &CheckUpdates, _, cx| {
                    s.show_settings(cx);
                    s.show_section(Section::About, cx);
                    s.check_updates(cx);
                }))
                .on_action(cx.listener(|s, _: &Settings, _, cx| s.show_settings(cx)))
            })
            .when(self.choosing_workspace(), |r| {
                r.on_action(cx.listener(|s, _: &OpenFolder, _, cx| s.choose(cx)))
            })
            .when(main_view, |r| {
                r.on_action(cx.listener(|s, _: &Usage, _, cx| s.show_usage(cx)))
                    .on_action(cx.listener(|s, _: &OpenSkills, _, cx| s.show_skills(cx)))
                    .on_action(cx.listener(|s, _: &ScheduledTasks, _, cx| s.show_schedules(cx)))
                    .on_action(cx.listener(|s, _: &Find, w, cx| s.show_search(w, cx)))
                    .on_action(cx.listener(|s, _: &OpenFolder, _, cx| s.choose(cx)))
                    .on_action(cx.listener(|s, a: &Recent, _, cx| {
                        if s.sidebar.contains(&a.0) {
                            s.switch_workspace(a.0.clone(), cx);
                        }
                    }))
            })
            .when(workspace, |r| {
                r.on_action(cx.listener(|s, _: &Sidebar, w, cx| s.toggle_sidebar(w, cx)))
                    .on_action(cx.listener(|s, _: &NewSession, _, cx| {
                        if let Some(i) = s.active {
                            s.open(s.sessions[&i].root.clone(), None, cx);
                        }
                    }))
            })
            .when(session_actions, |r| {
                r.on_action(cx.listener(|s, _: &ToggleWorkbench, w, cx| s.toggle_dock(w, cx)))
                    .on_action(cx.listener(|s, _: &Reveal, _, cx| {
                        if let Some(i) = s.active {
                            cx.reveal_path(&s.sessions[&i].root);
                        }
                    }))
                    .on_action(cx.listener(|s, _: &Terminal, _, cx| s.open_terminal(cx)))
                    .on_action(cx.listener(|s, _: &Pin, _, cx| {
                        if let Some(i) = s.reading_id() {
                            s.toggle_pin(&sessions::Target::Live(i), cx);
                        }
                    }))
            })
            .when(
                session_actions
                    && session.is_some_and(|c| !c.read_only() && c.saved_id().is_some()),
                |r| r.on_action(cx.listener(|s, _: &Rename, w, cx| s.rename_session(w, cx))),
            )
            .when(composer && session.is_some_and(|c| !c.read_only()), |r| {
                r.on_action(cx.listener(|s, _: &Model, _, cx| {
                    if let Some(id) = s.side_id() {
                        s.activate(id, cx);
                    }
                    if let Some(session) = s.active_session_mut() {
                        session.open_model_menu(cx);
                        s.refocus = true;
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|s, a: &Mode, _, cx| {
                    if let Some(id) = s.reading_id()
                        && let Some(session) = s.sessions.get_mut(&id)
                        && session.frame.modes.contains(&a.0)
                    {
                        session.close_pickers();
                        session.select_mode(a.0);
                        s.refocus = true;
                        cx.notify();
                    }
                }))
            })
            .when(
                composer && session.is_some_and(|c| c.panel() == Panel::Session),
                |r| r.on_action(cx.listener(|s, _: &Attach, _, cx| s.choose_attachments(cx))),
            )
            .when(
                session_actions && session.is_some_and(|c| c.frame.levels.phase.is_active()),
                |r| {
                    r.on_action(cx.listener(|s, _: &Stop, _, cx| {
                        if let Some(i) = s.reading_id() {
                            s.session_action(i, cx, |c, _| c.cancel());
                            cx.notify();
                        }
                    }))
                },
            );
        self.selection_actions(root, session_actions && self.reading_focused(w), cx)
    }

    fn selection_actions(&mut self, root: Div, reading: bool, cx: &Context<Self>) -> Div {
        if let Some(preview) = &self.text_preview {
            return root.when(preview.is_details(), |r| {
                r.on_action(cx.listener(|s, _: &CopyText, _, cx| s.copy_preview(cx)))
            });
        }
        let note = self.memory_session().is_some_and(|i| {
            let n = &self.sessions[&i].notes;
            n.selected.is_some() && !n.editing
        });
        let root = root.when(reading && self.reading_mut().has_anchor(), |r| {
            r.on_action(cx.listener(|s, _: &SelectAll, _, cx| s.select_reading(cx)))
        });
        root.when(
            note || (reading && self.reading_mut().has_selection()),
            |r| {
                r.on_action(cx.listener(|s, _: &CopyText, _, cx| {
                    if let Some(id) = s.memory_session() {
                        s.copy_note(id, cx);
                    } else if s.active.is_some() {
                        s.copy_reading(None, cx);
                    }
                }))
            },
        )
    }

    fn open_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        let path = self.sessions[&i].root.clone();
        let task = cx.background_executor().spawn(async move {
            #[cfg(target_os = "macos")]
            let result = std::process::Command::new("/usr/bin/open")
                .args(["-a", "Terminal", "--"])
                .arg(path)
                .output();
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                // A separate console inherits the directory, never interpret the path as shell input.
                let shell = std::env::var_os("SystemRoot")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                    .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
                std::process::Command::new(shell)
                    .args(["-NoLogo", "-NoProfile"])
                    .current_dir(oven_host::shell_path(&path))
                    .creation_flags(0x10)
                    .spawn()
                    .map(|_| ())
            }
            #[cfg(not(any(target_os = "macos", windows)))]
            let result = std::process::Command::new("x-terminal-emulator")
                .current_dir(path)
                .output();
            #[cfg(not(windows))]
            result.and_then(|out| {
                if out.status.success() {
                    Ok(())
                } else {
                    Err(std::io::Error::other(
                        String::from_utf8_lossy(&out.stderr).into_owned(),
                    ))
                }
            })
        });
        cx.spawn(async move |view, cx| {
            if let Err(error) = task.await {
                let _ = view.update(cx, |s, cx| {
                    s.error = Some(describe(Key::TerminalFailed, error).into());
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
