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

    // Share semantic diff and syntax colors across palettes.
    pub fn preset(appearance: WindowAppearance, preset: Preset) -> Self {
        let base = Self::new(appearance);
        match (preset, base.dark) {
            (Preset::Classic, _) => base,
            (Preset::Bay, false) => Self {
                page: 0xf8fbff,
                surface: 0xe8f0fa,
                faint: 0xeff5fc,
                line: 0xc9d8ed,
                ink: 0x132945,
                muted: 0x425976,
                hover: 0xdfeaf8,
                selected: 0xd6e6fa,
                accent: 0x103e70,
                primary: 0x174c84,
                pressed: 0x235f9d,
                bubble: 0xddecff,
                highlight: 0xcddffc,
                brand: 0x174e98,
                send: 0x195cb2,
                send_hover: 0x12468e,
                focus: 0x477ab8,
                ..base
            },
            (Preset::Bay, true) => Self {
                page: 0x121e30,
                surface: 0x0d1626,
                faint: 0x19283e,
                line: 0x2b405a,
                ink: 0xe1edff,
                muted: 0xa4b9d5,
                hover: 0x23344d,
                selected: 0x293f5e,
                accent: 0xd1e6ff,
                primary: 0xb7dbff,
                pressed: 0x93bced,
                bubble: 0x1d3858,
                highlight: 0x314866,
                brand: 0x88c6ff,
                send: 0x84bcff,
                send_hover: 0xadd7ff,
                focus: 0x6da5df,
                ..base
            },
            (Preset::Pine, false) => Self {
                page: 0xf7fcf8,
                surface: 0xe7f2eb,
                faint: 0xeff7f1,
                line: 0xc6dbd1,
                ink: 0x16362f,
                muted: 0x425f55,
                hover: 0xdeeee4,
                selected: 0xd5e9df,
                accent: 0x124336,
                primary: 0x185345,
                pressed: 0x256958,
                bubble: 0xd9efe6,
                highlight: 0xcce3d8,
                brand: 0x105742,
                send: 0x14634a,
                send_hover: 0x104c3b,
                focus: 0x438470,
                ..base
            },
            (Preset::Pine, true) => Self {
                page: 0x14221f,
                surface: 0x0e1917,
                faint: 0x1b2c28,
                line: 0x314740,
                ink: 0xdff4e9,
                muted: 0xa6c1b6,
                hover: 0x243832,
                selected: 0x2a423a,
                accent: 0xd4f5e6,
                primary: 0xa4e7cc,
                pressed: 0x82cbae,
                bubble: 0x1c3c33,
                highlight: 0x334b43,
                brand: 0x87e2bb,
                send: 0x77dcb3,
                send_hover: 0xa2efce,
                focus: 0x60b496,
                ..base
            },
            (Preset::Parchment, false) => Self {
                page: 0xfffbf1,
                surface: 0xf6eddc,
                faint: 0xfaf3e6,
                line: 0xe3d4bd,
                ink: 0x38291e,
                muted: 0x675341,
                hover: 0xf2e7d5,
                selected: 0xeee0c9,
                accent: 0x513522,
                primary: 0x60391f,
                pressed: 0x77472c,
                bubble: 0xf7e7ce,
                highlight: 0xeddcc1,
                brand: 0x813610,
                send: 0x9a4119,
                send_hover: 0x793316,
                focus: 0xa36a40,
                ..base
            },
            (Preset::Parchment, true) => Self {
                page: 0x27211d,
                surface: 0x1e1915,
                faint: 0x302822,
                line: 0x483a30,
                ink: 0xf8ead7,
                muted: 0xc3ad97,
                hover: 0x392f27,
                selected: 0x45362b,
                accent: 0xfbe5c4,
                primary: 0xf2d4ad,
                pressed: 0xddb787,
                bubble: 0x433225,
                highlight: 0x514136,
                brand: 0xf9bd82,
                send: 0xf5b478,
                send_hover: 0xffd3a3,
                focus: 0xb98c63,
                ..base
            },
        }
    }

    pub fn new(appearance: WindowAppearance) -> Self {
        use WindowAppearance::*;
        match appearance {
            Dark | VibrantDark => Self {
                dark: true,
                session_size: super::BODY,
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
                bubble: 0x25364a,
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
                session_size: super::BODY,
                page: 0xffffff,
                surface: 0xfafafa,
                faint: 0xf5f5f5,
                line: 0xe8e8e8,
                ink: 0x202124,
                muted: 0x666666,
                hover: 0xf2f2f2,
                selected: 0xebebeb,
                accent: 0x242424,
                primary: 0x171717,
                pressed: 0x383838,
                bubble: 0xe7f2ff,
                highlight: 0xdadada,
                brand: 0x943900,
                send: 0x2d64c8,
                send_hover: 0x2453ae,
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
