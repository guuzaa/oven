use super::*;

#[cfg(any(target_os = "macos", windows))]
fn spectrum(phase: f32) -> Background {
    linear_gradient(
        phase * 360.,
        linear_color_stop(rgb(0x30dbea), 0.),
        linear_color_stop(rgb(0x9460ff), 1.),
    )
}

#[cfg(any(target_os = "macos", windows))]
fn glow(phase: f32) -> Div {
    let wave = (phase * std::f32::consts::TAU).sin();
    let shadow = |offset: f32, color: u32| BoxShadow {
        inset: false,
        color: rgb(color).opacity(0.43 + 0.11 * wave).into(),
        offset: point(px(offset), px(0.)),
        blur_radius: px(13.),
        spread_radius: px(1.),
    };
    div()
        .absolute()
        .inset_0()
        .rounded(px(6.))
        .bg(spectrum(phase))
        .shadow(vec![shadow(-2., 0x38ccff), shadow(2., 0x8854ff)])
}

impl Desktop {
    #[cfg(any(target_os = "macos", windows))]
    pub(super) fn browser_capsule(&self, c: &Session, cx: &Context<Self>) -> Div {
        let b = &c.dock.browser;
        let state = self.t(if b.running.is_some() {
            Key::BrowserActive
        } else {
            Key::BrowserGranted
        });
        let stop = self.t(Key::BrowserInterrupt);
        let label = format!("{state} · Esc {stop}");
        let pill = self
            .theme
            .control("browser-stop")
            .debug_selector(|| "browser-stop".into())
            .aria_label(label.clone())
            .tooltip(ui::hint(self.theme, label))
            .flex_shrink(1.)
            .min_w_0()
            .h(px(32.))
            .rounded_full()
            .p(px(1.))
            .bg(spectrum(0.24))
            .shadow(vec![BoxShadow {
                inset: false,
                color: rgba(0x6749f448).into(),
                offset: point(px(0.), px(3.)),
                blur_radius: px(11.),
                spread_radius: px(0.),
            }])
            .child(
                bar()
                    .min_w_0()
                    .flex_shrink(1.)
                    .h_full()
                    .px_2()
                    .rounded_full()
                    .gap(px(6.))
                    .bg(rgb(0x19192c))
                    .text_size(px(12.))
                    .text_color(rgb(0xf7f7ff))
                    .child(Icon::Agent.draw(15.).text_color(rgb(0x83ecff)))
                    .child(
                        div()
                            .flex_shrink(1.)
                            .min_w_0()
                            .truncate()
                            .child(self.theme.marquee(state)),
                    )
                    .child(div().h(px(14.)).w(px(1.)).bg(rgba(0xffffff38)))
                    .child(
                        div()
                            .px_1()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgba(0xffffff40))
                            .bg(rgba(0xffffff14))
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .child("Esc"),
                    )
                    .child(stop),
            )
            .on_click(cx.listener(|s, _, _, cx| {
                s.interrupt_browser(cx);
            }));
        bar().flex_1().min_w_0().justify_center().child(pill)
    }

    #[cfg(any(target_os = "macos", windows))]
    fn web_tabs(&self, c: &Session, cx: &Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let b = &c.dock.browser;
        bar()
            .id("browser-tabs")
            .debug_selector(|| "browser-tabs".into())
            .overflow_x_scroll()
            .px_2()
            .pt_1()
            .gap_1()
            .children(b.numbers().into_iter().map(|number| {
                let active = b.number == number;
                let title = b
                    .tab_label(number)
                    .unwrap_or_else(|| format!("{} {number}", self.t(Key::BrowserBlank)));
                bar()
                    .gap_0()
                    .rounded(px(7.))
                    .min_w_0()
                    .flex_shrink(1.)
                    .when(active, |tab| tab.bg(rgb(t.faint)).min_w(px(94.)))
                    .when(!active, |tab| tab.min_w(px(45.)))
                    .child(
                        t.control(("browser-tab", number as usize))
                            .debug_selector(move || format!("browser-tab-{number}"))
                            .aria_selected(active)
                            .aria_label(title.clone())
                            .h(px(26.))
                            .px_2()
                            .min_w_0()
                            .flex_shrink(1.)
                            .max_w(px(152.))
                            .text_size(px(12.))
                            .text_color(rgb(if active { t.ink } else { t.muted }))
                            .child(div().min_w_0().truncate().child(t.marquee(title)))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                let b = &mut s.active_session_mut().unwrap().dock.browser;
                                b.revoke();
                                let _ = b.switch(number);
                                b.address.read(cx).focus.clone().focus(w, cx);
                                cx.notify();
                            })),
                    )
                    .when(active, |tab| {
                        tab.child(
                            t.icon_button(
                                "browser-close",
                                self.t(Key::CloseTab),
                                Icon::Close.draw(12.),
                            )
                            .size(px(20.))
                            .mr_1()
                            .debug_selector(|| "browser-close".into())
                            .on_click(cx.listener(
                                move |s, _, _, cx| {
                                    let b = &mut s.active_session_mut().unwrap().dock.browser;
                                    b.revoke();
                                    let _ = b.close(number, cx);
                                    cx.notify();
                                },
                            )),
                        )
                    })
            }))
    }

    fn browser_toolbar(&self, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let b = &c.dock.browser;
        let go = if cfg!(target_os = "linux") {
            Key::ExternalBrowser
        } else {
            Key::WebGo
        };
        let row = bar()
            .debug_selector(|| "browser-toolbar".into())
            .gap(px(3.))
            .px_2()
            .py(px(7.))
            .child(
                bar()
                    .flex_1()
                    .min_w_0()
                    .pl(px(10.))
                    .pr(px(3.))
                    .gap_1()
                    .h(px(32.))
                    .rounded(px(10.))
                    .bg(rgb(t.faint))
                    .child(
                        column()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .child(b.address.clone()),
                    )
                    .child(
                        t.icon_button(
                            "browser-go",
                            self.t(go),
                            Icon::Navigate.draw(16.).text_color(rgb(t.ink)),
                        )
                        .size(px(25.))
                        .rounded_full()
                        .debug_selector(|| "browser-go".into())
                        .on_click(cx.listener(|s, _, w, cx| s.navigate_browser(false, w, cx))),
                    ),
            );
        #[cfg(any(target_os = "macos", windows))]
        let row = row
            .when(b.numbers().len() < 8, |row| {
                row.child(
                    t.icon_button("browser-new", self.t(Key::BrowserNew), Icon::Plus.draw(16.))
                        .size(px(27.))
                        .debug_selector(|| "browser-new".into())
                        .on_click(cx.listener(|s, _, w, cx| {
                            let b = &mut s.active_session_mut().unwrap().dock.browser;
                            b.revoke();
                            let _ = b.new_tab(cx);
                            b.address.read(cx).focus.clone().focus(w, cx);
                            cx.notify();
                        })),
                )
            })
            .child(
                t.icon_button(
                    "open-external",
                    self.t(Key::ExternalBrowser),
                    Icon::External.draw(16.),
                )
                .size(px(27.))
                .debug_selector(|| "open-external".into())
                .on_click(cx.listener(|s, _, w, cx| s.navigate_browser(true, w, cx))),
            )
            .when(
                cx.global::<runtime::preferences::General>().browser_use,
                |row| {
                    let (label, icon) = if b.paused {
                        (Key::BrowserResume, Icon::Play)
                    } else {
                        (Key::BrowserPause, Icon::Pause)
                    };
                    row.child(div().h(px(16.)).w(px(1.)).mx_1().bg(rgb(t.line)))
                        .child(
                            t.icon_button(
                                "browser-pause",
                                self.t(label),
                                icon.draw(18.).text_color(rgb(if b.paused {
                                    t.good
                                } else {
                                    t.ink
                                })),
                            )
                            .size(px(27.))
                            .debug_selector(|| "browser-pause".into())
                            .on_click(cx.listener(|s, _, _, cx| {
                                let b = &mut s.active_session_mut().unwrap().dock.browser;
                                if b.paused {
                                    b.paused = false;
                                } else {
                                    b.pause();
                                }
                                cx.notify();
                            })),
                        )
                },
            );
        row
    }

    pub(super) fn browser(&self, c: &Session, preview: bool, cx: &Context<Self>) -> Div {
        let b = &c.dock.browser;
        let body = column().flex_1().min_h_0();
        #[cfg(any(target_os = "macos", windows))]
        let body = body.when(b.numbers().len() > 1, |body| {
            body.child(self.web_tabs(c, cx))
        });
        body.child(self.browser_toolbar(c, cx))
            .when_some(b.error.as_ref(), |el, msg| {
                el.child(
                    self.theme
                        .muted(msg.render(self.lang))
                        .px_3()
                        .text_color(rgb(self.theme.bad)),
                )
            })
            .when(preview, |el| {
                // Reserve a fixed rim. GPUI cannot paint above the native child
                // view, and changing its size would move the agent's targets.
                let viewport = column()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .debug_selector(|| "browser-viewport".into())
                    .when(!c.dock.maximized, |v| v.ml(px(RESIZE_INSET)));
                #[cfg(any(target_os = "macos", windows))]
                let viewport = viewport.p(px(3.)).when(b.controlling(), |v| {
                    let halo = div()
                        .absolute()
                        .inset_0()
                        .debug_selector(|| "browser-glow".into());
                    if cx.reduce_motion() || b.running.is_none() {
                        v.child(halo.opacity(0.68).child(glow(0.24)))
                    } else {
                        v.child(
                            halo.with_animation(
                                "browser-spectrum",
                                Animation::new(Duration::from_millis(3200))
                                    .repeat_synced()
                                    .with_max_fps(24.),
                                |el, phase| el.child(glow(phase)),
                            ),
                        )
                    }
                });
                el.child(
                    viewport.child(
                        column()
                            .flex_1()
                            .bg(rgb(self.theme.page))
                            .children(b.preview()),
                    ),
                )
            })
    }
}
