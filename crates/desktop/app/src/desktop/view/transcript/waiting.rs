use super::{Icon, Key, Session, TranscriptContext, bar, ui};
use crate::{Desktop, model::WaitingMessage};
use gpui::{
    Animation, AnimationExt, BorderStyle, Div, InteractiveElement, IntoElement, ParentElement,
    PathBuilder, Role, StatefulInteractiveElement, Styled, WeakEntity, canvas, div, outline, point,
    px, rgb,
};
use oven_app::{Delivery, InputId, TurnId};
use std::{f32::consts::TAU, time::Duration};

const CLOCK_SIZE: f32 = 14.;
const CLOCK_STROKE: f32 = 1.25;

// Both hands share GPUI's animation clock. Reduced motion freezes them at 4:00.
fn clock(number: usize, color: u32) -> impl IntoElement {
    div().size(px(CLOCK_SIZE)).with_animation(
        ("waiting-tick", number),
        Animation::new(Duration::from_secs(60))
            .repeat_synced()
            .with_max_fps(12.),
        move |el, phase| {
            el.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let center = bounds.center();
                        let color = rgb(color);
                        w.paint_quad(
                            outline(bounds, color, BorderStyle::Solid)
                                .corner_radii(px(CLOCK_SIZE / 2.))
                                .border_widths(px(CLOCK_STROKE)),
                        );
                        let tip = |turns: f32, length: f32| {
                            let (sin, cos) = (turns * TAU).sin_cos();
                            center + point(px(length * sin), px(-length * cos))
                        };
                        let mut hands = PathBuilder::stroke(px(CLOCK_STROKE));
                        hands.move_to(tip(phase + 1. / 3., 3.));
                        hands.line_to(center);
                        hands.line_to(tip(phase * 12., 4.5));
                        if let Ok(path) = hands.build() {
                            w.paint_path(path, color);
                        }
                    },
                )
                .size_full(),
            )
        },
    )
}

fn send_now_button(
    number: usize,
    id: InputId,
    turn_id: TurnId,
    view: WeakEntity<Desktop>,
    style: TranscriptContext,
) -> impl IntoElement {
    let TranscriptContext { theme: t, lang, .. } = style;
    t.icon_button(
        ("deliver-now", number),
        lang.get(Key::SendNow),
        Icon::Send.draw(15.).text_color(rgb(t.ink)),
    )
    .w(px(24.))
    .debug_selector(move || format!("deliver-now-{number}"))
    .on_click(move |_, _, cx| {
        let _ = view.update(cx, |app, cx| {
            if let Some(session) = style.current(app) {
                session.deliver_now(id, turn_id);
                cx.notify();
            }
        });
    })
}

impl Session {
    pub(super) fn waiting_status(
        &self,
        number: usize,
        message: &WaitingMessage,
        view: WeakEntity<Desktop>,
        style: TranscriptContext,
    ) -> Div {
        let TranscriptContext { theme: t, lang, .. } = style;
        let current = message.delivery == Some(Delivery::CurrentTurn);
        let label = lang.get(if current {
            Key::SendingWithTools
        } else {
            Key::WaitingToSend
        });
        let clock = div()
            .id(("waiting-clock", number))
            .debug_selector(move || format!("waiting-clock-{number}"))
            .role(Role::Status)
            .aria_label(label)
            .tooltip(ui::hint(t, label))
            .mx_1()
            .child(clock(number, if current { t.ink } else { t.muted }));
        let mut status = bar().gap_0().h(px(ui::CONTROL)).child(clock);
        let Some(id) = message.id.filter(|_| !self.read_only()) else {
            return status;
        };
        if message.delivery == Some(Delivery::NextTurn)
            && let Some(turn_id) = self.delivery_turn()
        {
            status = status.child(send_now_button(number, id, turn_id, view.clone(), style));
        }
        status.child(
            t.icon_button(
                ("unqueue", number),
                lang.get(Key::Unqueue),
                Icon::Close.draw(14.),
            )
            .w(px(24.))
            .debug_selector(move || format!("unqueue-{number}"))
            .on_click(move |_, w, cx| {
                let _ = view.update(cx, |app, cx| {
                    let Some(session) = style.current(app) else {
                        return;
                    };
                    session.withdraw(id);
                    if session.showing_draft() {
                        session.composer.draft.read(cx).focus.clone().focus(w, cx);
                    }
                    cx.notify();
                });
            }),
        )
    }
}
