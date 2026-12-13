use super::*;
impl Desktop {
    pub(super) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let cmd = if cfg!(target_os = "macos") {
            k.modifiers.platform
        } else {
            k.modifiers.control
        };
        if self.search.read(cx).composing() {
            return;
        }
        if self.search.read(cx).focus.is_focused(w) && !cmd {
            if k.key == "enter" {
                let first = self.groups(cx).into_iter().flat_map(|g| g.chats).next();
                if let Some(item) = first {
                    self.select_session(item.target, cx)
                }
                cx.stop_propagation()
            } else if k.key == "escape" {
                self.clear_search(cx);
                self.refocus = true;
                cx.notify();
                cx.stop_propagation()
            }
            return;
        }
        if self.preferences.open {
            let fields = &self.preferences.fields;
            if fields.iter().any(|f| f.read(cx).composing()) {
                return;
            }
            match k.key.as_str() {
                "escape" => self.close_settings(cx),
                "s" if cmd => self.config_task(true, cx),
                "enter" if fields.iter().any(|f| f.read(cx).focus.is_focused(w)) => {
                    self.config_task(true, cx)
                }
                "tab" if self.preferences.initial.is_some() && !self.preferences.busy => {
                    let index = fields.iter().position(|f| f.read(cx).focus.is_focused(w));
                    let next = if k.modifiers.shift {
                        (index.unwrap_or(0) + 2) % 3
                    } else {
                        index.map_or(0, |i| (i + 1) % 3)
                    };
                    fields[next].read(cx).focus.clone().focus(w, cx);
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
        let c = &mut self.chats[i];
        if [
            &c.draft,
            &c.answer,
            &c.provider,
            &c.key,
            &c.endpoint,
            &c.model,
        ]
        .iter()
        .any(|f| f.read(cx).focus.is_focused(w) && f.read(cx).composing())
        {
            return;
        }
        if cmd {
            match k.key.as_str() {
                "n" => {
                    let root = c.root.clone();
                    self.open(root, None, cx)
                }
                "b" => {
                    self.sidebar_open = !self.sidebar_open;
                    self.refocus = !self.sidebar_open && self.search.read(cx).focus.is_focused(w);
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
                "up" => c.mode_cursor = Some((index + MODES.len() - 1) % MODES.len()),
                "down" => c.mode_cursor = Some((index + 1) % MODES.len()),
                "enter" => c.select_mode(MODES[index]),
                _ => return,
            }
            self.refocus = true;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match k.key.as_str() {
            "escape" if c.panel != Panel::Chat => {
                c.panel = Panel::Chat;
                self.refocus = true
            }
            "escape" => c.cancel(),
            "tab" if c.panel == Panel::Setup => {
                let fields = [&c.provider, &c.key, &c.endpoint];
                let current = fields
                    .iter()
                    .position(|f| f.read(cx).focus.is_focused(w))
                    .unwrap_or(0);
                fields[(current + if k.modifiers.shift { 2 } else { 1 }) % 3]
                    .read(cx)
                    .focus
                    .clone()
                    .focus(w, cx)
            }
            "enter" if !k.modifiers.shift => {
                c.send(cx);
                self.refocus = true
            }
            "pageup" | "pagedown" if matches!(c.panel, Panel::Chat | Panel::Files) => {
                let direction = if k.key == "pageup" { -1.0 } else { 1.0 };
                if c.panel == Panel::Chat && c.frame.pending.is_some() {
                    let handle = if k.modifiers.shift {
                        &c.options
                    } else {
                        &c.question
                    };
                    let mut offset = handle.offset();
                    offset.y = (offset.y - handle.bounds().size.height * direction)
                        .clamp(-handle.max_offset().y, px(0.));
                    handle.set_offset(offset);
                } else {
                    let list = if c.panel == Panel::Files {
                        &c.files.state
                    } else {
                        &c.list
                    };
                    list.scroll_by(w.viewport_size().height * 0.55 * direction)
                }
            }
            "up" | "down" if c.panel == Panel::Chat && c.frame.pending.is_some() => {
                let n = c.frame.pending.as_ref().unwrap().options.len();
                c.selected = Some(match (k.key.as_str(), c.selected) {
                    ("up", Some(j)) => (j + n - 1) % n,
                    ("up", None) => n - 1,
                    (_, Some(j)) => (j + 1) % n,
                    _ => 0,
                });
                c.options.scroll_to_item(c.selected.unwrap());
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify()
    }
}
