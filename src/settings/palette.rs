//! Colours of the Settings window, derived from the selected theme.
//!
//! The island's theme is translucent glass; the Settings window is opaque.
//! A light tint is used as it is, a dark tint is halved, which keeps the
//! familiar #0E0E0F for glass and leaves a hint of colour for the others.

use crate::config::{Rgba, Theme, contrast_ratio};

/// WCAG AA for body text.
pub const MIN_CONTRAST: f32 = 4.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub bg: Rgba,
    pub text: Rgba,
    pub subtext: Rgba,
    pub accent: Rgba,
    pub light: bool,
}

impl Palette {
    pub fn from_theme(theme: &Theme) -> Palette {
        let light = theme.is_light();
        let tint = theme.tint;
        let bg = if light {
            Rgba(tint.0, tint.1, tint.2, 0xFF)
        } else {
            Rgba(tint.0 / 2, tint.1 / 2, tint.2 / 2, 0xFF)
        };
        let text = theme.text;
        // A custom theme may have a subtext that disappears on the opaque
        // background; fall back to the text colour, which stays readable.
        let subtext = if contrast_ratio(theme.subtext, bg) >= MIN_CONTRAST {
            theme.subtext
        } else {
            text
        };
        Palette {
            bg,
            text,
            subtext,
            accent: Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0xFF),
            light,
        }
    }

    /// The old `faint(a)` was white with alpha. It is the text colour with
    /// alpha now, so cards, sidebars and fields work on light backgrounds too.
    pub fn faint(&self, a: u8) -> Rgba {
        Rgba(self.text.0, self.text.1, self.text.2, a)
    }
}

/// The least alpha secondary text may have on a light background. Ink at
/// 0x88/0x96 over the light card is only ~3.4:1/~4.0:1; 0xB3 is ~5.6:1,
/// past WCAG AA for body text. On dark backgrounds the same alphas
/// already pass, so they are left as designed.
pub const MIN_SECONDARY_ALPHA_LIGHT: u8 = 0xB3;

/// `a`, raised to the readable floor when the background is light.
pub fn secondary_alpha(light: bool, a: u8) -> u8 {
    if light { a.max(MIN_SECONDARY_ALPHA_LIGHT) } else { a }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn glass_keeps_the_familiar_background() {
        let p = Palette::from_theme(&Theme::default());
        assert_eq!(p.bg, Rgba(0x0E, 0x0E, 0x0F, 0xFF));
        assert!(!p.light);
    }

    #[test]
    fn dark_tints_are_halved_and_a_light_tint_is_exact() {
        let cfg = Config::default();
        let theme = |name: &str| cfg.themes.get(name).unwrap();
        assert_eq!(
            Palette::from_theme(theme("black")).bg,
            Rgba(0x00, 0x00, 0x00, 0xFF)
        );
        assert_eq!(
            Palette::from_theme(theme("graphite")).bg,
            Rgba(0x15, 0x15, 0x17, 0xFF)
        );
        assert_eq!(
            Palette::from_theme(theme("ocean")).bg,
            Rgba(0x05, 0x12, 0x1D, 0xFF)
        );
        let light = Palette::from_theme(theme("light"));
        assert_eq!(light.bg, Rgba(0xEE, 0xEE, 0xEE, 0xFF));
        assert!(light.light);
    }

    #[test]
    fn every_builtin_theme_has_readable_text_and_subtext() {
        let cfg = Config::default();
        for name in cfg.theme_names() {
            let theme = cfg.themes.get(name).unwrap();
            let p = Palette::from_theme(theme);
            assert!(
                contrast_ratio(p.text, p.bg) >= MIN_CONTRAST,
                "{name}: text {:?} on {:?}",
                p.text,
                p.bg
            );
            assert!(
                contrast_ratio(p.subtext, p.bg) >= MIN_CONTRAST,
                "{name}: subtext {:?} on {:?}",
                p.subtext,
                p.bg
            );
        }
    }

    #[test]
    fn faint_is_the_text_colour_with_the_given_alpha() {
        let p = Palette::from_theme(&Theme::default());
        assert_eq!(p.faint(0x40), Rgba(0xFF, 0xFF, 0xFF, 0x40));
        let light = Palette::from_theme(&Config::default().themes["light"]);
        assert_eq!(light.faint(0x40), Rgba(0x1C, 0x1C, 0x1E, 0x40));
    }

    fn composite(over: Rgba, under: Rgba) -> Rgba {
        let a = u32::from(over.3);
        let mix = |f: u8, b: u8| ((u32::from(f) * a + u32::from(b) * (255 - a) + 127) / 255) as u8;
        Rgba(mix(over.0, under.0), mix(over.1, under.1), mix(over.2, under.2), 0xFF)
    }

    #[test]
    fn light_secondary_text_meets_aa_on_the_card_and_sidebar() {
        let light = Palette::from_theme(&Config::default().themes["light"]);
        // The surfaces secondary text sits on: the row card (text at
        // 0x0C over the background) and the sidebar (text at 0x0A).
        for surface_alpha in [0x0C, 0x0A] {
            let surface = composite(light.faint(surface_alpha), light.bg);
            for designed in [0x88, 0x96, 0xA8, 0xB0] {
                let ink = composite(light.faint(secondary_alpha(true, designed)), surface);
                let ratio = contrast_ratio(ink, surface);
                assert!(ratio >= MIN_CONTRAST, "alpha {designed:#x} on {surface:?}: {ratio:.2}");
            }
        }
        // The floor is what makes it pass: the designed alphas alone do not.
        let card = composite(light.faint(0x0C), light.bg);
        assert!(contrast_ratio(composite(light.faint(0x88), card), card) < MIN_CONTRAST);
        assert!(contrast_ratio(composite(light.faint(0x96), card), card) < MIN_CONTRAST);
        // Dark backgrounds keep the designed alpha.
        assert_eq!(secondary_alpha(false, 0x88), 0x88);
        assert_eq!(secondary_alpha(true, 0xC8), 0xC8);
    }

    #[test]
    fn a_weak_custom_subtext_falls_back_to_the_text_colour() {
        let mut theme = Theme::default();
        theme.subtext = Rgba(0x1C, 0x1C, 0x1E, 0xFF);
        let p = Palette::from_theme(&theme);
        assert_eq!(p.subtext, p.text);
    }
}
