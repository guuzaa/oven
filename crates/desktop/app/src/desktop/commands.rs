//! Shared desktop menu actions. GPUI validates each action against the focused element's
//! dispatch path, so unavailable commands have no listener on that path.
pub(super) mod app_menu;
pub(super) mod keyboard;
pub(super) mod menu;

use super::*;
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
        NewChat,
        Find,
        ToggleWorkspace,
        Sidebar,
        Usage,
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
#[derive(Clone, PartialEq, Action)]
#[action(no_json)]
struct Link(&'static str);

const DOCS: &str = "https://github.com/guuzaa/oven/blob/master/docs/desktop.md";
const RELEASES: &str = "https://github.com/guuzaa/oven/releases";

pub(crate) fn install(cx: &mut App) {
    let mac = cfg!(target_os = "macos");
    let bindings = [
        ("secondary-,", Settings.boxed_clone()),
        ("secondary-o", OpenFolder.boxed_clone()),
        ("secondary-n", NewChat.boxed_clone()),
        ("secondary-w", Close.boxed_clone()),
        ("secondary-shift-r", Reveal.boxed_clone()),
        ("secondary-f", Find.boxed_clone()),
        ("secondary-b", Sidebar.boxed_clone()),
        ("secondary-shift-b", ToggleWorkspace.boxed_clone()),
        ("secondary-shift-u", Usage.boxed_clone()),
        ("secondary-l", Model.boxed_clone()),
        ("secondary-shift-i", Attach.boxed_clone()),
        ("secondary-z", Undo.boxed_clone()),
        ("secondary-shift-z", Redo.boxed_clone()),
        ("secondary-x", Cut.boxed_clone()),
        ("secondary-c", CopyText.boxed_clone()),
        ("secondary-v", Paste.boxed_clone()),
        ("secondary-a", SelectAll.boxed_clone()),
        (
            if mac { "ctrl-cmd-f" } else { "f11" },
            FullScreen.boxed_clone(),
        ),
        (
            if mac { "cmd-shift-/" } else { "f1" },
            Link(DOCS).boxed_clone(),
        ),
    ]
    .map(|(keys, action)| KeyBinding::load(keys, action, None, false, None, cx).unwrap());
    cx.bind_keys(bindings);
    let selection = KeyBindingContextPredicate::Identifier("DraftSelection".into());
    let formatting = [
        ("secondary-b", DraftBold.boxed_clone()),
        ("secondary-i", DraftItalic.boxed_clone()),
        ("secondary-e", DraftCode.boxed_clone()),
    ]
    .map(|(keys, action)| {
        KeyBinding::load(
            keys,
            action,
            Some(selection.clone().into()),
            false,
            None,
            cx,
        )
        .unwrap()
    });
    cx.bind_keys(formatting);
    if mac {
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("alt-cmd-h", HideOthers, None),
            KeyBinding::new("cmd-m", Minimize, None),
        ]);
    } else {
        cx.bind_keys([KeyBinding::new("ctrl-y", Redo, None)]);
    }
    cx.on_action(|_: &Quit, cx| cx.quit())
        .on_action(|_: &Hide, cx| cx.hide())
        .on_action(|_: &HideOthers, cx| cx.hide_other_apps())
        .on_action(|_: &ShowAll, cx| cx.unhide_other_apps())
        .on_action(|url: &Link, cx| cx.open_url(url.0))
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
    appearance: Appearance,
    modes: Arc<Vec<AgentMode>>,
    mode: Option<AgentMode>,
    pinned: bool,
}

impl Bar {
    fn menus(&self) -> Vec<Menu> {
        use Key::*;
        use M::Separator as Sep;
        let t = |key| self.lang.get(key);
        let recent = self.recent.iter().take(12).map(|path| {
            let name = sidebar::name(path);
            let label = if self
                .recent
                .iter()
                .any(|p| p != path && p.file_name() == path.file_name())
            {
                oven_host::display_path(path)
            } else {
                name
            };
            M::action(label, Recent(path.clone()))
        });
        let themes = [
            (runtime::preferences::Appearance::System, System),
            (runtime::preferences::Appearance::Light, Light),
            (runtime::preferences::Appearance::Dark, Dark),
        ]
        .map(|(value, key)| {
            M::action(t(key), ThemeChoice(value)).checked(value == self.appearance)
        });
        let modes = self.modes.iter().map(|&mode| {
            let label = match mode {
                AgentMode::Agent => "Agent",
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
                M::action(t(New), NewChat),
                M::action(format!("{}…", t(Open)), OpenFolder),
                M::submenu(
                    Menu::new(t(MenuRecent))
                        .items(recent)
                        .disabled(self.recent.is_empty()),
                ),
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
                M::action(t(Workspace), ToggleWorkspace),
                M::action(t(TraceUsage), Usage),
                Sep,
                M::submenu(Menu::new(t(Appearance)).items(themes)),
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
            Menu::new(t(MenuChat)).items([
                M::action(t(New), NewChat),
                M::action(format!("{}…", t(RenameChat)), Rename),
                M::action(t(if self.pinned { UnpinChat } else { PinChat }), Pin),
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
                M::action(t(MenuZoom), Zoom),
                Sep,
                M::action(t(MenuFront), Front),
            ]),
            Menu::new(t(MenuHelp)).items([
                M::action(t(MenuDocs), Link(DOCS)),
                M::action(t(Website), Link(preferences::ABOUT_LINKS[0])),
                M::action("GitHub", Link(preferences::ABOUT_LINKS[1])),
                M::action(t(MenuReleases), Link(RELEASES)),
                Sep,
                M::action(
                    t(MenuIssue),
                    Link("https://github.com/guuzaa/oven/issues/new"),
                ),
            ]),
        ]
    }
}

impl Desktop {
    pub(super) fn menus_available(&self) -> bool {
        self.guide.is_none()
            && self.editor.is_none()
            && self.usage.is_none()
            && self.preview.is_none()
            && self.text_preview.is_none()
    }

    pub(super) fn menu_bar(&mut self, root: Div, w: &Window, cx: &Context<Self>) -> Div {
        let chat = self.active.map(|id| &self.chats[&id]);
        let bar = Bar {
            lang: self.lang,
            recent: self.sidebar.recent.clone(),
            sidebar: self.sidebar.open,
            fullscreen: w.is_fullscreen(),
            appearance: cx.global::<General>().appearance,
            modes: chat.map(|c| c.frame.modes.clone()).unwrap_or_default(),
            mode: chat.map(|c| c.frame.levels.mode),
            pinned: self
                .active
                .is_some_and(|id| self.sidebar.pinned(id, &self.chats[&id])),
        };
        if self.bar.as_ref() != Some(&bar) {
            cx.set_menus(bar.menus());
            self.bar = Some(bar);
        }

        let free = self.menus_available();
        let workspace = free && !self.in_settings() && !self.branching && self.deleting.is_none();
        let project = workspace && chat.is_some() && !self.navigation.loading();
        let composer = project && chat.is_some_and(|c| c.showing_draft());
        let root = root
            .on_action(cx.listener(|s, _: &Close, w, cx| {
                if s.confirm_window_close(w, cx) {
                    w.remove_window()
                }
            }))
            .on_action(cx.listener(|s, _: &Quit, w, cx| {
                if s.confirm_window_close(w, cx) {
                    cx.quit()
                }
            }))
            .on_action(|_: &Minimize, w, _| w.minimize_window())
            .on_action(|_: &Zoom, w, _| w.zoom_window())
            .on_action(|_: &FullScreen, w, _| w.toggle_fullscreen())
            .on_action(cx.listener(|s, a: &ThemeChoice, _, cx| {
                s.apply_general(
                    General {
                        appearance: a.0,
                        ..cx.global::<General>().clone()
                    },
                    cx,
                );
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
            .when(self.choosing_project(), |r| {
                r.on_action(cx.listener(|s, _: &OpenFolder, _, cx| s.choose(cx)))
            })
            .when(workspace, |r| {
                r.on_action(cx.listener(|s, _: &Usage, _, cx| s.show_usage(cx)))
                    .on_action(cx.listener(|s, _: &Find, w, cx| s.show_search(w, cx)))
                    .on_action(cx.listener(|s, _: &OpenFolder, _, cx| s.choose(cx)))
                    .on_action(cx.listener(|s, a: &Recent, _, cx| {
                        if s.sidebar.contains(&a.0) {
                            s.switch_project(a.0.clone(), cx);
                        }
                    }))
            })
            .when(project || (free && self.preferences.open), |r| {
                r.on_action(cx.listener(|s, _: &Sidebar, w, cx| s.toggle_sidebar(w, cx)))
            })
            .when(project, |r| {
                r.on_action(cx.listener(|s, _: &ToggleWorkspace, w, cx| s.toggle_dock(w, cx)))
                    .on_action(cx.listener(|s, _: &NewChat, _, cx| {
                        if let Some(i) = s.active {
                            s.open(s.chats[&i].root.clone(), None, cx);
                        }
                    }))
                    .on_action(cx.listener(|s, _: &Reveal, _, cx| {
                        if let Some(i) = s.active {
                            cx.reveal_path(&s.chats[&i].root);
                        }
                    }))
                    .on_action(cx.listener(|s, _: &Terminal, _, cx| s.open_terminal(cx)))
                    .on_action(cx.listener(|s, _: &Pin, _, cx| {
                        if let Some(i) = s.active {
                            s.toggle_pin(&sessions::Target::Live(i), cx);
                        }
                    }))
            })
            .when(
                project && chat.is_some_and(|c| !c.read_only() && c.saved_id().is_some()),
                |r| r.on_action(cx.listener(|s, _: &Rename, w, cx| s.rename_chat(w, cx))),
            )
            .when(composer && chat.is_some_and(|c| !c.read_only()), |r| {
                r.on_action(cx.listener(|s, _: &Model, _, cx| {
                    if let Some(chat) = s.active_chat_mut() {
                        chat.open_model_menu(cx);
                        s.refocus = true;
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|s, a: &Mode, _, cx| {
                    if let Some(chat) = s.active_chat_mut()
                        && chat.frame.modes.contains(&a.0)
                    {
                        chat.close_pickers();
                        chat.select_mode(a.0);
                        s.refocus = true;
                        cx.notify();
                    }
                }))
            })
            .when(
                composer && chat.is_some_and(|c| c.panel() == Panel::Chat),
                |r| r.on_action(cx.listener(|s, _: &Attach, _, cx| s.choose_attachments(cx))),
            )
            .when(
                project && chat.is_some_and(|c| c.frame.levels.phase.is_active()),
                |r| {
                    r.on_action(cx.listener(|s, _: &Stop, _, cx| {
                        if let Some(i) = s.active {
                            s.chat_action(i, cx, |c, _| c.cancel());
                            cx.notify();
                        }
                    }))
                },
            );
        let note = self.memory_chat().is_some_and(|i| {
            let n = &self.chats[&i].notes;
            n.selected.is_some() && !n.editing
        });
        let reading = project && self.reading_focused(w);
        let root = root.when(reading && self.reading_mut().has_anchor(), |r| {
            r.on_action(cx.listener(|s, _: &SelectAll, _, cx| s.select_reading(cx)))
        });
        root.when(
            note || (reading && self.reading_mut().has_selection()),
            |r| {
                r.on_action(cx.listener(|s, _: &CopyText, _, cx| {
                    if let Some(id) = s.memory_chat() {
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
        let path = self.chats[&i].root.clone();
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
                    s.error = Some(error.to_string().into());
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
