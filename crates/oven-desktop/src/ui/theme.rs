use gpui::WindowAppearance;

#[derive(Clone, Copy)]
pub struct Theme {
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
    pub good: u32,
    pub bad: u32,
    pub added: u32,
    pub removed: u32,
}
impl Theme {
    pub fn new(appearance: WindowAppearance) -> Self {
        use WindowAppearance::*;
        match appearance {
            Dark | VibrantDark => Self {
                page: 0x141414,
                surface: 0x1d1d1d,
                faint: 0x222222,
                line: 0x393939,
                ink: 0xf2f2f2,
                muted: 0xb5b5b5,
                hover: 0x2c2c2c,
                selected: 0x363636,
                accent: 0xffffff,
                primary: 0xf5f5f5,
                pressed: 0xd6d6d6,
                bubble: 0x292929,
                highlight: 0x505050,
                good: 0xf5f5f5,
                bad: 0xffffff,
                added: 0x292929,
                removed: 0x383838,
            },
            Light | VibrantLight => Self {
                page: 0xffffff,
                surface: 0xf6f6f6,
                faint: 0xf8f8f8,
                line: 0xe2e2e2,
                ink: 0x191919,
                muted: 0x555555,
                hover: 0xececec,
                selected: 0xe3e3e3,
                accent: 0x111111,
                primary: 0x171717,
                pressed: 0x353535,
                bubble: 0xf1f1f1,
                highlight: 0xcccccc,
                good: 0x222222,
                bad: 0x111111,
                added: 0xf1f1f1,
                removed: 0xe1e1e1,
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
    fn text_contrast_in_both_themes() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let t = Theme::new(appearance);
            for bg in [t.page, t.surface, t.faint, t.hover, t.selected, t.bubble] {
                for text in [t.ink, t.muted, t.accent, t.good, t.bad] {
                    check(text, bg);
                }
            }
            check(t.page, t.primary);
            check(t.page, t.pressed);
            check(t.bad, t.removed);
            check(t.good, t.added);
            for bg in [t.highlight, t.added, t.removed] {
                check(t.ink, bg);
            }
            check(t.accent, t.highlight);
        }
    }
}
