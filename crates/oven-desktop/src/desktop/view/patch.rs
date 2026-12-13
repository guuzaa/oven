use super::*;

pub(in crate::desktop) struct Patch {
    pub list: ListState,
    pub reading: Reading,
    request: std::rc::Rc<()>,
    result: Option<anyhow::Result<Vec<String>>>,
}
impl Default for Patch {
    fn default() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            reading: Default::default(),
            request: Default::default(),
            result: None,
        }
    }
}

impl Patch {
    pub(in crate::desktop) fn loaded(&mut self, result: anyhow::Result<Vec<String>>) {
        if let Ok(chunks) = &result {
            self.list.reset(chunks.len());
        }
        self.result = Some(result);
    }
}

impl Desktop {
    pub(super) fn patch_button(&self, label: &'static str, cx: &Context<Self>) -> Stateful<Div> {
        let id = self.active.unwrap();
        self.theme
            .button("git-diff", label, false)
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.active != Some(id) {
                    return;
                }
                let c = s.chats.get_mut(&id).unwrap();
                c.switch_panel(Panel::Patch);
                c.patch = Patch::default();
                let request = c.patch.request.clone();
                let root = c.root.clone();
                s.refocus = true;
                cx.notify();
                let job = s
                    .workers
                    .rt
                    .spawn(async move { runtime::patch::load(&root).await });
                cx.spawn(async move |view, cx| {
                    let result = job.await.map_err(anyhow::Error::from).and_then(|r| r);
                    let _ = view.update(cx, |s, cx| {
                        let Some(c) = s
                            .chats
                            .get_mut(&id)
                            .filter(|c| std::rc::Rc::ptr_eq(&c.patch.request, &request))
                        else {
                            return;
                        };
                        c.patch.loaded(result);
                        cx.notify()
                    });
                })
                .detach();
            }))
    }

    pub(super) fn patch_panel(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let style = TranscriptContext {
            chat: self.active.unwrap(),
            panel: Panel::Patch,
            lang: self.lang,
            theme: t,
        };
        let mut head = bar()
            .child(self.panel_button("session-diff", self.t(Key::Changes), Panel::Files, cx))
            .child(div().flex_1());
        if c.patch.result.is_some() {
            head = head.child(self.patch_button(self.t(Key::Reload), cx));
        }
        if let Some(Ok(chunks)) = &c.patch.result
            && !chunks.is_empty()
        {
            head = head.child(
                self.action("copy-patch", self.t(Key::Copy), false, cx, |c, cx| {
                    if let Some(Ok(chunks)) = &c.patch.result {
                        cx.write_to_clipboard(ClipboardItem::new_string(chunks.concat()));
                    }
                }),
            );
        }
        let panel = column()
            .flex_1()
            .px_5()
            .py_3()
            .gap_2()
            .child(head)
            .child(t.muted(self.t(Key::GitScope)));
        match &c.patch.result {
            None => panel.child(t.muted(self.t(Key::GitLoading))),
            Some(Err(error)) => panel.child(
                div()
                    .id("patch-error")
                    .overflow_y_scroll()
                    .text_color(rgb(t.bad))
                    .child(error.to_string()),
            ),
            Some(Ok(chunks)) if chunks.is_empty() => panel.child(t.muted(self.t(Key::NoChanges))),
            Some(Ok(_)) => {
                let view = cx.weak_entity();
                panel.child(
                    list(c.patch.list.clone(), move |i, _, cx| {
                        if let Some(entity) = view.upgrade()
                            && let Some(chat) = entity.read(cx).chats.get(&style.chat)
                            && let Some(Ok(chunks)) = &chat.patch.result
                            && let Some(chunk) = chunks.get(i)
                        {
                            let text = chunk.strip_suffix('\n').unwrap_or(chunk);
                            return chat.patch.reading.text(
                                (i, 0),
                                text.to_owned(),
                                transcript::diff(text, t),
                                (style, true),
                                div().w_full(),
                                view.clone(),
                            );
                        }
                        div().into_any_element()
                    })
                    .flex_1()
                    .w_full(),
                )
            }
        }
    }
}
