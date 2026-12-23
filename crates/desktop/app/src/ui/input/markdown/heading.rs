use super::{Field, Format, Icon, Key, Locale, Theme, ui};
use gpui::{
    Anchor, AnchoredPositionMode, Bounds, Context, Div, Entity, FontWeight, Keystroke, Point,
    Window, anchored, deferred, div, point, prelude::*, px, rgb, size,
};
use oven_editor::{HeadingLevel, heading_at};

const CHOICES: [(Format, Key, &str); 4] = [
    (Format::Heading(HeadingLevel::H1), Key::HeadingOne, "H1"),
    (Format::Heading(HeadingLevel::H2), Key::HeadingTwo, "H2"),
    (Format::Heading(HeadingLevel::H3), Key::HeadingThree, "H3"),
    (Format::Paragraph, Key::Paragraph, "¶"),
];

impl Field {
    pub(in crate::ui::input) fn heading_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = self.heading_menu.take() else {
            return false;
        };
        cx.notify();
        match key.key.as_str() {
            "escape" => {}
            "enter" => self.apply_format(CHOICES[index].0, w, cx),
            "up" | "down" | "tab" => {
                let back = key.key == "up" || (key.key == "tab" && key.modifiers.shift);
                let step = if back { CHOICES.len() - 1 } else { 1 };
                self.heading_menu = Some((index + step) % CHOICES.len());
            }
            _ => return false,
        }
        true
    }

    pub(super) fn heading_picker(&self, field: &Entity<Self>, t: Theme, lang: Locale) -> Div {
        let current = heading_at(&self.text, self.selection().start)
            .map_or(Format::Paragraph, Format::Heading);
        let selected = CHOICES.iter().position(|(format, _, _)| *format == current);
        let label = lang.get(Key::Heading);
        let open = self.heading_menu.is_some();
        let target = field.clone();
        let button = t
            .control("heading")
            .debug_selector(|| "format-heading".into())
            .aria_label(label)
            .aria_expanded(open)
            .tooltip(ui::hint(t, label))
            .w_full()
            .h(px(28.))
            .gap(px(2.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(14.))
            .when(open, |b| b.bg(rgb(t.selected)))
            .child(match current {
                Format::Heading(level) => format!("H{}", level as u8),
                _ => "H".to_owned(),
            })
            .child(Icon::Down.draw(12.).text_color(rgb(t.muted)))
            .on_click(move |_, w, cx| {
                target.update(cx, |f, cx| {
                    if !f.composing() {
                        f.focus.focus(w, cx);
                        f.heading_menu = (!open).then_some(selected.unwrap_or(0));
                        cx.notify();
                    }
                })
            });
        let width = px(44.);
        let container = ui::column().w(width).flex_shrink_0().child(button);
        let Some(cursor) = self.heading_menu else {
            return container;
        };
        let target = field.clone();
        let mut menu = ui::column()
            .w(px(164.))
            .p_1()
            .bg(rgb(t.page))
            .rounded(px(ui::RADIUS))
            .shadow_md()
            .border_1()
            .border_color(rgb(t.line))
            .occlude()
            .on_mouse_down_out(move |_, _, cx| {
                target.update(cx, |f, cx| {
                    f.heading_menu = None;
                    cx.notify();
                })
            });
        for (i, (format, key, glyph)) in CHOICES.into_iter().enumerate() {
            let field = field.clone();
            let label = lang.get(key);
            menu = menu.child(
                t.control(("heading-choice", i))
                    .debug_selector(move || match format {
                        Format::Heading(level) => format!("format-heading-{}", level as u8),
                        _ => "format-paragraph".into(),
                    })
                    .aria_label(label)
                    .aria_selected(selected == Some(i))
                    .justify_start()
                    .px_2()
                    .gap_2()
                    .when(i == cursor, |d| d.bg(rgb(t.selected)))
                    .child(
                        div()
                            .w(px(26.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(glyph),
                    )
                    .child(div().flex_1().child(label))
                    .when(selected == Some(i), |d| d.child(Icon::Check.draw(14.)))
                    .on_click(move |_, w, cx| {
                        field.update(cx, |f, cx| {
                            f.heading_menu = None;
                            f.apply_format(format, w, cx);
                            cx.notify();
                        })
                    }),
            );
        }
        container.child(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Local)
                    .attach(
                        Bounds::new(Point::default(), size(width, px(28.))),
                        Anchor::BottomLeft,
                    )
                    .offset(point(px(0.), px(4.)))
                    .child(menu),
            )
            .with_priority(4),
        )
    }
}
