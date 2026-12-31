//! A focused native child receives key events before GPUI. Handle only
//! Escape on this report, without injecting JavaScript or a page bridge.
use tokio::sync::mpsc::Sender;
use wry::WebView;

#[cfg(target_os = "macos")]
use {
    block2::RcBlock,
    objc2::{rc::Retained, runtime::AnyObject},
    objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags as Flags, NSView},
    std::ptr::NonNull,
    wry::WebViewExtMacOS,
};

#[cfg(target_os = "macos")]
pub struct Escape(Retained<AnyObject>);

#[cfg(target_os = "macos")]
impl Escape {
    pub fn listen(view: &WebView, tx: Sender<()>) -> Option<Self> {
        let web = view.webview();
        let modifiers = Flags::Shift | Flags::Control | Flags::Command | Flags::Option;
        let handler = RcBlock::new(move |ptr: NonNull<NSEvent>| {
            // SAFETY: AppKit passes the live key event to the local monitor.
            let event = unsafe { ptr.as_ref() };
            if event.keyCode() == 53
                && !event.isARepeat()
                && !event.modifierFlags().intersects(modifiers)
                && let Some(window) = web.window()
                && window.windowNumber() == event.windowNumber()
                && let Some(focus) = window.firstResponder()
                && let Ok(view) = focus.downcast::<NSView>()
                && view.isDescendantOf(&web)
                && tx.try_send(()).is_ok()
            {
                std::ptr::null_mut()
            } else {
                ptr.as_ptr()
            }
        });
        // SAFETY: On the UI thread, the block returns the original event or null.
        unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &handler)
                .map(Self)
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for Escape {
    fn drop(&mut self) {
        // SAFETY: This is the single removal of the token returned by AppKit.
        unsafe { NSEvent::removeMonitor(&self.0) }
    }
}

#[cfg(windows)]
use {
    webview2_com::{
        AcceleratorKeyPressedEventHandler,
        Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, ICoreWebView2Controller,
        },
    },
    wry::WebViewExtWindows,
};

#[cfg(windows)]
pub struct Escape(ICoreWebView2Controller, i64);

#[cfg(windows)]
impl Escape {
    pub fn listen(view: &WebView, tx: Sender<()>) -> Option<Self> {
        let controller = view.controller();
        let mut token = 0;
        let callback = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                let mut key = 0;
                let mut kind = Default::default();
                // SAFETY: Called on the WebView2 UI thread with live event arguments.
                unsafe {
                    args.VirtualKey(&mut key)?;
                    args.KeyEventKind(&mut kind)?;
                    if key == 0x1b
                        && kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                        && tx.try_send(()).is_ok()
                    {
                        args.SetHandled(true)?;
                    }
                }
            }
            Ok(())
        }));
        // SAFETY: The controller and event registration stay on the owning thread.
        unsafe {
            controller
                .add_AcceleratorKeyPressed(&callback, &mut token)
                .ok()?;
        }
        Some(Self(controller, token))
    }
}

#[cfg(windows)]
impl Drop for Escape {
    fn drop(&mut self) {
        // SAFETY: Remove the registration on its original controller.
        let _ = unsafe { self.0.remove_AcceleratorKeyPressed(self.1) };
    }
}
