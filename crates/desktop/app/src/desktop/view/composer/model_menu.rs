use super::*;
use oven_llm::ModelId;

impl Desktop {
    pub(super) fn model_controls(&self, c: &Session, compact: bool, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let effort = self.effort_trigger(c, compact, cx);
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
            .rounded_full()
            .text_size(px(ui::LABEL))
            .debug_selector(|| "model".into())
            .aria_label(full.clone())
            .when(!open && label != full.as_str(), |b| {
                b.tooltip(ui::hint(t, full))
            })
            .when_some(c.frame.levels.provider.name.as_deref(), |b, provider| {
                b.child(
                    Icon::provider(provider)
                        .draw(15.)
                        .mr(px(2.))
                        .text_color(rgb(t.muted)),
                )
            })
            .child(
                div()
                    .debug_selector(|| "model-label".into())
                    .min_w_0()
                    .truncate()
                    .child(t.marquee(label)),
            )
            // Reuse the arrow's reserved space for the separator. Neither hit
            // target moves when hover replaces the dot with the chevron.
            .relative()
            .when(effort.is_some() && !open, |b| {
                b.child(
                    bar()
                        .absolute()
                        .right_0()
                        .top_0()
                        .h_full()
                        .w(px(ui::LABEL))
                        .justify_center()
                        .text_color(rgb(t.muted))
                        .group_hover(MODEL_CONTROLS, |dot| dot.invisible())
                        .debug_selector(|| "model-effort-separator".into())
                        .child("·"),
                )
            })
            .aria_expanded(open)
            .flex_shrink(1.)
            .min_w_0()
            .max_w(px(260.))
            .pl_3()
            .when(effort.is_none(), |b| b.pr_2())
            .gap(px(2.))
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
            .when_some(effort, |bar, effort| bar.gap(px(1.)).child(effort))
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
            .border_color(rgb(t.line))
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
        t.menu_surface(column())
            .debug_selector(|| "model-menu".into())
            .h(self.picker_height(w))
            .gap_1()
            .child(search)
            .child(rows)
            .child(
                bar().border_t_1().border_color(rgb(t.line)).pt_1().child(
                    self.panel_button("model-add", self.t(Key::Configure), Panel::Providers, cx)
                        .flex_row_reverse()
                        .px_2()
                        .child(Icon::Plus.draw(16.)),
                ),
            )
    }
}
