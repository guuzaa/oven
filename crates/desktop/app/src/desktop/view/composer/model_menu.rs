use super::*;
use oven_llm::ModelId;

impl Desktop {
    pub(super) fn model_controls(&self, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let effort = self.effort_trigger(c, cx);
        let open = c.model_menu;
        let session = self.active.unwrap();
        let name = &c.frame.levels.model;
        let full: SharedString = if name.is_empty() {
            self.t(Key::Models).into()
        } else {
            name.clone().into()
        };
        let label = ModelId::from(full.as_str()).wire_id().to_owned();
        let button = bar()
            .id("model")
            .h(px(ACTION_SIZE))
            .rounded_l_full()
            .when(effort.is_none(), |b| b.rounded_r_full())
            .text_size(px(ui::LABEL))
            .debug_selector(|| "model".into())
            .aria_label(full.clone())
            .when(!open && label != full.as_str(), |b| {
                b.tooltip(ui::hint(t, full))
            })
            .when_some(c.frame.levels.provider.name.as_deref(), |b, provider| {
                b.child(Icon::provider(provider).draw(15.).text_color(rgb(t.muted)))
            })
            .child(div().min_w_0().truncate().child(t.marquee(label)))
            .aria_expanded(open)
            .flex_shrink(1.)
            .min_w_0()
            .max_w(px(260.))
            .pl_3()
            .pr_2()
            .gap_1()
            .text_color(rgb(t.muted))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if s.active == Some(session) && !open {
                        s.sessions.get_mut(&session).unwrap().open_model_menu(cx);
                        s.refocus = true;
                        cx.notify();
                    }
                }),
            );
        self.picker_pill(MODEL_CONTROLS)
            .debug_selector(|| MODEL_CONTROLS.into())
            .flex_shrink(1.)
            .min_w_0()
            .child(HoverMenu {
                button,
                open,
                theme: t,
                hover_group: Some(MODEL_CONTROLS),
            })
            .when_some(effort, |bar, effort| {
                bar.child(
                    div()
                        .flex_shrink_0()
                        .w(px(1.))
                        .h(px(14.))
                        .group_hover(MODEL_CONTROLS, move |line| {
                            line.bg(rgb(t.muted).opacity(0.25))
                        }),
                )
                .child(effort)
            })
    }

    pub(super) fn model_menu(&self, w: &Window, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let picker = c.model_picker(&c.model.read(cx).text);
        let custom = picker.groups.is_empty() && picker.valid_id();
        let rows = self.model_list("model-menu-choices", c, picker, cx);
        let search = bar()
            .px_2()
            .h(px(38.))
            .border_b_1()
            .border_color(rgb(t.focus))
            .child(Icon::Search.draw(16.).text_color(rgb(t.muted)))
            .child(div().flex_1().min_w_0().child(c.model.clone()))
            .when(custom, |b| {
                b.child(self.action(
                    "use-model-id",
                    self.t(Key::Switch),
                    true,
                    cx,
                    |session, cx| {
                        session.select_model(session.model.read(cx).text.trim().to_owned())
                    },
                ))
            });
        let list = column()
            .flex_1()
            .h_full()
            .p_2()
            .gap_1()
            .child(search)
            .child(rows)
            .child(
                bar().border_t_1().border_color(rgb(t.line)).pt_1().child(
                    self.panel_button("model-add", self.t(Key::Configure), Panel::Providers, cx)
                        .flex_row_reverse()
                        .child(Icon::Plus.draw(15.)),
                ),
            );
        bar()
            .debug_selector(|| "model-menu".into())
            .gap_0()
            .h(self.picker_height(w))
            .rounded(px(ui::PANEL_RADIUS))
            .bg(rgb(t.page))
            .border_1()
            .border_color(rgb(t.line))
            .shadow_sm()
            .occlude()
            .child(list)
    }
}
