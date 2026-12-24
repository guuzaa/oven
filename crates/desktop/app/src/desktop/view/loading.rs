use super::*;

fn pulse(element: Div, cx: &App) -> AnyElement {
    if cx.reduce_motion() {
        return element.into_any_element();
    }
    element
        .with_animation(
            "loading-pulse",
            Animation::new(Duration::from_millis(1400))
                .repeat_synced()
                .with_max_fps(24.),
            |el, phase| el.opacity(0.78 - 0.22 * (std::f32::consts::TAU * phase).cos()),
        )
        .into_any_element()
}

impl Desktop {
    pub(super) fn startup_surface(&self, cx: &App) -> Div {
        let t = self.theme;
        let page = div().size_full().relative();
        #[cfg(target_os = "macos")]
        let page = page.when_some(self.glass.as_ref(), |page, glass| {
            page.child(div().absolute().inset_0().child(glass.clone()))
                .child(div().absolute().inset_0().bg(t.glass_tint()))
        });
        page.child(
            column()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, ui::drag_titlebar)
                .items_center()
                .justify_center()
                .child(pulse(
                    div().debug_selector(|| "startup-logo".into()).child(
                        div()
                            .id("oven-logo")
                            .aria_label("Oven")
                            .child(Icon::Oven.draw(64.).text_color(rgb(t.ink))),
                    ),
                    cx,
                )),
        )
    }

    pub(super) fn loading_session(&self, w: &Window, cx: &App) -> Div {
        let t = self.theme;
        let line = |width| {
            div()
                .w(relative(width))
                .h(px(12.))
                .rounded_full()
                .bg(rgb(t.selected))
        };
        let body = column()
            .w_full()
            .max_w(px(ui::CONTENT))
            .gap_3()
            .child(
                bar().justify_end().child(
                    div()
                        .w(relative(0.48))
                        .h(px(42.))
                        .rounded(px(20.))
                        .bg(rgb(t.bubble)),
                ),
            )
            .child(div().h(px(12.)))
            .child(line(0.87))
            .child(line(0.94))
            .child(line(0.56));
        let header = self
            .panel_header(w)
            .on_mouse_down(MouseButton::Left, ui::drag_titlebar)
            .child(
                div()
                    .ml_2()
                    .w(px(128.))
                    .h(px(12.))
                    .rounded_full()
                    .id("loading-title")
                    .aria_label(self.t(Key::LoadingSession))
                    .debug_selector(|| "loading-title".into())
                    .bg(rgb(t.selected)),
            );
        let skeleton = column()
            .w_full()
            .child(header)
            .child(column().p_6().items_center().child(body));
        column()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(t.page))
            .debug_selector(|| "session-skeleton".into())
            .child(pulse(skeleton, cx))
    }
}
