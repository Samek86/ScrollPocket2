//! The six colours of the first generation's sticky notes.

use crate::config::Rgba;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StickyColor {
    pub key: &'static str,
    pub background: Rgba,
    pub header: Rgba,
}

pub const COLORS: [StickyColor; 6] = [
    StickyColor { key: "Yellow", background: Rgba(255, 242, 139, 255), header: Rgba(245, 221, 90, 255) },
    StickyColor { key: "Blue", background: Rgba(185, 224, 255, 255), header: Rgba(139, 196, 238, 255) },
    StickyColor { key: "Green", background: Rgba(202, 239, 183, 255), header: Rgba(161, 213, 139, 255) },
    StickyColor { key: "Pink", background: Rgba(255, 203, 220, 255), header: Rgba(237, 155, 184, 255) },
    StickyColor { key: "Purple", background: Rgba(229, 226, 251, 255), header: Rgba(212, 207, 248, 255) },
    StickyColor { key: "White", background: Rgba(250, 250, 246, 255), header: Rgba(226, 226, 220, 255) },
];

pub fn get(key: &str) -> StickyColor {
    COLORS
        .iter()
        .find(|color| color.key.eq_ignore_ascii_case(key))
        .copied()
        .unwrap_or(COLORS[0])
}

pub fn next(key: &str) -> &'static str {
    let at = COLORS.iter().position(|color| color.key.eq_ignore_ascii_case(key));
    COLORS[(at.map_or(0, |i| i + 1)) % COLORS.len()].key
}

/// Dark text reads on every colour of the palette.
pub fn ink() -> Rgba {
    Rgba(35, 35, 35, 255)
}

pub fn ink_soft() -> Rgba {
    Rgba(35, 35, 35, 170)
}