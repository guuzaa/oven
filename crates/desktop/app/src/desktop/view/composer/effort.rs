use super::*;
use oven_llm::{EffortSupport, ReasoningEffort};

const MENU_WIDTH: f32 = 164.;

pub(in crate::desktop::view) fn label(level: ReasoningEffort, lang: Locale) -> String {
    use ReasoningEffort::{Budget, Default, High, Low, Max, Medium, Minimal, Off, On, XHigh};
    lang.get(match level {
        Default => Key::EffortDefault,
        On => Key::EffortOn,
        Off => Key::EffortOff,
        Minimal => Key::EffortMinimal,
        Low => Key::EffortLow,
        Medium => Key::EffortMedium,
        High => Key::EffortHigh,
        XHigh => Key::EffortExtra,
        Max => Key::EffortMax,
        Budget(tokens) => return tokens.to_string(),
    })
    .to_owned()
}

pub(super) fn options(
    support: &EffortSupport,
    current: Option<ReasoningEffort>,
) -> impl Iterator<Item = ReasoningEffort> + '_ {
    let budget = current
        .and_then(ReasoningEffort::budget_tokens)
        .map(ReasoningEffort::Budget);
    std::iter::once(ReasoningEffort::Default)
        .chain(support.choices().iter().copied())
        .chain(budget)
}

impl Session {
    pub(super) fn effective_effort(&self, support: &EffortSupport) -> ReasoningEffort {
        let levels = &self.frame.levels;
        support
            .resolve(&levels.model, levels.reasoning_effort)
            .effective
            .unwrap_or(ReasoningEffort::Default)
    }

    fn effort_options<'a>(
        &self,
        support: &'a EffortSupport,
    ) -> impl Iterator<Item = ReasoningEffort> + 'a {
        options(support, Some(self.effective_effort(support)))
    }

    pub(in crate::desktop) fn effort_key(&mut self, k: &Keystroke) -> bool {
        let Some(cursor) = self.effort_cursor else {
            return false;
        };
        match k.key.as_str() {
            "escape" => self.close_pickers(),
            "up" | "down" | "tab" => {
                let count = self
                    .effort_options(&self.frame.levels.effort_support())
                    .count();
                self.effort_cursor =
                    keyboard::next_index(count, Some(cursor), keyboard::backwards(k));
                if let Some(next) = self.effort_cursor {
                    self.model_scroll.scroll_to_item(next);
                }
            }
            "enter" => self.select_effort(cursor),
            _ => return false,
        }
        true
    }

    fn select_effort(&mut self, index: usize) {
        let levels = &self.frame.levels;
        let choice = self.effort_options(&levels.effort_support()).nth(index);
        if let Some(level) = choice {
            self.select_model(format!("{} {level}", levels.model));
        }
    }
}

impl Desktop {
    pub(super) fn effort_trigger(
        &self,
        c: &Session,
        compact: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let levels = &c.frame.levels;
        let support = levels.effort_support();
        if levels.model.is_empty() || support.choices().is_empty() {
            return None;
        }
        let current = c.effective_effort(&support);
        let label = label(current, self.lang);
        let cursor = c
            .effort_options(&support)
            .position(|e| e == current)
            .unwrap_or(0);
        let open = c.effort_cursor.is_some();
        let session = self.active?;
        let t = self.theme;
        let hint = if support == EffortSupport::Unknown {
            Key::GenericEffortHint
        } else {
            Key::Effort
        };
        let button = bar()
            .id("effort")
            .debug_selector(|| "effort".into())
            .aria_label(format!("{} · {label}", self.t(Key::Effort)))
            .aria_expanded(open)
            .h(px(ACTION_SIZE))
            .rounded_full()
            .text_size(px(ui::LABEL))
            .text_color(rgb(t.muted))
            .gap_1()
            .when(!open, |b| {
                b.tooltip(ui::hint(t, format!("{} · {label}", self.t(hint))))
            })
            .when_else(
                compact && label.chars().count() > 2,
                |b| b.pl(px(1.)).pr_1().child(Icon::Brain.draw(16.)),
                |b| {
                    b.pl(px(1.))
                        .when_else(compact, |b| b.pr_1(), |b| b.pr_2())
                        .child(div().debug_selector(|| "effort-label".into()).child(label))
                },
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if open || s.active != Some(session) {
                        return;
                    }
                    let c = s.sessions.get_mut(&session).unwrap();
                    if c.read_only() {
                        return;
                    }
                    c.switch_panel(Panel::Session);
                    c.effort_cursor = Some(cursor);
                    c.model_scroll = ScrollHandle::new();
                    c.model_scroll.scroll_to_item(cursor);
                    s.refocus = true;
                    cx.notify();
                }),
            );
        let center = self.session_layout.effort_center.clone();
        Some(
            div()
                .flex_shrink_0()
                .on_children_prepainted(move |children, w, _| {
                    if let [bounds] = children.as_slice() {
                        let x = bounds.center().x;
                        if center.replace(x) != x && open {
                            w.request_animation_frame();
                        }
                    }
                })
                .child(HoverMenu {
                    button,
                    open,
                    theme: t,
                    hover_group: Some(MODEL_CONTROLS),
                }),
        )
    }

    pub(super) fn effort_menu_left(&self) -> Pixels {
        let Some(card) = self.session_layout.composer_bounds.get() else {
            return px(0.);
        };
        let center = self.session_layout.effort_center.get() - card.left();
        let inset = px(8.);
        (center - px(MENU_WIDTH / 2.))
            .min(card.size.width - px(MENU_WIDTH) - inset)
            .max(inset)
    }

    pub(super) fn effort_menu(
        &self,
        w: &Window,
        c: &Session,
        cursor: usize,
        cx: &Context<Self>,
    ) -> ui::ScrollArea {
        let t = self.theme;
        let levels = &c.frame.levels;
        let support = levels.effort_support();
        let current = c.effective_effort(&support);
        let rows = c.effort_options(&support).enumerate().map(|(i, level)| {
            let checked = level == current;
            let row = t
                .menu_option(
                    ("effort-option", i),
                    label(level, self.lang),
                    checked,
                    i == cursor && (!checked || w.last_input_was_keyboard()),
                )
                .debug_selector(move || format!("effort-{level}"));
            self.bind_action(row, cx, move |session, _| session.select_effort(i))
        });
        t.menu_surface(column())
            .id("effort-list")
            .debug_selector(|| "effort-menu".into())
            .scrollable_with(&c.model_scroll)
            .max_h(self.picker_height(w))
            .w(px(MENU_WIDTH))
            .children(rows)
    }
}
