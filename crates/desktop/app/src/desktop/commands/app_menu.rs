//! GPUI stores the menu tree on Windows but doesn't draw it. Keep the original
//! focus while browsing so Edit actions still target the selected text.
use super::keyboard;
use crate::desktop::{Desktop, Key};
use crate::ui::{self, Icon, column};
use gpui::{
    AnyElement, App, Context, KeyDownEvent, MouseDownEvent, Pixels, Window, div, point, prelude::*,
    px, rgb,
};

use gpui::OwnedMenuItem as Entry;
#[cfg(windows)]
use gpui::{Div, Stateful};

pub(in crate::desktop) const TITLE_HEIGHT: f32 = 36.;

#[derive(Default)]
pub(in crate::desktop) struct Popup {
    anchor: Option<Pixels>,
    path: Vec<usize>,
    cursor: Option<usize>,
}

impl Popup {
    fn entries(&self, cx: &App) -> Vec<Entry> {
        let mut items: Vec<_> = cx
            .get_menus()
            .unwrap_or_default()
            .into_iter()
            .map(Entry::Submenu)
            .collect();
        for &i in &self.path {
            let Some(Entry::Submenu(menu)) = items.into_iter().nth(i) else {
                return vec![];
            };
            items = menu.items;
        }
        items
    }

    fn enabled(item: &Entry, w: &Window, cx: &App) -> bool {
        match item {
            Entry::Submenu(menu) => !menu.disabled,
            Entry::Action {
                action, disabled, ..
            } => !disabled && w.is_action_available(action.as_ref(), cx),
            _ => false,
        }
    }
}
impl Desktop {
    pub(in crate::desktop) fn toggle_app_menu(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.app_menu = self.app_menu.is_none().then(Popup::default);
        cx.notify();
    }

    fn choose_entry(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = self.app_menu.as_mut() else {
            return;
        };
        let Some(entry) = popup.entries(cx).into_iter().nth(index) else {
            return;
        };
        if !Popup::enabled(&entry, w, cx) {
            return;
        }
        match entry {
            Entry::Submenu(_) => {
                popup.path.push(index);
                popup.cursor = None;
            }
            Entry::Action { action, .. } => {
                self.app_menu = None;
                w.dispatch_action(action, cx);
            }
            _ => return,
        }
        cx.notify();
    }

    fn back_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(popup) = self.app_menu.as_mut() {
            popup.cursor = popup.path.pop();
            if popup.cursor.is_none() || (popup.anchor.is_some() && popup.path.is_empty()) {
                self.app_menu = None;
            }
            cx.notify();
        }
    }

    pub(in crate::desktop) fn app_menu_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &e.keystroke;
        if cfg!(windows) && k.key == "f10" && !k.modifiers.shift {
            self.toggle_app_menu(cx);
            cx.stop_propagation();
            return;
        }
        let Some(popup) = self.app_menu.as_mut() else {
            return;
        };
        match k.key.as_str() {
            "escape" | "left" => self.back_menu(cx),
            "enter" | "right" | "space" => {
                if let Some(index) = popup.cursor {
                    self.choose_entry(index, w, cx);
                }
            }
            "tab" | "up" | "down" => {
                let selectable: Vec<_> = popup
                    .entries(cx)
                    .iter()
                    .enumerate()
                    .filter_map(|(i, item)| Popup::enabled(item, w, cx).then_some(i))
                    .collect();
                let pos = selectable.iter().position(|&i| Some(i) == popup.cursor);
                let reverse = keyboard::backwards(k);
                popup.cursor =
                    keyboard::next_index(selectable.len(), pos, reverse).map(|i| selectable[i]);
                cx.notify();
            }
            _ => {
                self.app_menu = None;
                cx.notify();
                return;
            }
        }
        cx.stop_propagation();
    }

    pub(in crate::desktop) fn app_popup(
        &self,
        w: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let popup = self.app_menu.as_ref()?;
        let t = self.theme;
        let mut list = column().on_mouse_down_out(cx.listener(|s, _: &MouseDownEvent, _, cx| {
            s.app_menu = None;
            cx.notify();
        }));
        if popup.path.len() > usize::from(popup.anchor.is_some()) {
            list = list.child(
                t.nav("back-menu", Icon::Back, self.lang.get(Key::AppMenu))
                    .on_click(cx.listener(|s, _, _, cx| s.back_menu(cx))),
            );
        }
        for (i, entry) in popup.entries(cx).into_iter().enumerate() {
            let enabled = Popup::enabled(&entry, w, cx);
            let (name, checked, sub, shortcut) = match entry {
                Entry::Separator => {
                    list = list.child(div().my_1().h(px(1.)).bg(rgb(t.line)));
                    continue;
                }
                Entry::SystemMenu(_) => continue,
                Entry::Submenu(menu) => (menu.name.to_string(), false, true, String::new()),
                Entry::Action {
                    name,
                    checked,
                    action,
                    ..
                } => (
                    name,
                    checked,
                    false,
                    w.keystroke_text_for(action.as_ref(), cx),
                ),
            };
            let selected = popup.cursor == Some(i);
            list = list.child(
                t.control(("app-menu", i))
                    .aria_label(name.clone())
                    .aria_selected(selected)
                    .px_2()
                    .gap_1()
                    .when(selected, |row| row.bg(rgb(t.selected)))
                    .when(!enabled, |row| row.opacity(0.45).cursor_default())
                    .when(enabled, |row| {
                        row.on_click(cx.listener(move |s, _, w, cx| s.choose_entry(i, w, cx)))
                    })
                    .child(
                        div()
                            .w(px(15.))
                            .when(checked, |slot| slot.child(Icon::Check.draw(14.))),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .when(sub, |row| row.child(Icon::Forward.draw(14.)))
                    .when(!shortcut.is_empty(), |row| {
                        row.child(t.muted(shortcut).text_size(px(ui::LABEL)))
                    }),
            );
        }

        Some(ui::popup(
            point(popup.anchor.unwrap_or(px(8.)), px(TITLE_HEIGHT)),
            list,
            t,
        ))
    }

    #[cfg(windows)]
    pub(in crate::desktop) fn menu_buttons(&self, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        let t = self.theme;
        let mut left = px(40.); // Sidebar toggle including its margins.
        cx.get_menus()
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, menu)| {
                let width = px(20.
                    + menu
                        .name
                        .chars()
                        .map(|c| if c.is_ascii() { 8. } else { 14. })
                        .sum::<f32>());
                let anchor = left;
                left += width;
                let selected = self
                    .app_menu
                    .as_ref()
                    .is_some_and(|p| p.anchor.is_some() && p.path.first() == Some(&i));
                t.control(("window-menu", i))
                    .debug_selector(move || format!("window-menu-{i}"))
                    .w(width)
                    .h(px(28.))
                    .rounded(px(5.))
                    .aria_label(menu.name.clone())
                    .aria_expanded(selected)
                    .when(selected, |b| b.bg(rgb(t.selected)).text_color(rgb(t.ink)))
                    .child(menu.name)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.menu = None;
                        s.app_menu = (!selected).then(|| Popup {
                            path: vec![i],
                            cursor: None,
                            anchor: Some(anchor),
                        });
                        cx.notify();
                    }))
            })
            .collect()
    }
}
