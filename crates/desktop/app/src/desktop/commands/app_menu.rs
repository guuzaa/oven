//! GPUI stores the menu tree on Windows but doesn't draw it. Keep the original
//! focus while browsing so Edit actions still target the selected text.
use super::{Link, Mode, ThemeChoice, keyboard};
use crate::desktop::Desktop;
use crate::runtime::preferences::Appearance;
use crate::ui::{self, Icon, column};
use gpui::{
    Anchor, AnyElement, App, Context, KeyDownEvent, MouseDownEvent, Pixels, ScrollHandle, Window,
    anchored, deferred, div, point, prelude::*, px, rgb,
};
use oven_app::AgentMode;

use gpui::OwnedMenuItem as Entry;
use gpui::{Div, Stateful};

#[cfg(not(windows))]
fn shortcut(action: &dyn gpui::Action, w: &Window, cx: &App) -> String {
    w.keystroke_text_for(action, cx)
}

#[cfg(windows)]
pub(in crate::desktop) fn shortcut(action: &dyn gpui::Action, w: &Window, _: &App) -> String {
    let Some(binding) = w.highest_precedence_binding_for_action(action) else {
        return String::new();
    };
    binding
        .keystrokes()
        .iter()
        .map(windows_shortcut)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(windows)]
fn windows_shortcut(key: &gpui::KeybindingKeystroke) -> String {
    let m = key.modifiers();
    let mut label = String::new();
    for (pressed, prefix) in [
        (m.control, "Ctrl+"),
        (m.alt, "Alt+"),
        (m.platform, "Win+"),
        (m.shift, "Shift+"),
    ] {
        if pressed {
            label.push_str(prefix);
        }
    }
    let mut chars = key.key().chars();
    if let Some(first) = chars.next() {
        label.extend(first.to_uppercase());
        label.push_str(chars.as_str());
    }
    label
}

pub(in crate::desktop) const TITLE_HEIGHT: f32 = 36.;

#[derive(Default)]
pub(in crate::desktop) struct Popup {
    anchor: Option<Pixels>,
    // Track the rendered bounds of each panel and its rows for placement and outside clicks.
    root: ScrollHandle,
    path: Vec<(usize, ScrollHandle)>,
    cursor: Option<usize>,
}

impl Popup {
    fn entries(&self, cx: &App) -> Vec<Entry> {
        self.entries_at(self.path.len(), cx)
    }

    fn entries_at(&self, depth: usize, cx: &App) -> Vec<Entry> {
        let mut items: Vec<_> = cx
            .get_menus()
            .unwrap_or_default()
            .into_iter()
            .map(Entry::Submenu)
            .collect();
        for &(i, _) in &self.path[..depth] {
            let Some(Entry::Submenu(menu)) = items.into_iter().nth(i) else {
                return vec![];
            };
            items = menu.items;
        }
        items
    }

    fn panel(&self, depth: usize) -> &ScrollHandle {
        if depth == 0 {
            &self.root
        } else {
            &self.path[depth - 1].1
        }
    }

    fn select(&mut self, depth: usize, index: Option<usize>, submenu: bool) {
        self.path.truncate(depth);
        self.cursor = index;
        if submenu && let Some(i) = self.cursor.take() {
            self.path.push((i, ScrollHandle::new()));
        }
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
        if !self.title_controls_available() {
            return;
        }
        self.menu = None;
        self.app_menu = self.app_menu.is_none().then(Popup::default);
        cx.notify();
    }

    fn choose_entry(&mut self, depth: usize, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = self.app_menu.as_mut() else {
            return;
        };
        if depth > popup.path.len() {
            return;
        }
        let Some(entry) = popup.entries_at(depth, cx).into_iter().nth(index) else {
            return;
        };
        if !Popup::enabled(&entry, w, cx) {
            return;
        }
        match entry {
            Entry::Submenu(_) => {
                popup.select(depth, Some(index), true);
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
            popup.cursor = popup.path.pop().map(|(i, _)| i);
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
                if let Some(index) = popup.cursor
                    && (k.key != "right"
                        || matches!(popup.entries(cx).get(index), Some(Entry::Submenu(_))))
                {
                    let depth = popup.path.len();
                    self.choose_entry(depth, index, w, cx);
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

    fn entry_icon(entry: &Entry, siblings: &[Entry]) -> Icon {
        macro_rules! icons {
            ($action:expr; $($name:ident => $icon:ident),+ $(,)?) => {
                $(if $action.is::<super::$name>() { return Icon::$icon; })+
            };
        }
        if let Entry::Submenu(menu) = entry {
            // GPUI stores no submenu ID. Identify menus by their actions, and
            // disabled empty lists by their parent actions, in every locale.
            let entries = if menu.items.is_empty() {
                siblings
            } else {
                &menu.items
            };
            for child in entries {
                let Entry::Action { action, .. } = child else {
                    continue;
                };
                let action = action.as_any();
                if menu.items.is_empty() {
                    icons! { action; OpenFolder => Clock, Model => Layers }
                } else {
                    icons! { action;
                        About => Oven, OpenFolder => Folder, Undo => New, Sidebar => Monitor,
                        Rename => Chat, Minimize => Maximize, Link => Book,
                        Recent => Clock, ThemeChoice => Sun, Mode => Layers,
                    }
                }
            }
            return Icon::Oven;
        }
        let Entry::Action { action, .. } = entry else {
            return Icon::Dot;
        };
        let action = action.as_any();
        if let Some(link) = action.downcast_ref::<Link>() {
            return match link {
                Link::Docs => Icon::Book,
                Link::Website => Icon::External,
                Link::Repository => Icon::Code,
                Link::Releases => Icon::Refresh,
                Link::Feedback => Icon::Chat,
            };
        }
        if let Some(theme) = action.downcast_ref::<ThemeChoice>() {
            return match theme.0 {
                Appearance::System => Icon::Monitor,
                Appearance::Light => Icon::Sun,
                Appearance::Dark => Icon::Moon,
            };
        }
        if let Some(mode) = action.downcast_ref::<Mode>() {
            return match mode.0 {
                AgentMode::Ask => Icon::Ask,
                AgentMode::Plan => Icon::Plan,
                AgentMode::Ptc => Icon::Layers,
                _ => Icon::Agent,
            };
        }
        #[cfg(windows)]
        icons! { action; QuitAndStop => Server }
        icons! { action;
            Recent => Folder, NewSession => Plus, OpenFolder => FolderAdd, Reveal => FolderOpen,
            Settings => Gear, ToggleWorkbench => RightPanel, Sidebar => Sidebar, Usage => PieChart,
            Pin => Pin, Attach => Paperclip, Model => Cpu, Terminal => Terminal, Rename => NotebookPen,
            Stop => Stop, Close => Close, Find => Search, About => About, CheckUpdates => Refresh,
            Quit => Close, FullScreen => Maximize, Zoom => Maximize, Minimize => Down, Front => Up,
            Undo => Undo, Redo => Redo, CopyText => Copy, Cut => Scissors,
            Paste => Clipboard, SelectAll => SelectAll, Hide => Down, HideOthers => Layers, ShowAll => Up,
        }
        Icon::Oven
    }

    pub(in crate::desktop) fn app_popup(&self, w: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        // Other platforms use native menus. Tests also exercise keyboard navigation.
        if !cfg!(any(windows, test)) {
            return vec![];
        }
        let Some(popup) = &self.app_menu else {
            return vec![];
        };
        let first = usize::from(popup.anchor.is_some());
        let mut panels = vec![];
        for depth in first..=popup.path.len() {
            let placement = if depth == first {
                anchored().position(point(popup.anchor.unwrap_or(px(8.)), px(TITLE_HEIGHT)))
            } else {
                let parent = popup.panel(depth - 1);
                let (Some(mut row), Some(top)) = (
                    parent.bounds_for_item(popup.path[depth - 1].0),
                    parent.bounds_for_item(0),
                ) else {
                    break;
                };
                row.origin.x = parent.bounds().left();
                row.size.width = parent.bounds().size.width;
                anchored()
                    .attach(row, Anchor::TopRight)
                    .offset(point(px(0.), parent.bounds().top() - top.top()))
            };
            let list = self.menu_panel(popup, depth, w, cx);
            panels.push(
                deferred(
                    placement
                        .snap_to_window_with_margin(px(ui::RADIUS))
                        .child(list),
                )
                .with_priority(3 + depth - first)
                .into_any_element(),
            );
        }
        panels
    }

    fn menu_panel(
        &self,
        popup: &Popup,
        depth: usize,
        w: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let first = usize::from(popup.anchor.is_some());
        let mut list = t
            .menu_surface(column())
            .id(("app-panel", depth))
            .track_scroll(popup.panel(depth))
            .when(depth == first, |list| {
                list.on_mouse_down_out(cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    if let Some(p) = &s.app_menu
                        && !p
                            .path
                            .iter()
                            .skip(first)
                            .any(|(_, panel)| panel.bounds().contains(&e.position))
                    {
                        s.app_menu = None;
                        cx.notify();
                    }
                }))
            });
        let entries = popup.entries_at(depth, cx);
        for (i, entry) in entries.iter().enumerate() {
            let icon = Self::entry_icon(entry, &entries);
            let enabled = Popup::enabled(entry, w, cx);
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
                    name.clone(),
                    *checked,
                    false,
                    shortcut(action.as_ref(), w, cx),
                ),
            };
            let expanded = popup.path.get(depth).is_some_and(|(index, _)| *index == i);
            let selected = expanded || (depth == popup.path.len() && popup.cursor == Some(i));
            list = list.child(
                t.menu_item(("app-menu", i), selected, expanded)
                    .debug_selector(move || format!("app-menu-{depth}-{i}"))
                    .when(sub, |row| row.aria_expanded(expanded))
                    .on_hover(cx.listener(move |s, inside: &bool, _, cx| {
                        if !*inside {
                            return;
                        }
                        let Some(p) = &mut s.app_menu else { return };
                        if p.path.len() < depth || expanded {
                            return;
                        }
                        p.select(depth, enabled.then_some(i), sub);
                        cx.notify();
                    }))
                    .aria_label(name.clone())
                    .when(!enabled, |row| row.opacity(0.45).cursor_default())
                    .when(enabled, |row| {
                        row.on_click(
                            cx.listener(move |s, _, w, cx| s.choose_entry(depth, i, w, cx)),
                        )
                    })
                    .child(icon.draw(16.).text_color(rgb(t.muted)))
                    .child(div().flex_1().min_w_0().truncate().child(t.marquee(name)))
                    .when(checked, |row| row.child(t.menu_check(true)))
                    .when(sub, |row| row.child(Icon::Forward.draw(14.)))
                    .when(!shortcut.is_empty(), |row| {
                        row.child(t.muted(shortcut).text_size(px(ui::LABEL)))
                    }),
            );
        }

        list.w(px(if depth == 0 {
            176.
        } else if depth == 1 {
            288.
        } else {
            248.
        }))
    }

    #[cfg(windows)]
    pub(in crate::desktop) fn menu_buttons(
        &self,
        mut left: Pixels,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let t = self.theme;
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
                let selected = self.app_menu.as_ref().is_some_and(|p| {
                    p.anchor.is_some() && p.path.first().is_some_and(|(index, _)| *index == i)
                });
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
                            path: vec![(i, ScrollHandle::new())],
                            root: ScrollHandle::new(),
                            cursor: None,
                            anchor: Some(anchor),
                        });
                        cx.notify();
                    }))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Appearance, Desktop, Entry, Icon};
    use crate::desktop::{Key, Locale, commands::Bar};
    use oven_app::AgentMode;
    use std::{collections::HashSet, mem::discriminant, sync::Arc};

    fn check_icons(items: &[Entry], expected: &[Icon], lang: Locale) {
        use Icon::*;
        let mut actual = Vec::new();
        for item in items {
            if !matches!(item, Entry::Action { .. } | Entry::Submenu(_)) {
                continue;
            }
            let icon = Desktop::entry_icon(item, items);
            actual.push(discriminant(&icon));
            if let Entry::Submenu(menu) = item {
                let children: &[Icon] = match icon {
                    Clock => continue, // Recent workspaces all use the same folder.
                    Folder => &[Plus, FolderAdd, Clock, FolderOpen, Terminal, Close],
                    Chat => &[Plus, NotebookPen, Pin, Cpu, Layers, Paperclip, Stop],
                    Book => &[Book, External, Code, Refresh, Chat],
                    Layers if !menu.items.is_empty() => &[Agent, Layers],
                    _ => &[],
                };
                check_icons(&menu.items, children, lang);
            }
        }
        assert_eq!(
            actual.len(),
            actual.iter().collect::<HashSet<_>>().len(),
            "{lang:?}"
        );
        if !expected.is_empty() {
            assert_eq!(
                actual,
                expected.iter().map(discriminant).collect::<Vec<_>>(),
                "{lang:?}"
            );
        }
    }

    #[test]
    fn window_menu_icons_follow_actions_even_for_empty_submenus() {
        use Icon::*;
        for lang in Locale::ALL {
            for empty in [true, false] {
                let menus = Bar {
                    lang,
                    recent: Arc::new(if empty {
                        vec![]
                    } else {
                        vec!["one".into(), "two".into()]
                    }),
                    sidebar: true,
                    fullscreen: false,
                    zoom_label: Key::MenuMaximize,
                    appearance: Appearance::Light,
                    modes: Arc::new(if empty {
                        vec![]
                    } else {
                        vec![AgentMode::Agent, AgentMode::Ptc]
                    }),
                    mode: (!empty).then_some(AgentMode::Agent),
                    pinned: false,
                }
                .menus()
                .into_iter()
                .map(|m| Entry::Submenu(m.owned()))
                .collect::<Vec<_>>();
                check_icons(
                    &menus,
                    &[Oven, Folder, New, Monitor, Chat, Maximize, Book],
                    lang,
                );
            }
        }
    }

    #[cfg(windows)]
    #[gpui::test]
    fn tray_quit_actions_are_distinct(cx: &mut gpui::TestAppContext) {
        use crate::desktop::{
            commands::{Quit, QuitAndStop},
            gpui_tests::fixture::Ui,
        };
        Ui::new(cx).step(|d, _, cx| {
            let items = d
                .tray_menu(false, cx)
                .into_iter()
                .map(|item| item.owned())
                .collect::<Vec<_>>();
            let icon = |target: &dyn gpui::Action| {
                let entry = items.iter().find(|item| {
                    matches!(item, Entry::Action { action, .. } if action.partial_eq(target))
                }).unwrap();
                Desktop::entry_icon(entry, &items)
            };
            assert!(matches!(icon(&Quit), Icon::Close));
            assert!(matches!(icon(&QuitAndStop), Icon::Server));
        });
    }
}
