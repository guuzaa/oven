use super::*;
use crate::i18n::{Key, Locale};

pub fn sidebar_width(viewport: Pixels, preferred: Option<Pixels>) -> Pixels {
    let width = preferred.unwrap_or_else(|| (viewport * 0.21).min(px(260.)));
    width
        .max(px(208.))
        .min((viewport - px(workbench::MIN_SESSION)).max(px(0.)))
}

pub fn sidebar(width: Pixels) -> Div {
    column()
        .debug_selector(|| "sidebar".into())
        .h_full()
        .w(width)
        .flex_shrink_0()
        .px_2()
        .pb_3()
        .gap_2()
}

impl Theme {
    pub fn panel_header(self, left: Pixels) -> Div {
        bar().w_full().h(px(HEADER)).px_4().gap_1().pl(left)
    }

    pub fn attachment_button(self, lang: Locale) -> Stateful<Div> {
        self.icon_button(
            "add-attachment",
            lang.get(Key::AddAttachment),
            Icon::Paperclip.draw(18.).text_color(rgb(self.muted)),
        )
        .px_2()
    }

    pub fn user_bubble(self) -> Div {
        div()
            .max_w(relative(1.0))
            .min_w_0()
            .text_size(px(self.session_size))
            .line_height(px(self.session_size + 9.))
            .bg(rgb(self.bubble))
            .rounded(px(20.))
            .px_4()
            .py(px(9.))
    }

    pub fn composer_card(self, focused: bool) -> Div {
        let radius = px(22.);
        column()
            .rounded(radius)
            .bg(rgb(self.composer_background()))
            .text_color(rgb(self.ink))
            .shadow(vec![BoxShadow {
                inset: false,
                color: black().opacity(0.05),
                offset: point(px(0.), px(3.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
            }])
            .border_1()
            .border_color(gpui::transparent_black())
            // GPUI paints a parent's border last. Paint the outline behind the popover.
            .child(
                div()
                    .absolute()
                    .inset(px(-1.))
                    .rounded(radius)
                    .border_1()
                    .border_color(if focused {
                        rgb(self.line).blend(rgb(self.focus).opacity(0.22))
                    } else {
                        rgb(self.line)
                    }),
            )
            .p_3()
            .pb_2()
            .gap_2()
    }
}

impl Theme {
    pub fn utilities(
        self,
        lang: Locale,
        shortcuts: Option<(&str, &str)>,
        in_settings: bool,
        bind: impl FnOnce(Stateful<Div>, Stateful<Div>) -> (Stateful<Div>, Stateful<Div>),
    ) -> Div {
        let button = |id: &'static str, icon: Icon, key, shortcut: Option<&str>| {
            let label = lang.get(key);
            let hint_text = shortcut
                .filter(|s| !s.is_empty())
                .map_or_else(|| label.to_owned(), |s| format!("{label} · {s}"));
            self.control(id)
                .aria_label(label)
                .tooltip(hint(self, hint_text))
                .w(px(CONTROL))
                .rounded_full()
                .child(icon.draw(19.).text_color(rgb(self.muted)))
        };
        let settings = button(
            "preferences",
            Icon::Gear,
            Key::Preferences,
            shortcuts.map(|s| s.0),
        )
        .debug_selector(|| "settings-nav".into())
        .when(in_settings, |b| b.bg(rgb(self.selected)));
        let usage = button(
            "usage",
            Icon::PieChart,
            Key::TraceUsage,
            shortcuts.map(|s| s.1),
        )
        .debug_selector(|| "usage-nav".into());
        let (settings, usage) = bind(settings, usage);
        bar()
            .pl_2()
            .gap_1()
            .child(
                bar()
                    .flex_1()
                    .text_color(rgb(self.muted))
                    .font_weight(FontWeight::MEDIUM)
                    .child(Icon::Oven.draw(20.).text_color(rgb(self.muted)))
                    .child("Oven"),
            )
            .child(settings)
            .child(usage)
    }
}

#[cfg(test)]
mod tests {
    use super::Theme;
    use gpui::{Styled, WindowAppearance};

    #[test]
    fn floating_composer_keeps_its_surface_and_shadow() {
        for preset in crate::theme::Preset::ALL {
            for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
                let theme = Theme::preset(appearance, preset);
                let expected = match appearance {
                    WindowAppearance::Dark => theme.page,
                    _ => 0xffffff,
                };
                for focused in [true, false] {
                    let mut card = theme.composer_card(focused);
                    assert_eq!(card.style().background, Some(gpui::rgb(expected).into()));
                    assert!(card.style().box_shadow.is_some());
                }
            }
        }
    }
}
