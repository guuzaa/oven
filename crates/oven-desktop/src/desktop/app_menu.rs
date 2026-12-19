//! GPUI stores the menu tree on Windows but doesn't draw it. Keep the original
//! focus while browsing so Edit actions still target the selected text.
use super::*;
use crate::ui::{self, Icon, bar, column};
use gpui::OwnedMenuItem as Entry;

#[derive(Default)]
pub(super) struct Popup {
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
    pub(super) fn toggle_app_menu(&mut self, cx: &mut Context<Self>) {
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
            if popup.cursor.is_none() {
                self.app_menu = None;
            }
            cx.notify();
        }
    }

    pub(super) fn app_menu_key(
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
                let reverse = k.key == "up" || (k.key == "tab" && k.modifiers.shift);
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

    pub(super) fn app_popup(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let popup = self.app_menu.as_ref()?;
        let t = self.theme;
        let mut list = column().on_mouse_down_out(cx.listener(|s, e: &MouseDownEvent, _, cx| {
            // Clicking the title-bar button again closes the menu in its click handler.
            if e.position.x >= px(16.)
                && e.position.x < px(96.)
                && e.position.y >= px((ui::HEADER - ui::CONTROL) / 2.)
                && e.position.y < px((ui::HEADER + ui::CONTROL) / 2.)
            {
                return;
            }
            s.app_menu = None;
            cx.notify();
        }));
        if !popup.path.is_empty() {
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
        Some(ui::popup(point(px(12.), px(ui::HEADER)), list, t))
    }
    pub(super) fn app_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        self.theme
            .control("oven-menu")
            .w(px(80.))
            .aria_label(self.lang.get(Key::AppMenu))
            .px_2()
            .child(bar().gap_1().child("Oven").child(Icon::Down.draw(12.)))
            .on_click(cx.listener(|s, _, _, cx| s.toggle_app_menu(cx)))
    }
}
