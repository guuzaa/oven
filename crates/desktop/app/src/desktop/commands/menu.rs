use super::keyboard;
use crate::desktop::{Activity, Desktop, Key, Session, sessions};
use crate::ui::{Icon, column};
use gpui::{AnyElement, Context, KeyDownEvent, Pixels, Point, Window, div, prelude::*, px, rgb};
use std::path::PathBuf;
use std::rc::Rc;

pub(in crate::desktop) enum Subject {
    Message(usize),
    MessageMore(usize),
    Session(Rc<sessions::Item>),
    Workspace(PathBuf),
}

pub(in crate::desktop) struct Menu {
    position: Point<Pixels>,
    from_header: bool,
    pub subject: Subject,
    pub selected: Option<Key>,
}

impl Desktop {
    pub(in crate::desktop) fn header_menu_open(&self) -> bool {
        self.menu.as_ref().is_some_and(|menu| menu.from_header)
    }

    pub(in crate::desktop) fn show_header_menu(&mut self, position: Point<Pixels>) {
        let Some(id) = self.active else { return };
        let session = &self.sessions[&id];
        let item = self.sidebar.live_item(id, session, self.lang);
        self.open_menu(position, Subject::Session(Rc::new(item)), true);
    }

    pub(in crate::desktop) fn show_menu(&mut self, position: Point<Pixels>, subject: Subject) {
        self.open_menu(position, subject, false);
    }

    fn open_menu(&mut self, position: Point<Pixels>, subject: Subject, from_header: bool) {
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
            from_header,
            subject,
            selected: None,
        });
    }

    fn session_id<'a>(&'a self, target: &'a sessions::Target) -> Option<&'a str> {
        target.saved_id(|id| self.sessions.get(&id)?.saved_id())
    }

    fn menu_items(&self, subject: &Subject) -> Vec<(Key, Icon)> {
        let mut items = vec![];
        match subject {
            Subject::Message(index) | Subject::MessageMore(index) => {
                let more = matches!(subject, Subject::MessageMore(_));
                let Some(session) = self.reading_id().and_then(|id| self.sessions.get(&id)) else {
                    return items;
                };
                let row = Activity::block(&session.frame, *index);
                if !more && (row.is_some() || session.pending().is_some()) {
                    items.push((Key::Copy, Icon::Copy));
                }
                if self.active == self.reading_id() && session.can_ask_side(*index) {
                    items.push((Key::SideChat, Icon::Chat));
                }
                if session.quotable(*index) {
                    items.push((Key::Quote, Icon::Quote));
                }
                if !more
                    && self.active == self.reading_id()
                    && self.can_branch(session)
                    && let Some(action) = row.and_then(|r| r.branch_action())
                    && (action != Key::Edit || session.idle())
                {
                    items.push(if action == Key::Edit {
                        (Key::EditSend, Icon::New)
                    } else {
                        (Key::Fork, Icon::Fork)
                    });
                }
                if session.activity.is_final_reply(*index) {
                    items.push((Key::ExportAnswer, Icon::External));
                }
            }
            Subject::Session(item) => {
                items.push((
                    if item.pinned {
                        Key::UnpinSession
                    } else {
                        Key::PinSession
                    },
                    Icon::Pin,
                ));
                let read_only = matches!(item.target, sessions::Target::Live(id) if self.sessions.get(&id).is_some_and(Session::read_only));
                if !read_only && self.session_id(&item.target).is_some() {
                    items.push((Key::RenameSession, Icon::NotebookPen));
                }
                items.push((Key::CopyTitle, Icon::Copy));
                if !read_only {
                    items.push((Key::DeleteSession, Icon::Trash));
                }
            }
            Subject::Workspace(_) => {
                items.push((Key::New, Icon::Plus));
                items.push((Key::DeleteWorkspace, Icon::Trash));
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
            Subject::Message(index) | Subject::MessageMore(index) => self.message_action(
                index,
                if action == Key::EditSend {
                    Key::Edit
                } else {
                    action
                },
                w,
                cx,
            ),
            Subject::Workspace(root) if action == Key::DeleteWorkspace => {
                self.confirm_workspace(root, w, cx)
            }
            Subject::Workspace(root) => self.open(root, None, cx),
            Subject::Session(item) => match action {
                Key::CopyTitle => self.copy_text(item.title.to_string(), cx),
                Key::RenameSession => {
                    if let Some(id) = self.session_id(&item.target) {
                        self.open_editor(id.to_owned(), item.title.to_string(), w, cx);
                    }
                }
                Key::DeleteSession => self.confirm_delete(item, w, cx),
                Key::PinSession | Key::UnpinSession => self.toggle_pin(&item.target, cx),
                _ => unreachable!(),
            },
        }
    }

    pub(in crate::desktop) fn menu_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &self.menu else { return };
        let k = &e.keystroke;
        cx.notify();
        match k.key.as_str() {
            "up" | "down" | "tab" => {
                let items = self.menu_items(&menu.subject);
                let current = items.iter().position(|x| Some(x.0) == menu.selected);
                let reverse = keyboard::backwards(k);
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

    pub(in crate::desktop) fn popup(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let t = self.theme;
        let mut content = column().on_mouse_down_out(cx.listener(|s, _, _, cx| {
            s.menu = None;
            cx.notify();
        }));
        if matches!(menu.subject, Subject::Session(_)) {
            content = content.debug_selector(|| "session-menu".into());
            if menu.from_header
                && let Some(session) = self.active_session()
            {
                content = content
                    .child(
                        crate::ui::bar()
                            .px_2()
                            .py_1()
                            .gap_2()
                            .child(
                                div()
                                    .id("menu-workspace")
                                    .tooltip(crate::ui::hint(
                                        t,
                                        oven_host::display_path(&session.root),
                                    ))
                                    .child(Icon::Folder.draw(15.).text_color(rgb(t.muted))),
                            )
                            .child(
                                t.muted_marquee(crate::desktop::sidebar::name(&session.root))
                                    .truncate()
                                    .flex_1(),
                            ),
                    )
                    .child(div().mx_2().my_1().h(px(1.)).bg(rgb(t.line)));
            }
        }
        for (index, (action, icon)) in self.menu_items(&menu.subject).into_iter().enumerate() {
            if action == Key::DeleteSession {
                content = content.child(div().mx_2().my_1().h(px(1.)).bg(rgb(t.line)));
            }
            let selected = menu.selected == Some(action);
            content = content.child(
                t.nav(("menu-action", index), icon, self.lang.get(action))
                    .aria_selected(selected)
                    .when(selected, |b| b.bg(rgb(t.selected)))
                    .when(
                        matches!(action, Key::DeleteSession | Key::DeleteWorkspace),
                        |b| b.text_color(rgb(t.bad)),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| s.choose_action(action, w, cx))),
            );
        }
        Some(crate::ui::popup(menu.position, content, t))
    }
}

#[cfg(test)]
mod tests {
    use super::{Icon, Key, Rc, Subject};
    use crate::desktop::gpui_tests::fixture::Ui;

    #[gpui::test]
    fn context_menu_icons_match_the_same_window_actions(cx: &mut gpui::TestAppContext) {
        Ui::new(cx).step(|d, _, _| {
            let id = d.active.unwrap();
            let c = d.sessions.get_mut(&id).unwrap();
            c.frame.levels.session.id = Some("saved".into());
            c.frame.levels.session.persisted = true;
            let workspace = Subject::Workspace(c.root.clone());
            let session = Subject::Session(Rc::new(d.sidebar.live_item(id, c, d.lang)));
            let icon = |subject, key| {
                d.menu_items(subject)
                    .into_iter()
                    .find(|(action, _)| *action == key)
                    .unwrap()
                    .1
            };
            assert!(matches!(icon(&workspace, Key::New), Icon::Plus));
            assert!(matches!(
                icon(&session, Key::RenameSession),
                Icon::NotebookPen
            ));
        });
    }
}
