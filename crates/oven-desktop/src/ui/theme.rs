use gpui::WindowAppearance;
use limn::TokenKind;

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    dark: bool,
    pub chat_size: f32,
    pub page: u32,
    pub surface: u32,
    pub faint: u32,
    pub line: u32,
    pub ink: u32,
    pub muted: u32,
    pub hover: u32,
    pub selected: u32,
    pub accent: u32,
    pub primary: u32,
    pub pressed: u32,
    pub bubble: u32,
    pub highlight: u32,
    pub brand: u32,
    pub send: u32,
    pub send_hover: u32,
    pub focus: u32,
    pub good: u32,
    pub bad: u32,
    pub added: u32,
    pub removed: u32,
}
impl Theme {
    pub fn syntax_color(self, kind: TokenKind) -> Option<u32> {
        use TokenKind as K;
        let (light, dark) = match kind {
            K::Plain | K::Punctuation | K::Operator => return None,
            K::Keyword => (0x7135a5, 0xe1baff),
            K::Func | K::Section => (0x165692, 0x9dd4ff),
            K::Type | K::Property => (0x005e69, 0xabe6eb),
            K::String => (0x16613e, 0x90e3c4),
            K::Variable => (0x334777, 0xcedcfa),
            K::Number | K::Constant | K::Escape => (0x8b4407, 0xffcb94),
            K::Comment => (0x555963, 0xbec1cb),
            K::Inserted => return Some(self.good),
            K::Deleted | K::Error => return Some(self.bad),
        };
        Some(if self.dark { dark } else { light })
    }

    #[cfg(any(target_os = "macos", test))]
    pub fn glass_tint(self) -> gpui::Rgba {
        gpui::rgb(self.surface).opacity(0.76)
    }

    #[cfg(any(target_os = "macos", test))]
    pub fn on_glass(mut self) -> Self {
        let muted = gpui::rgb(self.muted).blend(gpui::rgb(self.ink).opacity(0.5));
        self.muted = u32::from(muted) >> 8;
        self
    }

    pub fn current(w: &gpui::Window, cx: &gpui::App) -> Self {
        use crate::runtime::preferences::{Appearance, General};
        let general = cx.global::<General>();
        let mut theme = Self::new(match general.appearance {
            Appearance::System => w.appearance(),
            Appearance::Light => WindowAppearance::Light,
            Appearance::Dark => WindowAppearance::Dark,
        });
        theme.chat_size = general.font_size as f32;
        theme
    }

    pub fn new(appearance: WindowAppearance) -> Self {
        use WindowAppearance::*;
        match appearance {
            Dark | VibrantDark => Self {
                dark: true,
                chat_size: super::BODY,
                page: 0x202022,
                surface: 0x19191b,
                faint: 0x272729,
                line: 0x343436,
                ink: 0xe4e4e7,
                muted: 0xa9a9b0,
                hover: 0x303033,
                selected: 0x37373a,
                accent: 0xf4f4f5,
                primary: 0xf5f5f5,
                pressed: 0xd4d4d8,
                bubble: 0x343437,
                highlight: 0x49494e,
                brand: 0xfdba74,
                send: 0xfdba74,
                send_hover: 0xfed7aa,
                focus: 0x858589,
                good: 0x86efac,
                bad: 0xfca5a5,
                added: 0x18372a,
                removed: 0x42282b,
            },
            Light | VibrantLight => Self {
                dark: false,
                chat_size: super::BODY,
                page: 0xffffff,
                surface: 0xf7f7f7,
                faint: 0xf5f5f5,
                line: 0xe8e8e8,
                ink: 0x171717,
                muted: 0x606060,
                hover: 0xefefef,
                selected: 0xe9e9e9,
                accent: 0x242424,
                primary: 0x171717,
                pressed: 0x383838,
                bubble: 0xf3f3f3,
                highlight: 0xdadada,
                brand: 0x943900,
                send: 0xb54708,
                send_hover: 0x943900,
                focus: 0x777777,
                good: 0x14633c,
                bad: 0x982139,
                added: 0xe4f7ee,
                removed: 0xfdebee,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: u32) -> f64 {
        let channel = |shift: u32| {
            let value = f64::from((color >> shift) & 255) / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn check(text: u32, background: u32) {
        let a = luminance(text);
        let b = luminance(background);
        let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        assert!(
            ratio >= 4.5,
            "#{text:06x} on #{background:06x} has contrast {ratio:.2}"
        );
    }

    #[test]
    fn glass_preserves_sidebar_contrast_over_light_and_dark_backgrounds() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let t = Theme::new(appearance).on_glass();
            for behind in [0, 0xffffff] {
                let bg = u32::from(gpui::rgb(behind).blend(t.glass_tint())) >> 8;
                for text in [t.ink, t.muted, t.accent] {
                    check(text, bg);
                }
            }
        }
    }

    #[test]
    fn syntax_stays_readable_in_code_bubbles_and_selections() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let t = Theme::new(appearance);
            for kind in TokenKind::all_semantic() {
                for bg in [t.faint, t.bubble, t.highlight] {
                    check(t.syntax_color(kind).unwrap_or(t.ink), bg);
                }
            }
        }
    }

    #[test]
    fn text_contrast_in_both_themes() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let t = Theme::new(appearance);
            for bg in [t.page, t.surface, t.faint, t.hover, t.selected, t.bubble] {
                for text in [t.ink, t.muted, t.accent, t.brand, t.good, t.bad] {
                    check(text, bg);
                }
            }
            check(t.page, t.send);
            check(t.page, t.send_hover);
            check(t.page, t.primary);
            check(t.page, t.pressed);
            check(t.bad, t.removed);
            check(t.good, t.added);
            for bg in [t.highlight, t.added, t.removed] {
                check(t.ink, bg);
            }
            check(t.accent, t.highlight);
            check(t.brand, t.highlight);
        }
    }
}
