use gpui::WindowAppearance;
use limn::TokenKind;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preset {
    #[default]
    Classic,
    Bay,
    Pine,
    Parchment,
}

impl Preset {
    pub const ALL: [Self; 4] = [Self::Classic, Self::Bay, Self::Pine, Self::Parchment];

    pub fn id(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Bay => "bay",
            Self::Pine => "pine",
            Self::Parchment => "parchment",
        }
    }

    pub fn label(self) -> super::i18n::Key {
        use super::i18n::Key;
        match self {
            Self::Classic => Key::Classic,
            Self::Bay => Key::Bay,
            Self::Pine => Key::Pine,
            Self::Parchment => Key::Parchment,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    dark: bool,
    pub session_size: f32,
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
    pub fn switch_colors(self, enabled: bool) -> (u32, u32) {
        match (enabled, self.dark) {
            (false, _) => (self.line, 0xffffff),
            (true, false) => (0x171717, 0xffffff),
            (true, true) => (0xf5f5f5, 0x202022),
        }
    }

    pub fn update_dot(self) -> u32 {
        if self.dark { 0xfdba74 } else { 0xd4550a }
    }

    pub fn selected_segment(self) -> u32 {
        if self.dark { self.selected } else { self.page }
    }

    pub fn composer_background(self) -> u32 {
        if self.dark { self.page } else { 0xffffff }
    }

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
        gpui::rgb(self.surface).opacity(if self.dark { 0.82 } else { 0.95 })
    }

    #[cfg(any(target_os = "macos", test))]
    pub fn on_glass(mut self) -> Self {
        let muted = gpui::rgb(self.muted).blend(gpui::rgb(self.ink).opacity(if self.dark {
            0.5
        } else {
            0.24
        }));
        self.muted = u32::from(muted) >> 8;
        self
    }

    pub fn diff_emphasis(self, added: bool) -> u32 {
        match (self.dark, added) {
            (true, true) => 0x275238,
            (true, false) => 0x6a3036,
            (false, true) => 0xb7ebca,
            (false, false) => 0xfac5ca,
        }
    }

    pub fn selection_marker(self) -> u32 {
        if self.dark { 0x65531b } else { 0xffeb86 }
    }

    pub fn quote_marker(self) -> u32 {
        if self.dark { 0x244b76 } else { 0xbadfff }
    }

    pub fn trace_tools(self) -> u32 {
        if self.dark { 0x67bdb4 } else { 0x318c85 }
    }

    pub fn context_colors(self) -> [u32; 3] {
        if self.dark {
            [0xba9ce6, 0x64c3bb, 0xa2b0c4]
        } else {
            [0x8356b3, 0x208880, 0x8794a7]
        }
    }

    pub fn swatches(self, preset: Preset) -> [u32; 3] {
        let appearance = if self.dark {
            WindowAppearance::Dark
        } else {
            WindowAppearance::Light
        };
        let t = Self::preset(appearance, preset);
        [t.selected, t.focus, t.send]
    }

    pub fn new(appearance: WindowAppearance) -> Self {
        Self::preset(appearance, Preset::Classic)
    }

    // Share semantic diff and syntax colors across palettes.
    pub fn preset(appearance: WindowAppearance, preset: Preset) -> Self {
        let dark = match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => true,
            WindowAppearance::Light | WindowAppearance::VibrantLight => false,
        };
        let color = |day, night| if dark { night } else { day };
        let base = Self {
            dark,
            session_size: super::BODY,
            page: color(0xffffff, 0x202022),
            surface: color(0xfafafa, 0x19191b),
            faint: color(0xf5f5f5, 0x272729),
            line: color(0xe8e8e8, 0x343436),
            ink: color(0x202124, 0xe4e4e7),
            muted: color(0x666666, 0xa9a9b0),
            hover: color(0xf2f2f2, 0x303033),
            selected: color(0xebebeb, 0x37373a),
            accent: color(0x242424, 0xf4f4f5),
            primary: color(0x171717, 0xf5f5f5),
            pressed: color(0x383838, 0xd4d4d8),
            bubble: color(0xf1f1f1, 0x343437),
            highlight: color(0xdadada, 0x49494e),
            brand: color(0x943900, 0xfdba74),
            send: color(0xb84309, 0xfdba74),
            send_hover: color(0x983605, 0xfed7aa),
            focus: color(0x777777, 0x858589),
            good: color(0x14633c, 0x86efac),
            bad: color(0x982139, 0xfca5a5),
            added: color(0xe4f7ee, 0x18372a),
            removed: color(0xfdebee, 0x42282b),
        };
        match preset {
            Preset::Classic => base,
            Preset::Bay => Self {
                page: color(0xf8fbff, 0x121e30),
                surface: color(0xe8f0fa, 0x0d1626),
                faint: color(0xeff5fc, 0x19283e),
                line: color(0xc9d8ed, 0x2b405a),
                ink: color(0x132945, 0xe1edff),
                muted: color(0x425976, 0xa4b9d5),
                hover: color(0xdfeaf8, 0x23344d),
                selected: color(0xd6e6fa, 0x293f5e),
                accent: color(0x103e70, 0xd1e6ff),
                primary: color(0x174c84, 0xb7dbff),
                pressed: color(0x235f9d, 0x93bced),
                bubble: color(0xddecff, 0x1d3858),
                highlight: color(0xcddffc, 0x314866),
                brand: color(0x174e98, 0x88c6ff),
                send: color(0x195cb2, 0x84bcff),
                send_hover: color(0x12468e, 0xadd7ff),
                focus: color(0x477ab8, 0x6da5df),
                ..base
            },
            Preset::Pine => Self {
                page: color(0xf7fcf8, 0x14221f),
                surface: color(0xe7f2eb, 0x0e1917),
                faint: color(0xeff7f1, 0x1b2c28),
                line: color(0xc6dbd1, 0x314740),
                ink: color(0x16362f, 0xdff4e9),
                muted: color(0x425f55, 0xa6c1b6),
                hover: color(0xdeeee4, 0x243832),
                selected: color(0xd5e9df, 0x2a423a),
                accent: color(0x124336, 0xd4f5e6),
                primary: color(0x185345, 0xa4e7cc),
                pressed: color(0x256958, 0x82cbae),
                bubble: color(0xd9efe6, 0x1c3c33),
                highlight: color(0xcce3d8, 0x334b43),
                brand: color(0x105742, 0x87e2bb),
                send: color(0x14634a, 0x77dcb3),
                send_hover: color(0x104c3b, 0xa2efce),
                focus: color(0x438470, 0x60b496),
                ..base
            },
            Preset::Parchment => Self {
                page: color(0xfffbf1, 0x27211d),
                surface: color(0xf6eddc, 0x1e1915),
                faint: color(0xfaf3e6, 0x302822),
                line: color(0xe3d4bd, 0x483a30),
                ink: color(0x38291e, 0xf8ead7),
                muted: color(0x675341, 0xc3ad97),
                hover: color(0xf2e7d5, 0x392f27),
                selected: color(0xeee0c9, 0x45362b),
                accent: color(0x513522, 0xfbe5c4),
                primary: color(0x60391f, 0xf2d4ad),
                pressed: color(0x77472c, 0xddb787),
                bubble: color(0xf7e7ce, 0x433225),
                highlight: color(0xeddcc1, 0x514136),
                brand: color(0x813610, 0xf9bd82),
                send: color(0x9a4119, 0xf5b478),
                send_hover: color(0x793316, 0xffd3a3),
                focus: color(0xa36a40, 0xb98c63),
                ..base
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

    fn themes() -> impl Iterator<Item = Theme> {
        Preset::ALL.into_iter().flat_map(|preset| {
            [WindowAppearance::Light, WindowAppearance::Dark]
                .map(|appearance| Theme::preset(appearance, preset))
        })
    }

    #[test]
    fn glass_preserves_sidebar_contrast_over_light_and_dark_backgrounds() {
        for t in themes().map(Theme::on_glass) {
            for behind in [0, 0xffffff] {
                let bg = u32::from(gpui::rgb(behind).blend(t.glass_tint())) >> 8;
                for text in [t.ink, t.muted, t.accent] {
                    check(text, bg);
                }
            }
        }
    }

    #[test]
    fn syntax_stays_readable_in_files_code_bubbles_and_selections() {
        for t in themes() {
            for kind in TokenKind::all_semantic() {
                for bg in [
                    t.page,
                    t.surface,
                    t.faint,
                    t.bubble,
                    t.highlight,
                    t.added,
                    t.removed,
                    t.diff_emphasis(false),
                    t.diff_emphasis(true),
                ] {
                    check(t.syntax_color(kind).unwrap_or(t.ink), bg);
                }
            }
        }
    }

    #[test]
    fn text_contrast_in_both_themes() {
        for t in themes() {
            let (track, thumb) = t.switch_colors(true);
            check(track, thumb);
            check(track, t.page);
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
            for bg in [
                t.highlight,
                t.selection_marker(),
                t.quote_marker(),
                t.added,
                t.removed,
            ] {
                check(t.ink, bg);
            }
            check(t.accent, t.highlight);
            check(t.brand, t.highlight);
        }
    }
}
