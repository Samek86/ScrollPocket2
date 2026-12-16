//! Analog clock tab: the face, digital time and date, and the switches for
//! the desktop widget.

use chrono::Local;

use super::face::{self, FaceColors, FaceOptions};
use super::{
    ClockSettings, DesktopClockTheme, MIN_DESKTOP_OPACITY, desktop_is_open, set_desktop_opacity,
    settings_snapshot, toggle_desktop, update_settings,
};
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle, draw_label_button, label_button_width_for};

const TOOL_H: f32 = 28.0;
const TOOL_GAP: f32 = 6.0;
const DIGITAL_H: f32 = 66.0;
const CONTROL_MIN_SLIDER: f32 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClockAction {
    ToggleDesktop,
    ToggleSecond,
    ToggleSmooth,
    ToggleNumbers,
    ToggleDate,
    SetDesktopTheme(DesktopClockTheme),
    /// The opacity slider's region; dragging it reports `OpacitySlide`.
    OpacitySlider,
    /// Dragged to a fraction of the allowed range; `true` when released.
    OpacitySlide(f32, bool),
}

fn draw_button(
    p: &mut Painter,
    x: f32,
    y: f32,
    h: f32,
    label: &str,
    action: ClockAction,
    on: bool,
    hits: &mut Vec<HitRegion>,
) -> f32 {
    let theme = p.theme.clone();
    let style = TextStyle {
        size: 11.0,
        weight: if on { 600 } else { 400 },
        color: if on { theme.accent } else { theme.text },
        align: Align::Center,
        ..TextStyle::default()
    };
    let w = label_button_width_for(p, label, &style, 8.0, false);
    let r = RectF { x, y, w, h };
    p.round_rect(
        r,
        h / 2.0,
        crate::config::Rgba(
            theme.text.0,
            theme.text.1,
            theme.text.2,
            if on { 0x26 } else { 0x12 },
        ),
    );
    draw_label_button(p, r, label, &style);
    hits.push(HitRegion {
        rect: r,
        action: Action::Clock(action),
        drag: false,
    });
    w
}

fn slider_opacity(f: f32) -> f32 {
    MIN_DESKTOP_OPACITY + f.clamp(0.0, 1.0) * (1.0 - MIN_DESKTOP_OPACITY)
}

fn opacity_fraction(opacity: f32) -> f32 {
    ((opacity - MIN_DESKTOP_OPACITY) / (1.0 - MIN_DESKTOP_OPACITY)).clamp(0.0, 1.0)
}

const DIGITAL_GAP: f32 = 4.0;

/// Places the analog face and the digital time/date below it as one
/// group, centred in the content area below the controls. The circle
/// therefore sits a little above the content centre, balancing the
/// digital block underneath instead of leaving the group bottom-heavy.
/// The face shrinks when the area is short so the whole group still fits.
fn clock_layout(area: RectF, content_top: f32, digital_h: f32) -> (RectF, RectF) {
    let content = RectF {
        x: area.x,
        y: content_top,
        w: area.w,
        h: (area.y + area.h - content_top).max(0.0),
    };
    let digital_h = digital_h.max(0.0);
    let gap = if digital_h > 0.0 { DIGITAL_GAP } else { 0.0 };
    let face_side = (area.w - 24.0)
        .min(content.h - gap - digital_h)
        .clamp(44.0, 320.0);
    let group_h = face_side + gap + digital_h;
    let group_y = content.y + (content.h - group_h) / 2.0;
    let face = RectF {
        x: content.x + (content.w - face_side) / 2.0,
        y: group_y,
        w: face_side,
        h: face_side,
    };
    let digital = RectF {
        x: area.x,
        y: face.y + face.h + gap,
        w: area.w,
        h: digital_h,
    };
    (face, digital)
}

pub struct ClockPanel;

impl ClockPanel {
    pub fn new() -> Self {
        ClockPanel
    }

    fn draw_toolbar(
        &self,
        p: &mut Painter,
        area: RectF,
        settings: &ClockSettings,
        hits: &mut Vec<HitRegion>,
    ) {
        let mut x = area.x;
        let buttons = [
            (
                i18n::text(if desktop_is_open() {
                    key::CLOCK_DESKTOP_CLOSE
                } else {
                    key::CLOCK_DESKTOP_OPEN
                }),
                ClockAction::ToggleDesktop,
                desktop_is_open(),
            ),
            (
                i18n::text(key::CLOCK_SECOND),
                ClockAction::ToggleSecond,
                settings.second_hand,
            ),
            (
                i18n::text(key::CLOCK_SMOOTH),
                ClockAction::ToggleSmooth,
                settings.smooth,
            ),
            (
                i18n::text(key::CLOCK_NUMBERS),
                ClockAction::ToggleNumbers,
                settings.numbers,
            ),
            (
                i18n::text(key::CLOCK_DATE),
                ClockAction::ToggleDate,
                settings.date,
            ),
        ];
        for (label, action, on) in buttons {
            x += draw_button(p, x, area.y, area.h, label, action, on, hits) + 5.0;
        }
    }

    fn draw_theme_picker(
        &self,
        p: &mut Painter,
        area: RectF,
        settings: &ClockSettings,
        hits: &mut Vec<HitRegion>,
    ) -> f32 {
        let theme = p.theme.clone();
        let style = TextStyle {
            size: 11.0,
            color: theme.subtext,
            ..TextStyle::default()
        };
        let label = i18n::text(key::CLOCK_DESKTOP_THEME);
        let label_w = p.text_width(label, &style).ceil();
        p.text(
            label,
            RectF {
                x: area.x,
                y: area.y,
                w: label_w,
                h: area.h,
            },
            &style,
        );
        let mut x = area.x + label_w + 8.0;
        x += draw_button(
            p,
            x,
            area.y,
            area.h,
            i18n::text(key::CLOCK_DARK),
            ClockAction::SetDesktopTheme(DesktopClockTheme::Dark),
            settings.desktop_theme == DesktopClockTheme::Dark,
            hits,
        ) + 4.0;
        x += draw_button(
            p,
            x,
            area.y,
            area.h,
            i18n::text(key::CLOCK_LIGHT),
            ClockAction::SetDesktopTheme(DesktopClockTheme::Light),
            settings.desktop_theme == DesktopClockTheme::Light,
            hits,
        );
        x - area.x
    }

    fn draw_opacity(
        &self,
        p: &mut Painter,
        area: RectF,
        settings: &ClockSettings,
        hits: &mut Vec<HitRegion>,
    ) {
        let theme = p.theme.clone();
        let label_style = TextStyle {
            size: 11.0,
            color: theme.subtext,
            ..TextStyle::default()
        };
        let label = i18n::text(key::CLOCK_OPACITY);
        let label_w = p.text_width(label, &label_style).ceil();
        p.text(
            label,
            RectF {
                x: area.x,
                y: area.y,
                w: label_w,
                h: area.h,
            },
            &label_style,
        );

        let pct_style = TextStyle {
            size: 11.0,
            color: theme.text,
            align: Align::Right,
            mono: true,
            ..TextStyle::default()
        };
        let pct_w = p.text_width("100%", &pct_style).ceil().max(32.0);
        let pct = format!("{}%", (settings.desktop_opacity * 100.0).round() as i32);
        p.text(
            &pct,
            RectF {
                x: area.x + area.w - pct_w,
                y: area.y,
                w: pct_w,
                h: area.h,
            },
            &pct_style,
        );

        let x = area.x + label_w + 8.0;
        let w = (area.x + area.w - pct_w - 8.0 - x).max(20.0);
        let slider = RectF {
            x,
            y: area.y,
            w,
            h: area.h,
        };
        p.slider(
            slider,
            opacity_fraction(settings.desktop_opacity),
            theme.accent,
        );
        // A taller grab area than the visible bar, like Quick Controls.
        let grab = RectF {
            y: slider.y - 4.0,
            h: slider.h + 8.0,
            ..slider
        };
        hits.push(HitRegion {
            rect: grab,
            action: Action::Clock(ClockAction::OpacitySlider),
            drag: true,
        });
    }

    /// Draws the desktop-only controls and returns the height they took.
    fn draw_desktop_controls(
        &self,
        p: &mut Painter,
        area: RectF,
        settings: &ClockSettings,
        hits: &mut Vec<HitRegion>,
    ) -> f32 {
        let theme = p.theme.clone();
        let label_style = TextStyle {
            size: 11.0,
            color: theme.subtext,
            ..TextStyle::default()
        };
        let theme_w = p
            .text_width(i18n::text(key::CLOCK_DESKTOP_THEME), &label_style)
            .ceil()
            + 8.0
            + label_button_width_for(
                p,
                i18n::text(key::CLOCK_DARK),
                &TextStyle {
                    size: 11.0,
                    weight: if settings.desktop_theme == DesktopClockTheme::Dark {
                        600
                    } else {
                        400
                    },
                    ..TextStyle::default()
                },
                8.0,
                false,
            )
            + 4.0
            + label_button_width_for(
                p,
                i18n::text(key::CLOCK_LIGHT),
                &TextStyle {
                    size: 11.0,
                    weight: if settings.desktop_theme == DesktopClockTheme::Light {
                        600
                    } else {
                        400
                    },
                    ..TextStyle::default()
                },
                8.0,
                false,
            );
        let opacity_w = p
            .text_width(i18n::text(key::CLOCK_OPACITY), &label_style)
            .ceil()
            + 8.0
            + CONTROL_MIN_SLIDER
            + 8.0
            + p.text_width(
                "100%",
                &TextStyle {
                    size: 11.0,
                    mono: true,
                    ..TextStyle::default()
                },
            )
            .ceil()
            .max(32.0);

        if theme_w + 12.0 + opacity_w <= area.w {
            let used = self.draw_theme_picker(p, area, settings, hits);
            let x = area.x + used + 12.0;
            self.draw_opacity(
                p,
                RectF {
                    x,
                    w: area.x + area.w - x,
                    ..area
                },
                settings,
                hits,
            );
            TOOL_H
        } else {
            self.draw_theme_picker(p, area, settings, hits);
            self.draw_opacity(
                p,
                RectF {
                    y: area.y + TOOL_H + TOOL_GAP,
                    ..area
                },
                settings,
                hits,
            );
            TOOL_H * 2.0 + TOOL_GAP
        }
    }
}

impl Panel for ClockPanel {
    fn id(&self) -> PanelId {
        PanelId::Clock
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {}

    fn on_close(&mut self, _ctx: &mut Ctx) {}

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let settings = settings_snapshot();
        let now = Local::now();
        self.draw_toolbar(p, RectF { h: TOOL_H, ..area }, &settings, hits);
        let controls_y = area.y + TOOL_H + TOOL_GAP;
        let controls_h = self.draw_desktop_controls(
            p,
            RectF {
                y: controls_y,
                h: TOOL_H,
                ..area
            },
            &settings,
            hits,
        );

        let theme = p.theme.clone();
        let digital_h = DIGITAL_H.min(area.h * 0.28);
        let content_top = controls_y + controls_h + TOOL_GAP;
        let (face_rect, digital) = clock_layout(area, content_top, digital_h);

        face::draw_face(
            p,
            face_rect,
            &now,
            FaceOptions {
                numbers: settings.numbers,
                date: settings.date,
                second_hand: settings.second_hand,
                smooth: settings.smooth,
            },
            &FaceColors::from_theme(&theme),
        );

        let size = (digital_h * 0.40).clamp(15.0, 28.0);
        face::draw_digital(p, digital, &now, theme.text, size);
    }

    fn on_action(&mut self, action: &Action, _ctx: &mut Ctx) -> bool {
        let Action::Clock(action) = action else {
            return false;
        };
        match action {
            ClockAction::ToggleDesktop => toggle_desktop(),
            ClockAction::ToggleSecond => update_settings(|s| s.second_hand = !s.second_hand),
            ClockAction::ToggleSmooth => update_settings(|s| s.smooth = !s.smooth),
            ClockAction::ToggleNumbers => update_settings(|s| s.numbers = !s.numbers),
            ClockAction::ToggleDate => update_settings(|s| s.date = !s.date),
            ClockAction::SetDesktopTheme(theme) => update_settings(|s| s.desktop_theme = *theme),
            ClockAction::OpacitySlider => return false,
            ClockAction::OpacitySlide(f, done) => set_desktop_opacity(slider_opacity(*f), *done),
        }
        true
    }

    fn on_event(&mut self, _event: &AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }

    fn tick_ms(&self) -> Option<u32> {
        let settings = settings_snapshot();
        Some(if settings.smooth && settings.second_hand {
            50
        } else {
            200
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_group_is_centred_in_the_content_area() {
        // Tall, default, narrow and short windows, with the digital block
        // at different heights (text-size steps change it), and with no
        // digital block at all.
        for (area, content_top, digital_h) in [
            (
                RectF {
                    x: 16.0,
                    y: 48.0,
                    w: 1068.0,
                    h: 576.0,
                },
                116.0,
                66.0,
            ),
            (
                RectF {
                    x: 16.0,
                    y: 48.0,
                    w: 868.0,
                    h: 436.0,
                },
                116.0,
                66.0,
            ),
            (
                RectF {
                    x: 16.0,
                    y: 48.0,
                    w: 488.0,
                    h: 436.0,
                },
                150.0,
                56.0,
            ),
            (
                RectF {
                    x: 0.0,
                    y: 0.0,
                    w: 1200.0,
                    h: 800.0,
                },
                68.0,
                66.0,
            ),
            (
                RectF {
                    x: 16.0,
                    y: 48.0,
                    w: 868.0,
                    h: 300.0,
                },
                116.0,
                66.0,
            ),
            (
                RectF {
                    x: 16.0,
                    y: 48.0,
                    w: 868.0,
                    h: 436.0,
                },
                116.0,
                0.0,
            ),
        ] {
            let (face, digital) = clock_layout(area, content_top, digital_h);
            let content_cx = area.x + area.w / 2.0;
            let content_cy = content_top + (area.y + area.h - content_top) / 2.0;
            assert!(
                (face.x + face.w / 2.0 - content_cx).abs() < 0.01,
                "face centre x {} != content centre x {content_cx}",
                face.x + face.w / 2.0
            );
            // The group (face + gap + digital block) is centred, so with a
            // digital block the circle itself sits above the content centre.
            let group_top = face.y;
            let group_bottom = digital.y + digital.h;
            assert!(
                ((group_top + group_bottom) / 2.0 - content_cy).abs() < 0.01,
                "group centre y {} != content centre y {content_cy}",
                (group_top + group_bottom) / 2.0
            );
            if digital_h > 0.0 {
                assert!(
                    face.y + face.h / 2.0 < content_cy,
                    "face centre y {} should be above content centre y {content_cy}",
                    face.y + face.h / 2.0
                );
            } else {
                assert!((face.y + face.h / 2.0 - content_cy).abs() < 0.01);
            }
            assert!(face.w <= 320.0);
            // The group sits inside the content area, digital below face.
            assert!(face.y >= content_top - 0.01);
            assert!(digital.y >= face.y + face.h);
            assert!(digital.y + digital.h <= area.y + area.h + 0.01);
        }
    }

    #[test]
    fn picture_clock() {
        let mut panel = ClockPanel::new();
        crate::ui::painter::shot::tab(PanelId::Clock, |p, area, hits| panel.draw(p, area, hits));
    }
}
