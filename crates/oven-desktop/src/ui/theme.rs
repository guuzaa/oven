use gpui::WindowAppearance;

#[derive(Clone, Copy, PartialEq)]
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
                page: 0x12171d,
                surface: 0x191f27,
                faint: 0x202731,
                line: 0x343f4b,
                ink: 0xeff4fa,
                muted: 0xafbece,
                hover: 0x27313c,
                selected: 0x293d50,
                accent: 0xa6dcff,
                primary: 0x9bd7ff,
                pressed: 0x75bcf5,
                bubble: 0x203348,
                highlight: 0x344f69,
                good: 0x79e2ae,
                bad: 0xffa6b6,
                added: 0x16372c,
                removed: 0x41232e,
            },
            Light | VibrantLight => Self {
                page: 0xffffff,
                surface: 0xf3f6f9,
                faint: 0xf7f9fc,
                line: 0xdbe3eb,
                ink: 0x182637,
                muted: 0x47586c,
                hover: 0xe8eef5,
                selected: 0xdcebf9,
                accent: 0x134c81,
                primary: 0x175e98,
                pressed: 0x104773,
                bubble: 0xeaf3fe,
                highlight: 0xc4dff9,
                good: 0x136244,
                bad: 0xa32541,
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
