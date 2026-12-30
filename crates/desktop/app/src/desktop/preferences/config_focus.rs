//! Use the same GPUI click listeners for pointer, Enter and Space. The config
//! page can be taller than the window, so reveal each newly focused control.
use super::Desktop;
use crate::desktop::Field;
use gpui::{
    Bounds, Context, Div, FocusHandle, Pixels, ScrollHandle, Stateful, Window, canvas, prelude::*,
    px, rgb,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

struct Button {
    focus: FocusHandle,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

#[derive(Default)]
pub(in crate::desktop) struct ConfigFocus {
    pub scroll: ScrollHandle,
    buttons: RefCell<BTreeMap<&'static str, Button>>,
}

impl ConfigFocus {
    #[cfg(all(test, debug_assertions))]
    pub(in crate::desktop) fn focused_button(&self, w: &Window) -> Option<&'static str> {
        self.buttons
            .borrow()
            .iter()
            .find(|(_, button)| button.focus.is_focused(w))
            .map(|(&id, _)| id)
    }

    fn focused(&self, w: &Window) -> Option<Bounds<Pixels>> {
        self.buttons
            .borrow()
            .values()
            .find(|button| button.focus.is_focused(w))
            .map(|button| button.bounds.get())
    }

    fn reveal(&self, target: Bounds<Pixels>) {
        // Field bounds measure the text, leaving its border and padding outside.
        let view = self.scroll.bounds().inset(px(16.));
        let delta = if target.top() < view.top() {
            view.top() - target.top()
        } else if target.bottom() > view.bottom() {
            view.bottom() - target.bottom()
        } else {
            return;
        };
        let mut offset = self.scroll.offset();
        offset.y = (offset.y + delta).clamp(-self.scroll.max_offset().y, px(0.));
        self.scroll.set_offset(offset);
    }

    pub(in crate::desktop) fn reveal_field(&self, i: usize, bounds: Bounds<Pixels>) {
        if i == crate::runtime::settings::TITLE_FIELD
            && let Some(button) = self.buttons.borrow().get("title-off")
        {
            let mut target = bounds;
            target.size.height =
                (button.bounds.get().bottom() - bounds.top()).max(bounds.size.height);
            if target.size.height < self.scroll.bounds().size.height - px(32.) {
                return self.reveal(target);
            }
        }
        self.reveal(bounds);
    }
}

impl Desktop {
    pub(in crate::desktop) fn focus_config_field(
        &self,
        index: usize,
        field: &gpui::Entity<Field>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        field.read(cx).focus.clone().focus(w, cx);
        // Search can land below the fold. Wait until the new section is laid out.
        let view = cx.weak_entity();
        let field = field.clone();
        w.on_next_frame(move |w, cx| {
            if let Some(view) = view.upgrade()
                && field.read(cx).focus.is_focused(w)
            {
                view.read(cx)
                    .preferences
                    .config_focus
                    .reveal_field(index, field.read(cx).bounds());
                w.refresh();
            }
        });
    }

    pub(in crate::desktop) fn config_button(
        &self,
        id: &'static str,
        button: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let mut buttons = self.preferences.config_focus.buttons.borrow_mut();
        let control = buttons.entry(id).or_insert_with(|| Button {
            focus: cx.focus_handle().tab_stop(true),
            bounds: Rc::default(),
        });
        let bounds = control.bounds.clone();
        button
            .debug_selector(move || id.into())
            .track_focus(&control.focus)
            .focus_visible(|style| style.border_1().border_color(rgb(self.theme.focus)))
            .relative()
            .child(
                canvas(move |rect, _, _| bounds.set(rect), |_, _, _, _| ())
                    .absolute()
                    .inset_0(),
            )
    }

    pub(in crate::desktop) fn tab_config(
        &self,
        reverse: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prefs = &self.preferences;
        if prefs.busy {
            return;
        }
        let controls = &prefs.config_focus;
        let fields = prefs.config.as_ref().map(|form| &form.fields);
        let field_bounds = |w: &Window, cx: &gpui::App| {
            fields?
                .iter()
                .map(|f| f.read(cx))
                .enumerate()
                .find(|(_, f)| f.focus.is_focused(w))
                .map(|(i, f)| (i, f.bounds()))
        };
        if let Some(fields) = fields
            && field_bounds(w, cx).is_none()
            && controls.focused(w).is_none()
        {
            // Preserve the first Tab / Shift+Tab destinations for numeric edits.
            super::super::commands::keyboard::cycle_focus(
                &fields.each_ref()[..crate::runtime::settings::TITLE_FIELD],
                reverse,
                w,
                cx,
            );
        } else if reverse {
            w.focus_prev(cx);
        } else {
            w.focus_next(cx);
        }
        if let Some((i, bounds)) = field_bounds(w, cx) {
            controls.reveal_field(i, bounds);
        } else if let Some(bounds) = controls.focused(w) {
            controls.reveal(bounds);
        }
        cx.notify();
    }
}
