use super::Desktop;
use gpui::{Context, NativeView, Window, WindowBackgroundAppearance};
use objc2::{MainThreadMarker, available};
use objc2_app_kit::{NSGlassEffectView, NSWorkspace};
use std::ptr::NonNull;

impl Desktop {
    pub(super) fn sync_display_options(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let workspace = NSWorkspace::sharedWorkspace();
        cx.set_reduce_motion(workspace.accessibilityDisplayShouldReduceMotion());
        let glass = available!(macos = 26.0)
            && !workspace.accessibilityDisplayShouldReduceTransparency()
            && !workspace.accessibilityDisplayShouldIncreaseContrast();
        if glass == self.glass.is_some() {
            return;
        }
        if glass {
            let Some(main) = MainThreadMarker::new() else {
                return;
            };
            let view = NSGlassEffectView::new(main);
            view.setCornerRadius(0.);
            // SAFETY: This newly created NSView has no superview. GPUI retains
            // it on attachment and owns its placement for the handle's lifetime.
            let native = unsafe { NativeView::new(NonNull::from(&*view).cast(), w, cx) };
            let Ok(native) = native else { return };
            self.glass = Some(native);
            w.set_background_appearance(WindowBackgroundAppearance::Transparent);
        } else {
            self.glass = None;
            w.set_background_appearance(WindowBackgroundAppearance::Opaque);
        }
        cx.notify();
    }
}
