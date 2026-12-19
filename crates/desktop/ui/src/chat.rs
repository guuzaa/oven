use super::*;
use crate::i18n::{Key, Locale};

pub fn sidebar_width(width: Pixels) -> Pixels {
    (width * 0.23).clamp(px(224.), px(288.))
}

pub fn sidebar(width: Pixels) -> Div {
    column()
        .debug_selector(|| "sidebar".into())
        .h_full()
        .w(width)
        .flex_shrink_0()
        .px_4()
        .pb_3()
        .gap_2()
}

impl Theme {
    pub fn chat_header(self, left: Pixels) -> Div {
        bar()
            .debug_selector(|| "chat-header".into())
            .w_full()
            .h(px(HEADER))
            .px_4()
            .gap_1()
            .pl(left)
            .border_b_1()
            .border_color(rgb(self.line))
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
            .text_size(px(self.chat_size))
            .line_height(px(self.chat_size + 9.))
            .bg(rgb(self.bubble))
            .rounded(px(16.))
            .rounded_br(px(4.))
            .px_4()
            .py(px(10.))
    }

    pub fn composer_card(self, focused: bool) -> Div {
        column()
            .rounded(px(PANEL_RADIUS))
            .bg(rgb(self.faint))
            .border_1()
            .border_color(gpui::transparent_black())
            // GPUI paints a parent's border last. Paint the outline behind the popover.
            .child(
                div()
                    .absolute()
                    .inset(px(-1.))
                    .rounded(px(PANEL_RADIUS))
                    .border_1()
                    .border_color(rgb(if focused { self.focus } else { self.line })),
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
            let hint = shortcut.map_or_else(|| label.to_owned(), |s| format!("{label} · {s}"));
            self.icon_button(id, hint, icon.draw(18.).text_color(rgb(self.muted)))
                .px_2()
                .gap(px(6.))
                .text_color(rgb(self.muted))
                .child(label)
        };
        let settings = button(
            "preferences",
            Icon::Settings,
            Key::Preferences,
            shortcuts.map(|s| s.0),
        )
        .debug_selector(|| "settings-nav".into())
        .when(in_settings, |b| {
            b.bg(rgb(self.selected)).text_color(rgb(self.accent))
        });
        let usage = button(
            "usage",
            Icon::Usage,
            Key::TraceUsage,
            shortcuts.map(|s| s.1),
        )
        .debug_selector(|| "usage-nav".into());
        let (settings, usage) = bind(settings, usage);
        bar().gap_1().child(settings).child(usage)
    }
}
