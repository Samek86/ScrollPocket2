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

    #[test]
    fn a_weak_custom_subtext_falls_back_to_the_text_colour() {
        let mut theme = Theme::default();
        theme.subtext = Rgba(0x1C, 0x1C, 0x1E, 0xFF);
        let p = Palette::from_theme(&theme);
        assert_eq!(p.subtext, p.text);
    }
}
