use super::*;
use oven_llm::ModelId;

const SPLIT_WIDTH: f32 = 560.;
const MENU_WIDTH: f32 = 664.;
const DETAIL_WIDTH: f32 = 232.;

impl Desktop {
    pub(super) fn split_model_menu(&self) -> bool {
        self.session_layout
            .composer_bounds
            .get()
            .is_some_and(|card| card.size.width >= px(SPLIT_WIDTH))
    }

    pub(super) fn model_menu_width(&self) -> Pixels {
        px(if self.split_model_menu() {
            MENU_WIDTH
        } else {
            PICKER_WIDTH
        })
    }

    pub(super) fn model_controls(&self, c: &Session, compact: bool, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let (full, icon, effort) = if let Some(model) = c.active_model() {
            (
                SharedString::from(model.to_owned()),
                c.current_provider().map_or(Icon::BrainCog, Icon::provider),
                self.effort_trigger(c, compact, cx),
            )
        } else {
            (self.t(Key::Models).into(), Icon::BrainCog, None)
        };
        let open = c.model_menu;
        let session = self.active.unwrap();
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
            .child(icon.draw(15.).mr(px(2.)).text_color(rgb(t.muted)))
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

    fn model_search(&self, c: &Session, back: bool, custom: bool, cx: &Context<Self>) -> Div {
        let t = self.theme;
        bar()
            .px_2()
            .h(px(38.))
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgb(t.line))
            .when_else(
                back,
                |b| {
                    b.child(
                        t.icon_button(
                            "model-list-back",
                            self.t(Key::BackToModels),
                            Icon::Back.draw(16.),
                        )
                        .debug_selector(|| "model-list-back".into())
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(c) = s.active_session_mut() {
                                c.model_detail = None;
                                s.refocus = true;
                                cx.notify();
                            }
                        })),
                    )
                },
                |b| b.child(Icon::Search.draw(16.).text_color(rgb(t.muted))),
            )
            .child(div().flex_1().min_w_0().child(c.model.clone()))
            .when(custom, |b| {
                b.child(self.action(
                    "use-model-id",
                    self.t(Key::Switch),
                    true,
                    cx,
                    |session, cx| {
                        let picker = session.model_picker(&session.model.read(cx).text);
                        if session.model_menu && picker.groups.is_empty() && picker.valid_id() {
                            session.select_model(picker.query.to_owned());
                        }
                    },
                ))
            })
    }

    fn provider_shortcut(&self, c: &Session, cx: &Context<Self>) -> Stateful<Div> {
        let active = self.active;
        let manage =
            c.current_provider().is_some() || !c.frame.levels.configured_providers.is_empty();
        let (id, icon, key) = if manage {
            ("model-manage", Icon::BrainCog, Key::ManageProviders)
        } else {
            ("model-add", Icon::Plus, Key::AddProvider)
        };
        self.theme
            .nav(id, icon, self.t(key))
            .debug_selector(move || id.into())
            .flex_1()
            .gap_2()
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.active != active {
                    return;
                }
                if manage {
                    s.show_settings(cx);
                    s.show_section(Section::Models, cx);
                } else {
                    s.open_panel(Panel::Providers, cx);
                }
            }))
    }

    pub(super) fn model_menu(&self, w: &Window, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let split = self.split_model_menu();
        let list = column().min_w_0().h_full().flex_1().gap_1();
        let content = div().flex().flex_row().size_full();
        let content = if !split
            && c.model_detail.is_some()
            && let Some(model) = c.preview_model(cx)
        {
            content.child(
                list.child(self.model_search(c, true, false, cx))
                    .child(self.model_preview(c, model, cx)),
            )
        } else {
            let picker = c.model_picker(&c.model.read(cx).text);
            let custom = picker.groups.is_empty() && picker.valid_id();
            let preview = if split {
                picker.preview(c.model_cursor.as_deref())
            } else {
                None
            };
            let list = list.child(self.model_search(c, false, custom, cx));
            let rows = self.model_list("model-menu-choices", c, picker, cx);
            let list = list.child(rows).child(
                bar()
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .pt_1()
                    .child(self.provider_shortcut(c, cx)),
            );
            content.child(list).when_some(preview, |row, model| {
                row.child(
                    column()
                        .h_full()
                        .w(px(DETAIL_WIDTH))
                        .pl_1()
                        .ml_1()
                        .border_l_1()
                        .border_color(rgb(t.line))
                        .child(self.model_preview(c, model, cx)),
                )
            })
        };
        t.menu_surface(content)
            .debug_selector(|| "model-menu".into())
            .h(self.picker_height(w))
            .capture_key_down(cx.listener(|s, event: &KeyDownEvent, _, cx| {
                let k = &event.keystroke;
                if matches!(k.key.as_str(), "left" | "right")
                    && k.modifiers == Default::default()
                    && s.active_session()
                        .is_some_and(|c| !c.model.read(cx).composing())
                    && s.model_preview_key(k, cx)
                {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
    }
}
