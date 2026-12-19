use super::*;
use oven_app::ModelChoice;
use oven_llm::{EffortSupport, ModelId, ReasoningEffort};

fn effort_options(support: &EffortSupport) -> impl Iterator<Item = (ReasoningEffort, Key)> + '_ {
    use ReasoningEffort::*;
    let toggle = *support == EffortSupport::Toggle;
    let levels = match support {
        EffortSupport::Unknown => &[Off, Low, Medium, High, Max][..],
        EffortSupport::Toggle => &[Off, Low][..],
        _ => support.levels(),
    };
    levels.iter().copied().filter_map(move |level| {
        let key = match level {
            Off => Key::EffortOff,
            Minimal => Key::EffortMinimal,
            Low if toggle => Key::EffortOn,
            Low => Key::EffortLow,
            Medium => Key::EffortMedium,
            High => Key::EffortHigh,
            XHigh => Key::EffortExtra,
            Max => Key::EffortMax,
            Budget(_) => return None,
        };
        Some((level, key))
    })
}

impl Desktop {
    pub(super) fn model_trigger(&self, c: &Chat, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let open = c.model_menu;
        let session = self.active.unwrap();
        let name = &c.frame.levels.model;
        let label = if name.is_empty() {
            self.t(Key::Models).to_owned()
        } else {
            name.clone()
        };
        t.control("model")
            .debug_selector(|| "model".into())
            .aria_label(label.clone())
            .when_some(c.frame.levels.provider.name.as_deref(), |b, provider| {
                b.child(Icon::provider(provider).draw(15.).text_color(rgb(t.muted)))
            })
            .child(div().min_w_0().truncate().child(label))
            .aria_expanded(open)
            .flex_shrink(1.)
            .min_w_0()
            .max_w(px(260.))
            .px_2()
            .text_color(rgb(t.muted))
            .when(open, |b| b.bg(rgb(t.selected)))
            .child(if open { Icon::Up } else { Icon::Down }.draw(13.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if s.active == Some(session) && !open {
                        s.chats.get_mut(&session).unwrap().open_model_menu(cx);
                        s.refocus = true;
                        cx.notify();
                    }
                }),
            )
    }

    pub(super) fn menu_row(&self, m: &ModelChoice, row: Stateful<Div>, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let id = self.active.unwrap();
        let model = m.id.clone();
        bar().gap_1().child(row.flex_1().min_w_0()).when(
            effort_options(&m.effort_support).next().is_some(),
            |b| {
                b.child(
                    t.icon_button(
                        format!("effort-{}", m.id),
                        self.t(Key::Effort),
                        Icon::Forward.draw(14.).text_color(rgb(t.muted)),
                    )
                    .w(px(30.))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.active == Some(id) {
                            s.chats.get_mut(&id).unwrap().model_cursor = Some(model.clone());
                            cx.notify();
                        }
                    })),
                )
            },
        )
    }

    fn effort_menu(
        &self,
        c: &Chat,
        m: &ModelChoice,
        active: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let mut options = effort_options(&m.effort_support).peekable();
        options.peek()?;
        let t = self.theme;
        let levels = &c.frame.levels;
        let current = levels.reasoning_effort;
        let mut rows = column()
            .id("effort-list")
            .flex_1()
            .overflow_y_scroll()
            .gap_1();
        for (level, label) in options {
            let word = level.keyword()?;
            let arg = format!("{} {word}", m.id);
            let checked = active
                && current.is_some_and(|value| {
                    if m.effort_support == EffortSupport::Toggle {
                        value.is_off() == level.is_off()
                    } else {
                        value == level
                    }
                });
            rows = rows.child(
                self.action(word, self.t(label), false, cx, move |chat, _| {
                    chat.select_model(arg.clone())
                })
                .justify_start()
                .aria_selected(checked)
                .when(checked, |b| {
                    b.child(div().flex_1()).child(Icon::Check.draw(15.))
                }),
            );
        }
        Some(
            column()
                .h_full()
                .w(px(152.))
                .flex_shrink_0()
                .p_2()
                .gap_1()
                .border_l_1()
                .border_color(rgb(t.line))
                .child(
                    div()
                        .id("effort-heading")
                        .px_2()
                        .font_weight(FontWeight::MEDIUM)
                        .when(m.effort_support == EffortSupport::Unknown, |title| {
                            title.tooltip(ui::hint(t, self.t(Key::GenericEffortHint)))
                        })
                        .child(self.t(if m.effort_support == EffortSupport::Unknown {
                            Key::GenericEffort
                        } else {
                            Key::Effort
                        })),
                )
                .child(
                    t.muted(ModelId::from(m.id.as_str()).wire_id().to_owned())
                        .px_2()
                        .truncate(),
                )
                .child(rows),
        )
    }

    pub(super) fn model_menu(&self, w: &Window, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let session = self.active.unwrap();
        let picker = c.model_picker(&c.model.read(cx).text);
        let target = c.model_cursor.as_deref().unwrap_or(picker.active);
        let mut choices = picker
            .groups
            .iter()
            .flat_map(|(_, choices)| choices.iter().copied());
        let model = choices
            .clone()
            .find(|m| m.id == target)
            .or_else(|| choices.next());
        let effort = model.and_then(|m| self.effort_menu(c, m, m.id == picker.active, cx));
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
                b.child(
                    self.action("use-model-id", self.t(Key::Switch), true, cx, |chat, cx| {
                        chat.select_model(chat.model.read(cx).text.trim().to_owned())
                    }),
                )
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
        let menu = bar()
            .debug_selector(|| "model-menu".into())
            .gap_0()
            .h((w.viewport_size().height * 0.42).min(px(368.)))
            .rounded(px(ui::PANEL_RADIUS))
            .bg(rgb(t.page))
            .border_1()
            .border_color(rgb(t.line))
            .shadow_lg()
            .occlude()
            .child(list)
            .children(effort)
            .on_mouse_down_out(cx.listener(move |s, _, _, cx| {
                if s.active == Some(session) {
                    s.chats.get_mut(&session).unwrap().close_pickers();
                    s.refocus = true;
                    cx.notify();
                }
            }));
        div()
            .absolute()
            .bottom(relative(1.))
            .mb_2()
            .left_0()
            .w_full()
            .max_w(px(552.))
            .child(menu)
    }
}

#[cfg(test)]
mod tests {
    use super::{EffortSupport, ReasoningEffort, effort_options};
    use ReasoningEffort::*;

    #[test]
    fn unknown_models_offer_generic_efforts_in_order() {
        let words = effort_options(&EffortSupport::Unknown)
            .map(|(level, _)| level.keyword().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(words, ["none", "low", "medium", "high", "max"]);
    }

    #[test]
    fn known_models_only_offer_supported_model_arguments() {
        let words = |support: EffortSupport| {
            effort_options(&support)
                .map(|(level, _)| level.keyword().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(words(EffortSupport::Toggle), ["none", "low"]);
        assert_eq!(
            words(EffortSupport::Levels(
                vec![Medium, XHigh, Budget(200)].into()
            )),
            ["medium", "xhigh"]
        );
        for support in [EffortSupport::Fixed, EffortSupport::Unsupported] {
            assert!(words(support).is_empty());
        }
    }
}
