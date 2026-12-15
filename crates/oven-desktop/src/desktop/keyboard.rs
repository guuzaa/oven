use super::*;

pub(super) fn next_index(len: usize, current: Option<usize>, reverse: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(if reverse {
        (current.unwrap_or(0) + len - 1) % len
    } else {
        current.map_or(0, |i| (i + 1) % len)
    })
}

fn cycle_focus(fields: &[&Entity<Field>], reverse: bool, w: &mut Window, cx: &mut App) -> usize {
    let current = fields.iter().position(|f| f.read(cx).focus.is_focused(w));
    let next = if reverse {
        (current.unwrap_or(0) + fields.len() - 1) % fields.len()
    } else {
        current.map_or(0, |i| (i + 1) % fields.len())
    };
    fields[next].read(cx).focus.clone().focus(w, cx);
    next
}

impl Desktop {
    pub(super) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if e.is_held && matches!(k.key.as_str(), "escape" | "enter") {
            return;
        }
        if let Some(c) = self.active.and_then(|i| self.chats.get(&i))
            && [
                &c.composer.draft,
                &c.prompt.answer,
                &c.notes.search,
                &c.notes.description,
                &c.notes.body,
                &c.setup.provider,
                &c.setup.key,
                &c.setup.endpoint,
                &c.setup.model,
                &c.setup.window,
                &c.setup.output,
                &c.model,
            ]
            .iter()
            .any(|f| f.read(cx).focus.is_focused(w) && f.read(cx).composing())
        {
            return;
        }
        if let Some(editor) = &self.editor {
            if k.key == "escape" && !editor.field.read(cx).composing() {
                self.editor = None;
                self.refocus = true;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        let cmd = if cfg!(target_os = "macos") {
            k.modifiers.platform
        } else {
            k.modifiers.control
        };
        if self.sidebar.search.read(cx).focus.is_focused(w)
            && self.sidebar.search.read(cx).composing()
        {
            return;
        }
        if self.sidebar.filtering && k.key == "escape" && !self.preferences.open {
            self.clear_search(cx);
            self.refocus = true;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.sidebar.search.read(cx).focus.is_focused(w) && !cmd {
            if matches!(k.key.as_str(), "up" | "down" | "enter")
                || (k.key == "f10" && k.modifiers.shift)
            {
                let results = self
                    .groups(cx)
                    .iter()
                    .enumerate()
                    .flat_map(|(group, g)| g.chats.iter().map(move |item| (group, item)))
                    .collect::<Vec<_>>();
                let current = results.iter().position(|(_, item)| {
                    Some(&item.target) == self.sidebar.search_target.as_ref()
                });
                if k.key == "enter" || k.key == "f10" {
                    if let Some((_, item)) = results.get(current.unwrap_or(0)) {
                        if k.key == "enter" {
                            self.select_session(item.target.clone(), cx);
                        } else if !self.sidebar.search.read(cx).text.trim().is_empty() {
                            self.show_menu(
                                self.sidebar.search.read(cx).bounds().bottom_left(),
                                menu::Subject::Session((*item).clone()),
                            );
                            cx.notify();
                        }
                    }
                } else if !self.sidebar.search.read(cx).text.trim().is_empty()
                    && let Some(i) = next_index(results.len(), current, k.key == "up")
                {
                    let (group, item) = results[i];
                    self.sidebar.tree_scroll.scroll_to_item(group + 1 + i);
                    self.sidebar.search_target = Some(item.target.clone());
                    cx.notify();
                }
                cx.stop_propagation();
            }
            return;
        }
        if self.preferences.open {
            if let Some(ext) = &self.preferences.extension
                && ext.editing
            {
                let fields = ext.fields.iter().collect::<Vec<_>>();
                if fields.iter().any(|f| f.read(cx).composing()) {
                    return;
                }
                match k.key.as_str() {
                    "s" if cmd => self.save_extension(cx),
                    "tab" => {
                        cycle_focus(&fields, k.modifiers.shift, w, cx);
                    }
                    "escape" => self.edit_extension(false, cx),
                    _ => return,
                }
                cx.stop_propagation();
                return;
            }
            let fields = &self.preferences.fields;
            if fields.iter().any(|f| f.read(cx).composing()) {
                return;
            }
            let p = &self.preferences;
            let sections = Section::available(self.active.is_some());
            let choices = match p.section {
                None => sections.len(),
                Some(Section::Language) => Locale::ALL.len(),
                _ => 0,
            };
            match k.key.as_str() {
                "escape" => self.navigate_back(cx),
                "up" | "down" | "tab" if choices > 0 => {
                    let reverse = k.key == "up" || (k.key == "tab" && k.modifiers.shift);
                    let current = p.cursor.or_else(|| {
                        p.section
                            .and_then(|_| Locale::ALL.iter().position(|&l| l == self.lang))
                    });
                    self.preferences.cursor = Some(if reverse {
                        (current.unwrap_or(0) + choices - 1) % choices
                    } else {
                        current.map_or(0, |i| (i + 1) % choices)
                    });
                    cx.notify();
                }
                "enter" if choices > 0 => {
                    if let Some(i) = p.cursor {
                        if p.section.is_none() {
                            if let Some(&section) = sections.get(i) {
                                self.show_section(section, cx);
                            }
                        } else {
                            self.switch_language(Locale::ALL[i], cx);
                        }
                    }
                }
                _ if p.section != Some(Section::Config) => return,
                "s" if cmd => self.config_task(true, cx),
                "enter" if fields.iter().any(|f| f.read(cx).focus.is_focused(w)) => {
                    self.config_task(true, cx)
                }
                "tab" if self.preferences.initial.is_some() && !self.preferences.busy => {
                    cycle_focus(&fields.each_ref(), k.modifiers.shift, w, cx);
                }
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if cmd && k.key == "," {
            self.show_settings(cx);
            cx.stop_propagation();
            return;
        }
        if let Some(id) = self.active
            && let Some(chat) = self.chats.get_mut(&id)
            && chat.panel() == Panel::Memory
        {
            let notes = &mut chat.notes;
            match k.key.as_str() {
                "escape" => self.navigate_back(cx),
                "enter" if notes.selected.is_some() && !notes.editing => {
                    notes.editing = true;
                    self.refocus = true;
                    cx.notify();
                }
                "c" if cmd && notes.selected.is_some() && !notes.editing => {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        notes.body.read(cx).text.clone(),
                    ));
                }
                "s" if cmd && notes.editing => self.save_note(false, cx),
                "tab" if notes.editing => {
                    cycle_focus(&[&notes.description, &notes.body], k.modifiers.shift, w, cx);
                }
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if self.in_settings() && (cmd || !matches!(k.key.as_str(), "escape" | "tab" | "enter")) {
            return;
        }
        if cmd && k.key == "f" {
            self.show_search(w, cx);
            cx.stop_propagation();
            return;
        }
        if cmd && k.key == "o" {
            self.choose(cx);
            cx.stop_propagation();
            return;
        }
        let Some(i) = self.active else { return };
        let c = self.chats.get_mut(&i).unwrap();
        if cmd {
            match k.key.as_str() {
                "n" => {
                    let root = c.root.clone();
                    self.open(root, None, cx)
                }
                "b" => {
                    self.sidebar.open = !self.sidebar.open;
                    self.refocus =
                        !self.sidebar.open && self.sidebar.search.read(cx).focus.is_focused(w);
                }
                "c" => self.reading_mut().copy(cx),
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some(index) = c.mode_cursor {
            match k.key.as_str() {
                "escape" => c.mode_cursor = None,
                "up" => {
                    c.mode_cursor = Some((index + c.frame.modes.len() - 1) % c.frame.modes.len())
                }
                "down" => c.mode_cursor = Some((index + 1) % c.frame.modes.len()),
                "enter" => c.select_mode(c.frame.modes[index]),
                _ => return,
            }
            self.refocus = true;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match k.key.as_str() {
            "escape" if c.panel() != Panel::Chat => {
                self.navigate_back(cx);
            }
            "escape" if c.todos_open => c.todos_open = false,
            "escape" => c.cancel(),
            "tab" if c.panel() == Panel::Setup => {
                let fields = c.setup.fields();
                let next = cycle_focus(&fields, k.modifiers.shift, w, cx);
                c.setup.reveal(fields[next], w);
            }
            "enter" if !k.modifiers.shift => {
                self.chat_action(i, cx, Chat::send);
            }
            "pageup" | "pagedown"
                if matches!(c.panel(), Panel::Chat | Panel::Files | Panel::Patch) =>
            {
                let direction = if k.key == "pageup" { -1.0 } else { 1.0 };
                if c.panel() == Panel::Chat && c.pending().is_some() {
                    let handle = if k.modifiers.shift {
                        &c.prompt.options
                    } else {
                        &c.prompt.question
                    };
                    let mut offset = handle.offset();
                    offset.y = (offset.y - handle.bounds().size.height * direction)
                        .clamp(-handle.max_offset().y, px(0.));
                    handle.set_offset(offset);
                } else {
                    let list = if c.panel() == Panel::Patch {
                        &c.patch.list
                    } else if c.panel() == Panel::Files {
                        &c.files.state
                    } else {
                        &c.list
                    };
                    list.scroll_by(w.viewport_size().height * 0.55 * direction)
                }
            }
            "up" | "down" if c.panel() == Panel::Chat && c.pending().is_some() => {
                let n = c.pending().unwrap().options.len();
                c.prompt.selected = Some(match (k.key.as_str(), c.prompt.selected) {
                    ("up", Some(j)) => (j + n - 1) % n,
                    ("up", None) => n - 1,
                    (_, Some(j)) => (j + 1) % n,
                    _ => 0,
                });
                c.prompt.options.scroll_to_item(c.prompt.selected.unwrap());
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify()
    }
}

#[cfg(test)]
mod tests {
    use super::next_index;

    #[test]
    fn keyboard_selection_starts_at_either_end_and_wraps() {
        assert_eq!(next_index(0, None, true), None);
        assert_eq!(next_index(3, None, false), Some(0));
        assert_eq!(next_index(3, None, true), Some(2));
        assert_eq!(next_index(3, Some(2), false), Some(0));
        assert_eq!(next_index(3, Some(0), true), Some(2));
    }
}
