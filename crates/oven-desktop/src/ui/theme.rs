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
                page: 0x1c1d20,
                surface: 0x242529,
                faint: 0x26282d,
                line: 0x36383e,
                ink: 0xe9ebef,
                muted: 0xa6aab3,
                hover: 0x303238,
                selected: 0x34373f,
                accent: 0x89b9ff,
                primary: 0x306cd0,
                pressed: 0x265bb8,
                bubble: 0x243754,
                highlight: 0x365686,
                good: 0x7cd6aa,
                bad: 0xff9b93,
                added: 0x18382f,
                removed: 0x482928,
            },
            Light | VibrantLight => Self {
                page: 0xffffff,
                surface: 0xf5f6f7,
                faint: 0xf7f8fa,
                line: 0xe8eaed,
                ink: 0x202327,
                muted: 0x6d737d,
                hover: 0xebeef1,
                selected: 0xe2e6ec,
                accent: 0x2565c8,
                primary: 0x2f74e0,
                pressed: 0x225cbc,
                bubble: 0xeef4ff,
                highlight: 0xc9dffc,
                good: 0x217751,
                bad: 0xb33834,
                added: 0xe0f6e9,
                removed: 0xffe9e7,
            },
        }
    }
}
