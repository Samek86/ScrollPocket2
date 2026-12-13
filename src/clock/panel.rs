//! Analog clock tab: the face, digital time and date, and the switches for
//! the desktop widget.

use chrono::Local;

use super::face::{self, FaceColors, FaceOptions};
use super::{ClockSettings, desktop_is_open, settings_snapshot, toggle_desktop, update_settings};
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for,
};

const TOOL_H: f32 = 28.0;
const DIGITAL_H: f32 = 66.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockAction {
    ToggleDesktop,
    ToggleSecond,
    ToggleSmooth,
    ToggleNumbers,
    ToggleDate,
}

pub struct ClockPanel;

impl ClockPanel {
    pub fn new() -> Self {
        ClockPanel
    }

    fn draw_toolbar(&self, p: &mut Painter, area: RectF, settings: &ClockSettings, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mut x = area.x;
        let mut button = |p: &mut Painter, label: &str, action: ClockAction, on: bool| {
            let style = TextStyle {
                size: 11.0,
                weight: if on { 600 } else { 400 },
                color: if on { theme.accent } else { theme.text },
                align: Align::Center,
                ..TextStyle::default()
            };
            let w = label_button_width_for(p, label, &style, 8.0, false);
            let r = RectF { x, y: area.y, w, h: area.h };
            p.round_rect(r, area.h / 2.0, crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, if on { 0x26 } else { 0x12 }));
            draw_label_button(p, r, label, &style);
            hits.push(HitRegion { rect: r, action: Action::Clock(action), drag: false });
            x += w + 5.0;
        };
        button(
            p,
            i18n::text(if desktop_is_open() { key::CLOCK_DESKTOP_CLOSE } else { key::CLOCK_DESKTOP_OPEN }),
            ClockAction::ToggleDesktop,
            desktop_is_open(),
        );
        button(p, i18n::text(key::CLOCK_SECOND), ClockAction::ToggleSecond, settings.second_hand);
        button(p, i18n::text(key::CLOCK_SMOOTH), ClockAction::ToggleSmooth, settings.smooth);
        button(p, i18n::text(key::CLOCK_NUMBERS), ClockAction::ToggleNumbers, settings.numbers);
        button(p, i18n::text(key::CLOCK_DATE), ClockAction::ToggleDate, settings.date);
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

        let theme = p.theme.clone();
        let digital_h = DIGITAL_H.min(area.h * 0.28);
        let face_side = (area.w - 24.0)
            .min(area.h - TOOL_H - digital_h - 20.0)
            .clamp(44.0, 320.0);
        let face_rect = RectF {
            x: area.x + (area.w - face_side) / 2.0,
            y: area.y + TOOL_H + 6.0,
            w: face_side,
            h: face_side,
        };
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

        let digital = RectF {
            x: area.x,
            y: face_rect.y + face_rect.h + 4.0,
            w: area.w,
            h: digital_h,
        };
        let size = (digital_h * 0.40).clamp(15.0, 28.0);
        face::draw_digital(p, digital, &now, theme.text, size);
    }

    fn on_action(&mut self, action: &Action, _ctx: &mut Ctx) -> bool {
        let Action::Clock(action) = action else { return false };
        match action {
            ClockAction::ToggleDesktop => toggle_desktop(),
            ClockAction::ToggleSecond => update_settings(|s| s.second_hand = !s.second_hand),
            ClockAction::ToggleSmooth => update_settings(|s| s.smooth = !s.smooth),
            ClockAction::ToggleNumbers => update_settings(|s| s.numbers = !s.numbers),
            ClockAction::ToggleDate => update_settings(|s| s.date = !s.date),
        }
        true
    }

    fn on_event(&mut self, _event: &AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }

    fn tick_ms(&self) -> Option<u32> {
        let settings = settings_snapshot();
        Some(if settings.smooth && settings.second_hand { 50 } else { 200 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_clock() {
        let mut panel = ClockPanel::new();
        crate::ui::painter::shot::tab(PanelId::Clock, |p, area, hits| panel.draw(p, area, hits));
    }
}
