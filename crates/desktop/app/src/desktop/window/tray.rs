use super::{Desktop, Key, Locale};
use crate::desktop::commands::{Close, Front, Quit, ThemeChoice};
use gpui::{Action, App, Context, MenuItem, PromptButton, PromptLevel, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    ptr::null,
};
use tokio::{runtime::Builder, sync::mpsc};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
                NOTIFYICONDATAW, RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, HMENU, IsIconic,
                IsWindowVisible, LoadIconW, MB_ICONWARNING, MB_OK, MF_CHECKED, MF_GRAYED, MF_POPUP,
                MF_SEPARATOR, MF_STRING, MessageBoxW, PostMessageW, RegisterWindowMessageW,
                SW_HIDE, SW_RESTORE, SetForegroundWindow, ShowWindowAsync, TPM_RETURNCMD,
                TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
            },
        },
    },
    core::w,
};

const CALLBACK: u32 = WM_APP + 101;

enum Click {
    Show,
    Menu(POINT),
}

// Desktop owns one native window. Keep GPUI updates outside the Win32 callback.
thread_local! {
    static EVENTS: RefCell<Option<mpsc::Sender<Click>>> = const { RefCell::new(None) };
    static HIDE_ON_MINIMIZE: Cell<bool> = const { Cell::new(false) };
    static STOP_AFTER_QUIT: Cell<Option<Locale>> = const { Cell::new(None) };
}

impl Desktop {
    pub(in crate::desktop) fn confirm_stop(&self, w: &mut Window, cx: &mut Context<Self>) {
        if w.has_active_prompt() {
            return;
        }
        if self.update_blocker(cx).is_some() {
            drop(w.prompt(
                PromptLevel::Info,
                self.lang.get(Key::QuitAndStop),
                Some(self.lang.get(Key::FinishBeforeStop)),
                &[PromptButton::new(self.lang.get(Key::Dismiss))],
                cx,
            ));
            return;
        }
        self.confirm_warning(
            Key::QuitAndStop,
            self.lang.get(Key::PauseScheduling),
            Key::QuitAndStop,
            w,
            cx,
            |s, w, cx| {
                if s.update_blocker(cx).is_some() {
                    s.confirm_stop(w, cx);
                    return;
                }
                STOP_AFTER_QUIT.set(Some(s.lang));
                s.quit(cx);
            },
        );
    }

    pub(crate) fn stop_server_if_requested() {
        let Some(lang) = STOP_AFTER_QUIT.take() else {
            return;
        };
        if Builder::new_current_thread()
            .enable_all()
            .build()
            .is_ok_and(|rt| rt.block_on(oven_client::upgrade::stop_after_quit()).is_ok())
        {
            return;
        }
        // GPUI has exited. Report a refusal through the native window API.
        let message: Vec<_> = lang
            .get(Key::StopServerFailed)
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: this unowned dialog borrows two nul-terminated UTF-16 strings.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                w!("Oven"),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
}

fn handle(w: &Window) -> Option<HWND> {
    let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
        return None;
    };
    Some(raw.hwnd.get() as HWND)
}

pub(super) fn minimized(w: &Window) -> bool {
    handle(w).is_some_and(|hwnd| unsafe { IsIconic(hwnd) != 0 })
}

pub(super) fn restore(w: &Window) {
    if let Some(hwnd) = handle(w) {
        unsafe {
            ShowWindowAsync(hwnd, SW_RESTORE);
        }
    }
}

pub(super) fn hide(w: &Window) {
    // Only Close and Hide should remove the taskbar button. GPUI restores
    // iconic windows on activation, so minimize before hiding.
    HIDE_ON_MINIMIZE.set(EVENTS.with_borrow(Option::is_some));
    w.minimize_window();
}

fn icon(hwnd: HWND, operation: u32) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: CALLBACK,
        ..Default::default()
    };
    unsafe {
        if operation == NIM_ADD {
            // Resource 1 in package/windows.rc is shared with the executable.
            data.hIcon = LoadIconW(GetModuleHandleW(null()), std::ptr::without_provenance(1));
            if data.hIcon.is_null() {
                return false;
            }
            for (slot, unit) in data.szTip.iter_mut().zip("Oven".encode_utf16()) {
                *slot = unit;
            }
        }
        Shell_NotifyIconW(operation, &data) != 0
    }
}

struct Popup {
    menu: HMENU,
    actions: Vec<Box<dyn Action>>,
}

impl Popup {
    fn new(items: Vec<MenuItem>, w: &Window, cx: &App) -> Option<Self> {
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return None;
        }
        let mut popup = Self {
            menu,
            actions: Vec::new(),
        };
        popup.append(menu, items, w, cx);
        Some(popup)
    }

    fn append(&mut self, menu: HMENU, items: Vec<MenuItem>, w: &Window, cx: &App) -> bool {
        let mut any_enabled = false;
        for item in items {
            let (name, id, mut flags, enabled) = match item {
                MenuItem::Separator => {
                    unsafe {
                        AppendMenuW(menu, MF_SEPARATOR, 0, null());
                    }
                    continue;
                }
                MenuItem::Action {
                    name,
                    action,
                    checked,
                    disabled,
                    ..
                } => {
                    let enabled = !disabled && w.is_action_available(action.as_ref(), cx);
                    self.actions.push(action);
                    // TrackPopupMenu reserves zero for cancellation.
                    (
                        name,
                        self.actions.len(),
                        if checked { MF_CHECKED } else { MF_STRING },
                        enabled,
                    )
                }
                MenuItem::Submenu(sub) => {
                    let child = unsafe { CreatePopupMenu() };
                    if child.is_null() {
                        continue;
                    }
                    let enabled = self.append(child, sub.items, w, cx) && !sub.disabled;
                    (sub.name, child as usize, MF_POPUP, enabled)
                }
                MenuItem::SystemMenu(_) => continue,
            };
            if !enabled {
                flags |= MF_GRAYED;
            }
            let label: Vec<_> = name.replace('&', "&&").encode_utf16().chain([0]).collect();
            if unsafe { AppendMenuW(menu, flags, id, label.as_ptr()) } != 0 {
                any_enabled |= enabled;
            } else if flags & MF_POPUP != 0 {
                unsafe {
                    DestroyMenu(id as HMENU);
                }
            }
        }
        any_enabled
    }

    fn select(mut self, hwnd: HWND, point: POINT) -> Option<Box<dyn Action>> {
        let id = unsafe {
            SetForegroundWindow(hwnd);
            let command = TrackPopupMenu(
                self.menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                hwnd,
                null(),
            );
            PostMessageW(hwnd, WM_NULL, 0, 0);
            command as usize
        };
        (1..=self.actions.len())
            .contains(&id)
            .then(|| self.actions.swap_remove(id - 1))
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        // DestroyMenu also owns the submenus successfully appended to it.
        unsafe {
            DestroyMenu(self.menu);
        }
    }
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    taskbar: usize,
) -> LRESULT {
    if msg == CALLBACK {
        let mut point = POINT::default();
        let click = match lp as u32 {
            WM_LBUTTONUP => Click::Show,
            WM_RBUTTONUP if unsafe { GetCursorPos(&mut point) } != 0 => Click::Menu(point),
            _ => return 0,
        };
        EVENTS.with_borrow(|events| {
            if let Some(tx) = events {
                let _ = tx.try_send(click);
            }
        });
        return 0;
    }
    if msg != 0 && msg as usize == taskbar && !icon(hwnd, NIM_ADD) {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                ShowWindowAsync(hwnd, SW_RESTORE);
            }
        }
        EVENTS.take();
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

pub(super) fn install(w: &mut Window, cx: &mut Context<Desktop>) {
    let Some(hwnd) = handle(w) else { return };
    unsafe {
        let taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
        if taskbar == 0 || SetWindowSubclass(hwnd, Some(callback), 1, taskbar as usize) == 0 {
            return;
        }
        if !icon(hwnd, NIM_ADD) {
            RemoveWindowSubclass(hwnd, Some(callback), 1);
            return;
        }
    }
    let (tx, mut rx) = mpsc::channel(8);
    EVENTS.set(Some(tx));
    cx.observe_window_visibility(w, move |_, _, w, _| {
        if HIDE_ON_MINIMIZE.replace(false) && minimized(w) && EVENTS.with_borrow(Option::is_some) {
            unsafe {
                ShowWindowAsync(hwnd, SW_HIDE);
            }
        }
    })
    .detach();
    cx.on_app_quit(move |_, _| {
        EVENTS.take();
        unsafe {
            RemoveWindowSubclass(hwnd, Some(callback), 1);
        }
        icon(hwnd, NIM_DELETE);
        async {}
    })
    .detach();
    cx.spawn_in(w, async move |view, cx| {
        while let Some(click) = rx.recv().await {
            let action = match click {
                Click::Show => Front.boxed_clone(),
                Click::Menu(point) => {
                    let Ok(Some(popup)) = view.update_in(cx, |desktop, w, cx| {
                        Popup::new(desktop.tray_menu(minimized(w), cx), w, cx)
                    }) else {
                        continue;
                    };
                    // Win32 pumps messages while tracking the popup. Release the GPUI borrow first.
                    let Some(action) = popup.select(hwnd, point) else {
                        continue;
                    };
                    action
                }
            };
            let _ = view.update_in(cx, |desktop, w, cx| dispatch(desktop, action, w, cx));
        }
    })
    .detach();
}

fn dispatch(
    desktop: &mut Desktop,
    action: Box<dyn Action>,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) {
    let kind = action.as_any();
    if kind.is::<Quit>() {
        if !desktop.unsaved_changes(cx).is_empty() {
            desktop.reopen(None, w, cx);
        }
        desktop.confirm_quit(w, cx);
        return;
    }
    if !kind.is::<Close>() && !kind.is::<ThemeChoice>() {
        desktop.reopen(None, w, cx);
    }
    if !kind.is::<Front>() && w.is_action_available(action.as_ref(), cx) {
        desktop.app_menu = None;
        w.dispatch_action(action, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Close, Front, Popup, ThemeChoice};
    use crate::desktop::{
        commands::{NewSession, QuitAndStop, ScheduledTasks, Usage},
        gpui_tests::fixture::Ui,
    };
    use crate::runtime::preferences::Appearance;
    use gpui::{Action, TestAppContext};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetMenuState, MF_BYCOMMAND, MF_CHECKED, MF_GRAYED,
    };

    fn state(popup: &Popup, action: &dyn Action) -> u32 {
        let index = popup
            .actions
            .iter()
            .position(|a| a.partial_eq(action))
            .unwrap();
        let flags = unsafe { GetMenuState(popup.menu, (index + 1) as u32, MF_BYCOMMAND) };
        assert_ne!(flags, u32::MAX);
        flags
    }

    #[gpui::test]
    fn tray_menu_tracks_visibility_appearance_and_modal_actions(cx: &mut TestAppContext) {
        let mut ui = Ui::new(cx);
        ui.step(|d, w, cx| {
            let popup = Popup::new(d.tray_menu(false, cx), w, cx).unwrap();
            assert_eq!(state(&popup, &Close) & MF_GRAYED, 0);
            assert_eq!(state(&popup, &NewSession) & MF_GRAYED, 0);
            assert_eq!(state(&popup, &ScheduledTasks) & MF_GRAYED, 0);
            assert_eq!(state(&popup, &QuitAndStop) & MF_GRAYED, 0);
        });
        ui.cx.dispatch_action(ThemeChoice(Appearance::Dark));
        ui.cx.dispatch_action(Usage);
        ui.step(|d, w, cx| {
            let popup = Popup::new(d.tray_menu(true, cx), w, cx).unwrap();
            assert_eq!(state(&popup, &Front) & MF_GRAYED, 0);
            assert_ne!(state(&popup, &NewSession) & MF_GRAYED, 0);
            assert_ne!(state(&popup, &ScheduledTasks) & MF_GRAYED, 0);
            assert_ne!(
                state(&popup, &ThemeChoice(Appearance::Dark)) & MF_CHECKED,
                0
            );
            assert_eq!(
                state(&popup, &ThemeChoice(Appearance::System)) & MF_CHECKED,
                0
            );
        });
    }

    #[gpui::test]
    fn stop_warns_about_schedules_and_preserves_late_edits(cx: &mut TestAppContext) {
        use super::{Key, Locale, STOP_AFTER_QUIT};
        let mut ui = Ui::new(cx);
        ui.cx.dispatch_action(QuitAndStop);
        assert_eq!(
            ui.cx.pending_prompt().unwrap().1,
            Locale::En.get(Key::PauseScheduling)
        );
        ui.session(|s, _, cx| {
            s.composer
                .draft
                .update(cx, |f, cx| f.set("draft".to_owned(), cx));
        });
        ui.cx
            .simulate_prompt_answer(Locale::En.get(Key::QuitAndStop));
        ui.cx.run_until_parked();
        assert_eq!(
            ui.cx.pending_prompt().unwrap().1,
            Locale::En.get(Key::FinishBeforeStop)
        );
        assert_eq!(STOP_AFTER_QUIT.get(), None);
    }
}
