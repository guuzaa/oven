use super::*;
impl WindowCheck {
    pub(super) fn memory(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        *self = match *self {
            Self::Restored => {
                let rows = &chat.frame.history.rows;
                if !(chat.frame.levels.session.id.as_deref() == Some("upgrade-fixture")
                    && rows.len() == 2
                    && rows[0].kind == RowKind::User
                    && rows[0].body == "升级前的问题"
                    && rows[1].kind == RowKind::Assistant
                    && rows[1].body == "保留的回答")
                {
                    return Some(false);
                }
                desktop.show_settings(cx);
                desktop.show_section(Section::Memory, cx);
                Self::Notes
            }
            Self::Notes => {
                if chat.notes.busy {
                    return None;
                }
                if desktop
                    .render_check
                    .as_mut()
                    .is_some_and(|check| check.sample("notes", cx))
                {
                    return None;
                }
                let expected = if desktop.render_check.is_some() {
                    1000
                } else {
                    1
                };
                if !desktop.preferences.open
                    || desktop.preferences.section != Some(Section::Memory)
                    || chat.panel() != Panel::Chat
                    || chat.in_settings()
                    || !chat.notes.search.read(cx).focus.is_focused(w)
                    || chat.notes.search.read(cx).bounds().left() < px(182.)
                    || chat.notes.rows.len() != expected
                    || chat.notes.rows[0].source.as_deref() != Some("fixture")
                {
                    return Some(false);
                }
                chat.notes.filter(Some(false));
                if chat.notes.results.len(chat.notes.rows.len()) != 0 {
                    return Some(false);
                }
                chat.notes.filter(None);
                desktop.key(&key("up"), w, cx);
                if desktop.chats[&active].notes.results.cursor != Some(expected - 1) {
                    return Some(false);
                }
                desktop.key(&key("down"), w, cx);
                desktop.key(&key("enter"), w, cx);
                if desktop.chats[&active].notes.selected != Some(0) {
                    return Some(false);
                }
                Self::NotePreview
            }
            Self::NotePreview => {
                if chat.notes.editing
                    || chat.notes.focus().is_some()
                    || !chat.notes.body.read(cx).text.is_empty()
                {
                    return Some(false);
                }
                desktop.key(&key("enter"), w, cx);
                Self::NoteEditor
            }
            Self::NoteEditor => {
                let body = chat.notes.body.read(cx);
                if !desktop.preferences.open
                    || desktop.preferences.section != Some(Section::Memory)
                    || chat.panel() != Panel::Chat
                    || !body.focus.is_focused(w)
                    || body.text.trim() != "保留项目知识"
                {
                    return Some(false);
                }
                chat.notes
                    .body
                    .update(cx, |f, cx| f.set("未保存的编辑".into(), cx));
                click_section(Section::General, desktop, w, cx);
                Self::MemoryAway
            }
            Self::MemoryAway => {
                if !desktop.preferences.open
                    || desktop.preferences.section != Some(Section::General)
                    || chat.panel() != Panel::Chat
                {
                    return Some(false);
                }
                click_section(Section::Memory, desktop, w, cx);
                Self::MemoryReturn
            }
            Self::MemoryReturn => {
                let body = chat.notes.body.read(cx);
                if !body.focus.is_focused(w)
                    || body.text != "未保存的编辑"
                    || desktop.memory_chat() != Some(active)
                {
                    return Some(false);
                }
                desktop.navigate_back(cx);
                let notes = &desktop.chats[&active].notes;
                if notes.editing || notes.selected != Some(0) {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                let chat = &desktop.chats[&active];
                if chat.notes.selected.is_some()
                    || desktop.memory_chat() != Some(active)
                    || chat.in_settings()
                {
                    return Some(false);
                }
                desktop.navigate_back(cx);
                if !desktop.chats[&active].notes.rows.is_empty()
                    || !desktop.preferences.open
                    || desktop.preferences.section.is_some()
                {
                    return Some(false);
                }
                desktop.close_settings(cx);
                desktop.handoff(active, cx);
                Self::Handoff
            }
            Self::Handoff => {
                let draft = &chat.composer.draft.read(cx).text;
                return Some(
                    chat.frame.levels.session.id.is_none()
                        && draft.contains("升级前的问题")
                        && draft.contains("保留的回答")
                        && draft.contains("upgrade-fixture")
                        && chat.frame.history.rows.is_empty()
                        && chat.frame.levels.phase.is_idle(),
                );
            }
            _ => unreachable!("unexpected window check step {self:?}"),
        };
        cx.notify();
        None
    }
}

fn click_section(
    section: Section,
    desktop: &mut Desktop,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) {
    if w.viewport_size() == gpui::size(px(780.), px(580.)) {
        let index = Section::available(true)
            .iter()
            .position(|&item| item == section)
            .unwrap();
        left_click(gpui::point(px(100.), px(110. + 46. * index as f32)), w, cx);
    } else {
        desktop.show_section(section, cx);
    }
}
