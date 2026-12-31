//! Native window bindings for the shared desktop components.
pub mod input;
pub(crate) mod syntax;
use gpui::*;
pub use oven_ui::*;
pub(crate) const MONO: &str = if cfg!(windows) {
    "Consolas"
} else if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "monospace"
};

#[cfg(test)]
#[track_caller]
pub(crate) fn assert_clipboard(cx: &VisualTestContext, expected: &str) {
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some(expected)
    );
}

pub fn current_theme(w: &gpui::Window, cx: &gpui::App) -> Theme {
    use crate::runtime::preferences::{Appearance, General};
    let general = cx.global::<General>();
    let mut theme = Theme::preset(
        match general.appearance {
            Appearance::System => w.appearance(),
            Appearance::Light => WindowAppearance::Light,
            Appearance::Dark => WindowAppearance::Dark,
        },
        general.preset,
    );
    theme.session_size = general.font_size as f32;
    theme
}

// Run alongside native window creation. Resolving the default family
// doesn't populate the platform's shaping and fallback caches for CJK.
pub fn prewarm_text(text: &TextSystem, lang: crate::i18n::Locale) {
    use crate::i18n::Key;
    let normal = TextStyle::default().font();
    let fonts = [FontWeight::NORMAL, FontWeight::MEDIUM, FontWeight::SEMIBOLD].map(|weight| Font {
        weight,
        ..normal.clone()
    });
    text.prewarm_fonts(&fonts);
    let samples = [(Key::Start, 28.), (Key::Preferences, 14.), (Key::New, 20.)];
    for (font, (label, size)) in fonts.iter().zip(samples) {
        if let Some(ch) = lang.get(label).chars().next() {
            text.layout_width(text.resolve_font(font), px(size), ch);
        }
    }
}

pub fn drag_titlebar(event: &MouseDownEvent, w: &mut Window, _: &mut App) {
    if cfg!(target_os = "macos") {
        if event.click_count == 2 {
            w.zoom_window();
        } else {
            w.start_window_move();
        }
    }
}
