use super::{Desktop, Key, Locale};
use gpui::{Context, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::RefCell, ptr::null};
use tokio::sync::mpsc;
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
                AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, IsIconic, IsWindowVisible,
                LoadIconW, MF_STRING, PostMessageW, RegisterWindowMessageW, SW_HIDE, SW_RESTORE,
                SetForegroundWindow, ShowWindowAsync, TPM_RETURNCMD, TPM_RIGHTBUTTON,
                TrackPopupMenu, WM_APP, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
            },
        },
    },
    core::w,
};

const CALLBACK: u32 = WM_APP + 101;
const SHOW: usize = 1;
const QUIT: usize = 2;

// Desktop owns one native window. Keep GPUI updates outside the Win32 callback.
thread_local! {
    static EVENTS: RefCell<Option<(Locale, mpsc::Sender<usize>)>> = const { RefCell::new(None) };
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

fn menu(hwnd: HWND, lang: Locale) -> usize {
    unsafe {
        let mut point = POINT::default();
        if GetCursorPos(&mut point) == 0 {
            return 0;
        }
        let popup = CreatePopupMenu();
        if popup.is_null() {
            return 0;
        }
        for (id, key) in [(SHOW, Key::MenuShowOven), (QUIT, Key::MenuQuit)] {
            let label: Vec<_> = lang.get(key).encode_utf16().chain([0]).collect();
            AppendMenuW(popup, MF_STRING, id, label.as_ptr());
        }
        SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            popup,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(popup);
        command as usize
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
        if let Some((lang, tx)) = EVENTS.with_borrow(Clone::clone) {
            let action = match lp as u32 {
                WM_LBUTTONUP => SHOW,
                WM_RBUTTONUP => menu(hwnd, lang),
                _ => return 0,
            };
            if action != 0 {
                let _ = tx.try_send(action);
            }
        }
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
    EVENTS.set(Some((*cx.global::<Locale>(), tx)));
    cx.observe_global::<Locale>(|_, cx| {
        EVENTS.with_borrow_mut(|events| {
            if let Some((lang, _)) = events {
                *lang = *cx.global::<Locale>();
            }
        });
    })
    .detach();
    cx.observe_window_visibility(w, move |_, _, w, _| {
        if minimized(w) && EVENTS.with_borrow(Option::is_some) {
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
        while let Some(action) = rx.recv().await {
            let _ = view.update_in(cx, |desktop, w, cx| {
                if action == SHOW || !desktop.unsaved_paths(cx).is_empty() {
                    desktop.reopen(None, w, cx);
                }
                if action == QUIT && desktop.confirm_quit(w, cx) {
                    cx.quit();
                }
            });
        }
    })
    .detach();
}
