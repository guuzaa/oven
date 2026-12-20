use super::*;
use crate::ui::{Icon, column};
use std::rc::Rc;

pub(super) enum Subject {
    Message(usize),
    Session(Rc<sessions::Item>),
    Project(PathBuf),
}

pub(super) struct Menu {
    position: Point<Pixels>,
    pub subject: Subject,
    pub selected: Option<Key>,
}

impl Desktop {
    pub(super) fn show_menu(&mut self, position: Point<Pixels>, subject: Subject) {
        self.app_menu = None;
        if let Subject::Session(item) = &subject
            && let sessions::Target::Saved(root, id) = &item.target
            && self.sidebar.remote_draft(root, id)
        {
            self.menu = None;
            return;
        }
        self.menu = Some(Menu {
            position,
            subject,
            selected: None,
        });
    }

    fn session_id(&self, target: &sessions::Target) -> Option<String> {
        match target {
            sessions::Target::Live(id) => self.chats.get(id)?.saved_id().map(str::to_owned),
            sessions::Target::Saved(_, id) => Some(id.clone()),
        }
    }
    fn menu_items(&self, subject: &Subject) -> Vec<(Key, Icon)> {
        let mut items = vec![];
        match subject {
            Subject::Message(index) => {
                let Some(chat) = self.active.and_then(|id| self.chats.get(&id)) else {
                    return items;
                };
                let row = Activity::row(&chat.frame, *index);
                if row.is_some() || chat.pending().is_some() {
                    items.push((Key::Copy, Icon::Copy));
                }
                if self.can_branch(chat)
                    && let Some(action) = row.and_then(|r| r.branch_action())
                {
                    items.push(if action == Key::Edit {
                        (Key::EditBranch, Icon::New)
                    } else {
                        (Key::Fork, Icon::Fork)
                    });
                }
            }
            Subject::Session(item) => {
                items.push((
                    if item.pinned {
                        Key::UnpinChat
                    } else {
                        Key::PinChat
                    },
                    Icon::Pin,
                ));
                if let sessions::Target::Live(id) = item.target
                    && self
                        .chats
                        .get(&id)
                        .is_some_and(|c| c.idle() && c.saved_id().is_some())
                {
                    items.push((Key::Handoff, Icon::Forward));
                }
                if !matches!(item.target, sessions::Target::Live(id) if self.chats.get(&id).is_some_and(Chat::read_only))
                {
                    if self.session_id(&item.target).is_some() {
                        items.push((Key::RenameChat, Icon::Chat));
                    }
                    items.push((Key::DeleteChat, Icon::Trash));
                }
            }
            Subject::Project(_) => {
                items.push((Key::New, Icon::New));
                items.push((Key::DeleteProject, Icon::Trash));
            }
        }
        items
    }

    fn choose_action(&mut self, action: Key, w: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else { return };
        cx.notify();
        if !self.menu_items(&menu.subject).iter().any(|x| x.0 == action) {
            return;
        }
        match menu.subject {
            Subject::Message(index) => self.message_action(
                index,
                if action == Key::EditBranch {
                    Key::Edit
                } else {
                    action
                },
                w,
                cx,
            ),
            Subject::Project(root) if action == Key::DeleteProject => {
                self.confirm_project(root, w, cx)
            }
            Subject::Project(root) => self.open(root, None, cx),
            Subject::Session(item) => match action {
                Key::Handoff => {
                    if let sessions::Target::Live(id) = item.target {
                        self.handoff(id, cx)
                    }
                }
                Key::RenameChat => {
                    if let Some(id) = self.session_id(&item.target) {
                        self.edit_title(id, item.title.to_string(), w, cx);
                    }
                }
                Key::DeleteChat => self.confirm_delete(item, w, cx),
                _ => self.toggle_pin(&item.target, cx),
            },
        }
    }

    pub(super) fn menu_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &self.menu else { return };
        let k = &e.keystroke;
        cx.notify();
        match k.key.as_str() {
            "up" | "down" | "tab" => {
                let items = self.menu_items(&menu.subject);
                let current = items.iter().position(|x| Some(x.0) == menu.selected);
                let reverse = k.key == "up" || (k.key == "tab" && k.modifiers.shift);
                if let Some(i) = keyboard::next_index(items.len(), current, reverse) {
                    self.menu.as_mut().unwrap().selected = Some(items[i].0);
                }
            }
            "enter" | "space" => {
                if !e.is_held
                    && let Some(action) = menu.selected
                {
                    self.choose_action(action, w, cx)
                }
            }
            "escape" => self.menu = None,
            _ => {
                self.menu = None;
                return;
            }
        }
        cx.stop_propagation();
    }

    pub(super) fn popup(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let t = self.theme;
        let mut content = column().on_mouse_down_out(cx.listener(|s, _, _, cx| {
            s.menu = None;
            cx.notify();
        }));
        for (index, (action, icon)) in self.menu_items(&menu.subject).into_iter().enumerate() {
            let selected = menu.selected == Some(action);
            content = content.child(
                t.nav(("menu-action", index), icon, self.lang.get(action))
                    .aria_selected(selected)
                    .when(selected, |b| b.bg(rgb(t.selected)))
                    .when(
                        matches!(action, Key::DeleteChat | Key::DeleteProject),
                        |b| b.text_color(rgb(t.bad)),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| s.choose_action(action, w, cx))),
            );
        }
        Some(crate::ui::popup(menu.position, content, t))
    }
}
