use super::*;
impl Desktop {
    pub(super) fn setup(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut choices = bar();
        for name in ["deepseek", "openai", "anthropic"] {
            let selected = c.setup.provider.read(cx).text == name;
            choices = choices.child(
                self.action(name, name, false, cx, move |c, cx| c.setup.preset(name, cx))
                    .bg(rgb(t.faint))
                    .when(selected, |b| {
                        b.text_color(rgb(t.accent))
                            .bg(rgb(t.bubble))
                            .child(Icon::Check.draw(14.).text_color(rgb(t.ink)))
                    }),
            );
        }
        let form = column()
            .w(px(416.))
            .gap_2()
            .child(heading(self.t(Key::Setup)))
            .child(t.muted(self.t(Key::SetupHint)).mb_2())
            .child(t.muted(self.t(Key::ProviderName)))
            .child(choices)
            .child(t.field(&c.setup.provider, w, cx))
            .child(t.muted(self.t(Key::ApiCredential)).mt_1())
            .child(t.field(&c.setup.key, w, cx))
            .child(t.muted(self.t(Key::Endpoint)).mt_1())
            .child(t.field(&c.setup.endpoint, w, cx))
            .child(
                bar()
                    .mt_2()
                    .when(c.setup.configuring, |b| {
                        b.child(t.muted(self.t(Key::Connecting)))
                    })
                    .when(!c.frame.levels.phase.is_idle(), |b| {
                        b.child(t.muted(self.t(Key::WaitForTurn)))
                    })
                    .when(
                        !c.setup.configuring && c.frame.levels.phase.is_idle(),
                        |b| {
                            b.child(self.action(
                                "save",
                                self.t(if c.error().is_some() {
                                    Key::Retry
                                } else {
                                    Key::Save
                                }),
                                true,
                                cx,
                                Chat::send,
                            ))
                        },
                    )
                    .child(self.panel_button("model-list", self.t(Key::Models), Panel::Models, cx)),
            );
        column().flex_1().child(
            div()
                .id("setup-scroll")
                .size_full()
                .overflow_y_scroll()
                .child(column().items_center().py_5().child(form)),
        )
    }

    pub(super) fn models(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let query = c.model.read(cx).text.trim().to_lowercase();
        let mut rows = column().id("choices").flex_1().overflow_y_scroll().gap_1();
        let mut matched = false;
        for (i, m) in c.frame.levels.models.iter().enumerate() {
            if !m.id.to_lowercase().contains(&query) && !m.provider.to_lowercase().contains(&query)
            {
                continue;
            }
            matched = true;
            let model = m.id.clone();
            rows = rows.child(
                self.action(("model", i), model.clone(), false, cx, move |c, _| {
                    c.select_model(model.clone());
                })
                .justify_start()
                .h(px(40.))
                .child(div().flex_1())
                .child(
                    t.muted(m.provider.clone())
                        .max_w(px(140.))
                        .truncate()
                        .flex_shrink_0(),
                )
                .when(m.id == c.frame.levels.model, |b| {
                    b.bg(rgb(t.bubble))
                        .text_color(rgb(t.accent))
                        .child(Icon::Check.draw(16.).text_color(rgb(t.ink)))
                }),
            );
        }
        column()
            .flex_1()
            .gap_3()
            .p_6()
            .child(heading(self.t(Key::Models)))
            .child(t.muted(format!(
                "{}   {}",
                self.t(Key::ActiveModel),
                c.frame.levels.model
            )))
            .child(
                bar()
                    .child(div().flex_1().min_w_0().child(t.field(&c.model, w, cx)))
                    .child(self.action("switch", self.t(Key::Switch), true, cx, Chat::send)),
            )
            .child(rows.when(!matched, |list| {
                list.child(
                    column()
                        .items_center()
                        .py_6()
                        .gap_2()
                        .text_color(rgb(t.muted))
                        .child(Icon::Search.draw(24.))
                        .child(div().text_center().child(self.t(
                            if c.frame.levels.models.is_empty() {
                                Key::NoModels
                            } else {
                                Key::NoModelMatch
                            },
                        ))),
                )
            }))
            .child(self.panel_button("setup", self.t(Key::Configure), Panel::Setup, cx))
    }
}
