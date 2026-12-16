//! Clickable regions recorded while drawing, and hit testing (pure).

use crate::layout::RectF;
use crate::panels::PanelId;

/// Something the user can do by clicking. Panel tasks add their own variants.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    SelectTab(PanelId),
    /// Open the Settings window from the tab strip's gear.
    OpenSettings,
    /// The tab strip's arrows: -1 left, +1 right.
    ScrollTabs(i32),
    Task(crate::taskmgr::panel::TaskAction),
    Clip(crate::clipboard::panel::ClipAction),
    Ctl(crate::controls::panel::CtlAction),
    Cal(crate::calendar::panel::CalAction),
    Note(crate::notes::panel::NoteAction),
    Sticky(crate::sticky::panel::StickyAction),
    TextTemplate(crate::texttemplate::panel::TextTemplateAction),
    Todo(crate::todo::panel::TodoAction),
    Timer(crate::timer::panel::TimerAction),
    Clock(crate::clock::panel::ClockAction),
    Weather(crate::weather::panel::WeatherAction),
    Train(crate::train::panel::TrainAction),
    Tool(crate::tools::panel::ToolAction),
    Shelf(crate::shelf::panel::ShelfAction),
    Fav(crate::favorites::panel::FavAction),
    Capture(crate::capture::panel::CaptureAction),
    Update(UpdateAction),
}

/// The update prompt card's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateAction {
    Install,
    Later,
    Skip,
    ReleaseNotes,
    /// Clicks outside the card: swallowed, nothing happens.
    Block,
}

/// A clickable rectangle (DIPs, relative to the island content) and what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct HitRegion {
    pub rect: RectF,
    pub action: Action,
    /// The region can start a drag (clipboard drag-out).
    pub drag: bool,
}

/// What a drag on a `drag` region reports at fraction `f` across it;
/// `done` on release.
pub fn drag_action(base: &Action, f: f32, done: bool) -> Action {
    use crate::clock::panel::ClockAction;
    use crate::controls::panel::CtlAction;
    match base {
        Action::Ctl(CtlAction::Slider(s)) => Action::Ctl(CtlAction::Slide(*s, f, done)),
        Action::Clock(ClockAction::OpacitySlider) => {
            Action::Clock(ClockAction::OpacitySlide(f, done))
        }
        _ => base.clone(),
    }
}

/// What holding and moving a region does instead of its click: dragging
/// something out of the island.
pub fn drag_out(a: &Action) -> Option<Action> {
    use crate::clipboard::panel::ClipAction;
    use crate::shelf::panel::ShelfAction;
    match a {
        Action::Clip(ClipAction::Copy(id)) => Some(Action::Clip(ClipAction::DragStart(*id))),
        Action::Shelf(ShelfAction::All) => Some(Action::Shelf(ShelfAction::DragAll)),
        Action::Shelf(ShelfAction::Selected) => Some(Action::Shelf(ShelfAction::DragSelected)),
        _ => None,
    }
}

/// The region under a point; the last drawn (topmost) wins.
pub fn hit_test(regions: &[HitRegion], x: f32, y: f32) -> Option<&HitRegion> {
    regions.iter().rev().find(|r| r.rect.contains(x, y))
}

/// Keeps panel hits inside the area they were drawn in. `from` is the first
/// hit added by the panel; earlier hits (the tab strip) are left alone.
pub fn clip_hits(hits: &mut Vec<HitRegion>, from: usize, clip: RectF) {
    let tail = hits.split_off(from);
    hits.extend(tail.into_iter().filter_map(|mut hit| {
        let left = hit.rect.x.max(clip.x);
        let top = hit.rect.y.max(clip.y);
        let right = (hit.rect.x + hit.rect.w).min(clip.x + clip.w);
        let bottom = (hit.rect.y + hit.rect.h).min(clip.y + clip.h);
        if right <= left || bottom <= top {
            return None;
        }
        hit.rect = RectF {
            x: left,
            y: top,
            w: right - left,
            h: bottom - top,
        };
        Some(hit)
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::RectF;
    use crate::panels::PanelId;

    fn region(x: f32, id: PanelId) -> HitRegion {
        HitRegion {
            rect: RectF {
                x,
                y: 0.0,
                w: 10.0,
                h: 10.0,
            },
            action: Action::SelectTab(id),
            drag: false,
        }
    }

    #[test]
    fn hit_test_last_drawn_wins_and_misses_return_none() {
        let regions = [
            region(0.0, PanelId::Calendar),
            region(5.0, PanelId::Clipboard),
        ];
        assert_eq!(
            hit_test(&regions, 7.0, 5.0).unwrap().action,
            Action::SelectTab(PanelId::Clipboard)
        );
        assert_eq!(
            hit_test(&regions, 2.0, 5.0).unwrap().action,
            Action::SelectTab(PanelId::Calendar)
        );
        assert!(hit_test(&regions, 50.0, 5.0).is_none());
    }

    #[test]
    fn panel_hits_are_clipped_to_the_area_they_were_drawn_in() {
        let tab = region(0.0, PanelId::Calendar);
        let mut hits = vec![
            tab.clone(),
            HitRegion {
                rect: RectF {
                    x: 5.0,
                    y: 30.0,
                    w: 20.0,
                    h: 30.0,
                },
                action: Action::OpenSettings,
                drag: false,
            },
            HitRegion {
                rect: RectF {
                    x: 5.0,
                    y: 0.0,
                    w: 20.0,
                    h: 20.0,
                },
                action: Action::ScrollTabs(1),
                drag: false,
            },
        ];
        clip_hits(
            &mut hits,
            1,
            RectF {
                x: 0.0,
                y: 40.0,
                w: 100.0,
                h: 100.0,
            },
        );
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0], tab);
        assert_eq!(hits[1].action, Action::OpenSettings);
        assert_eq!(
            hits[1].rect,
            RectF {
                x: 5.0,
                y: 40.0,
                w: 20.0,
                h: 20.0,
            }
        );
    }

    #[test]
    fn dragging_a_control_slider_reports_that_slider_not_a_seek() {
        use crate::controls::panel::{CtlAction, Slider};
        let vol = Action::Ctl(CtlAction::Slider(Slider::Volume));
        assert_eq!(
            drag_action(&vol, 0.4, false),
            Action::Ctl(CtlAction::Slide(Slider::Volume, 0.4, false))
        );
        assert_eq!(
            drag_action(&vol, 0.7, true),
            Action::Ctl(CtlAction::Slide(Slider::Volume, 0.7, true))
        );
    }

    #[test]
    fn dragging_the_clock_opacity_slider_reports_a_clock_slide() {
        use crate::clock::panel::ClockAction;
        let slider = Action::Clock(ClockAction::OpacitySlider);
        assert_eq!(
            drag_action(&slider, 0.4, false),
            Action::Clock(ClockAction::OpacitySlide(0.4, false))
        );
        assert_eq!(
            drag_action(&slider, 0.7, true),
            Action::Clock(ClockAction::OpacitySlide(0.7, true))
        );
    }
}
