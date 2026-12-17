//! Ink on a pinned capture: the strokes are kept normalised to the picture,
//! drawn while the pen is on, and baked into the PNG when it goes off.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Foundation::HWND;

use crate::layout::RectF;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stroke {
    /// Points in picture coordinates, 0..=1 from the top left.
    pub points: Vec<(f32, f32)>,
}

#[derive(Default)]
struct State {
    on: bool,
    view: RectF,
    image_px: (u32, u32),
    strokes: Vec<Stroke>,
    current: Option<Stroke>,
    /// Picture-coordinate bounds drawn since the last repaint, as
    /// (min_u, min_v, max_u, max_v). Mouse moves between two repaints
    /// accumulate into one union, so only that patch is redrawn.
    dirty: Option<(f32, f32, f32, f32)>,
}

thread_local! {
    static STATES: RefCell<HashMap<isize, State>> = RefCell::new(HashMap::new());
}

fn key(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

fn with<R>(hwnd: HWND, f: impl FnOnce(&mut State) -> R) -> R {
    STATES.with(|states| f(states.borrow_mut().entry(key(hwnd)).or_default()))
}

pub fn set_view(hwnd: HWND, view: RectF, image_px: (u32, u32)) {
    with(hwnd, |state| {
        state.view = view;
        state.image_px = image_px;
    });
}

pub fn is_on(hwnd: HWND) -> bool {
    STATES.with(|states| states.borrow().get(&key(hwnd)).is_some_and(|s| s.on))
}

pub fn set_on(hwnd: HWND, on: bool) {
    with(hwnd, |state| {
        state.on = on;
        if !on {
            state.current = None;
        }
    });
}

/// A point in picture coordinates when it is inside the shown picture.
pub fn point_at(hwnd: HWND, x: f32, y: f32) -> Option<(f32, f32)> {
    STATES.with(|states| {
        let states = states.borrow();
        let state = states.get(&key(hwnd))?;
        if !state.on || !state.view.contains(x, y) || state.view.w <= 0.0 || state.view.h <= 0.0 {
            return None;
        }
        Some(
            (
                ((x - state.view.x) / state.view.w).clamp(0.0, 1.0),
                ((y - state.view.y) / state.view.h).clamp(0.0, 1.0),
            ),
        )
    })
}

fn mark_dirty(state: &mut State, from: (f32, f32), to: (f32, f32)) {
    let bounds = (
        from.0.min(to.0),
        from.1.min(to.1),
        from.0.max(to.0),
        from.1.max(to.1),
    );
    state.dirty = Some(match state.dirty {
        Some(d) => (
            d.0.min(bounds.0),
            d.1.min(bounds.1),
            d.2.max(bounds.2),
            d.3.max(bounds.3),
        ),
        None => bounds,
    });
}

pub fn start(hwnd: HWND, at: (f32, f32)) {
    with(hwnd, |state| {
        if state.on {
            state.current = Some(Stroke { points: vec![at] });
            mark_dirty(state, at, at);
        }
    });
}

pub fn push(hwnd: HWND, at: (f32, f32)) {
    with(hwnd, |state| {
        // A pixel of movement is enough; the mouse sends many more.
        let last = state
            .current
            .as_ref()
            .and_then(|stroke| stroke.points.last().copied());
        let Some(last) = last else {
            if let Some(stroke) = state.current.as_mut() {
                stroke.points.push(at);
                mark_dirty(state, at, at);
            }
            return;
        };
        if (last.0 - at.0).abs() > 0.0005 || (last.1 - at.1).abs() > 0.0005 {
            if let Some(stroke) = state.current.as_mut() {
                stroke.points.push(at);
            }
            mark_dirty(state, last, at);
        }
    });
}

/// The picture-coordinate bounds drawn since the last repaint, taken so
/// the next repaint starts clean. `None` when nothing new was drawn.
pub fn take_dirty(hwnd: HWND) -> Option<(f32, f32, f32, f32)> {
    with(hwnd, |state| state.dirty.take())
}

pub fn end(hwnd: HWND) {
    with(hwnd, |state| {
        if let Some(stroke) = state.current.take() {
            state.strokes.push(stroke);
        }
    });
}

pub fn drawing(hwnd: HWND) -> bool {
    STATES.with(|states| {
        states
            .borrow()
            .get(&key(hwnd))
            .is_some_and(|state| state.current.is_some())
    })
}

/// Committed strokes plus the one under the pointer.
pub fn strokes(hwnd: HWND) -> Vec<Stroke> {
    STATES.with(|states| {
        let states = states.borrow();
        let Some(state) = states.get(&key(hwnd)) else {
            return Vec::new();
        };
        let mut strokes = state.strokes.clone();
        if let Some(current) = &state.current {
            strokes.push(current.clone());
        }
        strokes
    })
}

pub fn committed(hwnd: HWND) -> Vec<Stroke> {
    STATES.with(|states| {
        states
            .borrow()
            .get(&key(hwnd))
            .map(|state| state.strokes.clone())
            .unwrap_or_default()
    })
}

pub fn has_strokes(hwnd: HWND) -> bool {
    STATES.with(|states| {
        states
            .borrow()
            .get(&key(hwnd))
            .is_some_and(|state| !state.strokes.is_empty() || state.current.is_some())
    })
}

pub fn clear(hwnd: HWND) {
    with(hwnd, |state| {
        state.strokes.clear();
        state.current = None;
        state.dirty = None;
    });
}

pub fn remove(hwnd: HWND) {
    STATES.with(|states| {
        states.borrow_mut().remove(&key(hwnd));
    });
}

/// Paints the strokes into premultiplied BGRA pixels, once per stroke so
/// overlapping segments do not darken one another. `width` is in pixels.
pub fn rasterize(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    strokes: &[Stroke],
    stroke_width: f32,
    colour: [u8; 4],
) {
    if width == 0 || height == 0 || pixels.len() < (width as usize) * (height as usize) * 4 {
        return;
    }
    let radius = (stroke_width / 2.0).max(0.5);
    for stroke in strokes {
        if stroke.points.is_empty() {
            continue;
        }
        let points: Vec<(f32, f32)> = stroke
            .points
            .iter()
            .map(|(u, v)| {
                (
                    u.clamp(0.0, 1.0) * (width.saturating_sub(1)) as f32,
                    v.clamp(0.0, 1.0) * (height.saturating_sub(1)) as f32,
                )
            })
            .collect();
        let (mut min_x, mut min_y) = (f32::MAX, f32::MAX);
        let (mut max_x, mut max_y) = (f32::MIN, f32::MIN);
        for &(x, y) in &points {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        let left = (min_x - radius - 1.0).floor().max(0.0) as u32;
        let top = (min_y - radius - 1.0).floor().max(0.0) as u32;
        let right = ((max_x + radius + 1.0).ceil() as u32).min(width);
        let bottom = ((max_y + radius + 1.0).ceil() as u32).min(height);
        if left >= right || top >= bottom {
            continue;
        }
        let (bw, bh) = ((right - left) as usize, (bottom - top) as usize);
        let mut mask = vec![0.0f32; bw * bh];
        let segments: Vec<[(f32, f32); 2]> = if points.len() == 1 {
            vec![[points[0], points[0]]]
        } else {
            points.windows(2).map(|pair| [pair[0], pair[1]]).collect()
        };
        for [a, b] in segments {
            for y in top..bottom {
                for x in left..right {
                    let d = distance_to_segment(
                        x as f32 + 0.5,
                        y as f32 + 0.5,
                        a.0,
                        a.1,
                        b.0,
                        b.1,
                    );
                    let coverage = (radius - d + 0.5).clamp(0.0, 1.0);
                    let at = ((y - top) as usize) * bw + (x - left) as usize;
                    mask[at] = mask[at].max(coverage);
                }
            }
        }
        for y in top..bottom {
            for x in left..right {
                let coverage = mask[((y - top) as usize) * bw + (x - left) as usize];
                if coverage <= 0.0 {
                    continue;
                }
                let alpha = colour[3] as f32 / 255.0 * coverage;
                let inv = 1.0 - alpha;
                let at = ((y * width + x) * 4) as usize;
                for channel in 0..3 {
                    pixels[at + channel] =
                        (colour[channel] as f32 * alpha + pixels[at + channel] as f32 * inv)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                }
                pixels[at + 3] =
                    (colour[3] as f32 * alpha + pixels[at + 3] as f32 * inv)
                        .round()
                        .clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn distance_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    if len2 <= f32::EPSILON {
        return (px - ax).hypot(py - ay);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0);
    (px - (ax + t * dx)).hypot(py - (ay + t * dy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stroke_paints_only_along_its_path() {
        let (w, h) = (20, 20);
        let mut pixels = vec![255u8; (w * h * 4) as usize];
        let stroke = Stroke {
            points: vec![(0.1, 0.1), (0.8, 0.1)],
        };
        rasterize(&mut pixels, w, h, &[stroke], 3.0, [0, 0, 255, 255]);
        let at = |x: u32, y: u32| ((y * w + x) * 4) as usize;
        assert_eq!(&pixels[at(10, 2)..at(10, 2) + 4], &[0, 0, 255, 255]);
        assert_eq!(&pixels[at(10, 10)..at(10, 10) + 4], &[255, 255, 255, 255]);
        assert_eq!(&pixels[at(1, 15)..at(1, 15) + 4], &[255, 255, 255, 255]);
    }

    #[test]
    fn dirty_bounds_cover_every_segment_since_the_last_repaint() {
        let mut state = State::default();
        mark_dirty(&mut state, (0.2, 0.3), (0.2, 0.3));
        mark_dirty(&mut state, (0.2, 0.3), (0.5, 0.1));
        mark_dirty(&mut state, (0.5, 0.1), (0.4, 0.8));
        assert_eq!(state.dirty, Some((0.2, 0.1, 0.5, 0.8)));
    }

    #[test]
    fn a_single_tap_leaves_a_dot() {
        let mut pixels = vec![0u8; 10 * 10 * 4];
        let stroke = Stroke {
            points: vec![(0.5, 0.5)],
        };
        rasterize(&mut pixels, 10, 10, &[stroke], 4.0, [0, 0, 255, 255]);
        let centre = (5 * 10 + 5) * 4;
        assert_eq!(&pixels[centre..centre + 4], &[0, 0, 255, 255]);
    }
}