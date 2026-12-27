//! Transient page seams are client decorations, never part of the source DIB.
use super::*;
use std::time::{Duration, Instant};
pub(super) const TIMER: usize = 0x4c52;
const TTL: Duration = Duration::from_millis(950);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Mark {
    horizontal: bool,
    at: i32,
    until: Instant,
}

impl Mark {
    pub(super) fn page(horizontal: bool, page: i32, from: i32, to: i32) -> Option<Self> {
        let delta = to - from;
        let step = delta.abs();
        if step == 0 || step >= page {
            return None;
        }
        Some(Self {
            horizontal,
            at: if delta > 0 { page - step } else { step },
            until: Instant::now() + TTL,
        })
    }
}

pub(super) fn clear(hwnd: HWND) {
    unsafe {
        KillTimer(hwnd, TIMER);
    }
    let mut dirty = false;
    update(hwnd, |c| {
        if let Some(view) = &mut c.editor.pin.long {
            dirty = view.marker.take().is_some();
        }
    });
    if dirty {
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
}

pub(super) fn schedule(hwnd: HWND, mark: Option<Mark>) {
    unsafe {
        KillTimer(hwnd, TIMER);
        if let Some(mark) = mark {
            let delay = mark
                .until
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            if SetTimer(hwnd, TIMER, delay, None) == 0 {
                clear(hwnd);
            }
        }
    }
}

pub(super) fn expire(hwnd: HWND) {
    let current = CANVASES.with_borrow(|all| all.get(&hwnd)?.editor.pin.long.as_ref()?.marker);
    // A queued WM_TIMER can still belong to a previous page.
    if current.is_some_and(|m| m.until > Instant::now()) {
        schedule(hwnd, current);
    } else {
        clear(hwnd);
    }
}

fn edges(view: &View, window: Area, mark: Mark) -> Option<[RECT; 2]> {
    let cross = length(!mark.horizontal, window);
    let last = cross
        - view
            .bar(window, mark.horizontal)
            .map_or(0, |bar| bar.thickness);
    let width = ratio(14, view.dpi, 96).min((last - 6) / 3);
    if width < 3 {
        return None;
    }
    let half = ratio(2, view.dpi, 96).max(2);
    let end = length(mark.horizontal, window)
        - view
            .bar(window, !mark.horizontal)
            .map_or(0, |bar| bar.thickness);
    if mark.at <= 0 || mark.at >= end {
        return None;
    }
    let a = (mark.at - half).max(0);
    let b = (mark.at + half + 1).min(end);
    Some([2, last - width - 2].map(|start| {
        if mark.horizontal {
            RECT {
                left: a,
                right: b,
                top: start,
                bottom: start + width,
            }
        } else {
            RECT {
                top: a,
                bottom: b,
                left: start,
                right: start + width,
            }
        }
    }))
}

pub(super) fn paint(view: &View, window: Area, dc: HDC, tones: Tones) {
    let Some(mark) = view.marker.filter(|m| m.until > Instant::now()) else {
        return;
    };
    let Some(edges) = edges(view, window, mark) else {
        return;
    };
    unsafe {
        let brush = GetStockObject(DC_BRUSH);
        for rect in edges {
            let old = SetDCBrushColor(dc, colorref(tones.primary));
            FillRect(dc, &rect, brush);
            SetDCBrushColor(dc, colorref(tones.on_primary));
            FrameRect(dc, &rect, brush);
            SetDCBrushColor(dc, old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_seam_is_visible_against_both_accent_extremes_and_leaves_the_middle_clear() {
        let window = Area {
            x: -1200,
            y: 0,
            w: 800,
            h: 600,
        };
        let image = Area {
            x: 0,
            y: 0,
            w: 800,
            h: 1600,
        };
        let target = Canvas::allocate_dib(window, BitmapSource::Fill(125)).unwrap();
        let mut view = View::reader(image, window, None, 144);
        for accent in [0xffffff, 0x000000, 0x2746ba] {
            let t = Tones::resolve(true, accent);
            let mark = Mark::page(false, window.h, 0, 520).unwrap();
            view.marker = Some(mark);
            paint(&view, window, target.dc, t);
            for r in edges(&view, window, mark).unwrap() {
                let pixel = |dx| unsafe { GetPixel(target.dc, r.left + dx, mark.at) };
                assert_eq!(pixel(0), colorref(t.on_primary));
                assert_eq!(pixel(2), colorref(t.primary));
            }
            assert_eq!(unsafe { GetPixel(target.dc, 400, mark.at) }, 0x7d7d7d);
        }
    }
    #[test]
    fn page_seam_uses_displacement_not_default_step() {
        assert_eq!(Mark::page(false, 800, 0, 700).unwrap().at, 100);
        assert_eq!(Mark::page(false, 800, 700, 920).unwrap().at, 580);
        assert_eq!(Mark::page(false, 800, 220, 0).unwrap().at, 220);
        assert!(Mark::page(true, 800, 920, 920).is_none());
        assert!(Mark::page(true, 800, 0, 800).is_none());
    }
    #[test]
    fn horizontal_and_vertical_keys_keep_clear_of_scrollbars_and_reset_at_limits() {
        let window = Area {
            x: -1200,
            y: 100,
            w: 800,
            h: 800,
        };
        for horizontal in [false, true] {
            let image = Area {
                x: 0,
                y: 0,
                w: if horizontal { 1720 } else { 800 },
                h: if horizontal { 800 } else { 1720 },
            };
            for dpi in [96, 144, 192] {
                let mut view = View::reader(image, window, None, dpi);
                assert_eq!(key(&mut view, window, VK_SPACE, false), Some(true));
                let mark = view.marker.unwrap();
                assert_eq!(mark.at, 100);
                let bars = view.bar(window, horizontal).unwrap().thickness;
                for r in edges(&view, window, mark).unwrap() {
                    assert!(if horizontal { r.bottom } else { r.right } <= 800 - bars);
                }
                key(&mut view, window, VK_NEXT, false);
                assert_eq!(view.marker.unwrap().at, 580);
                key(&mut view, window, VK_NEXT, false);
                assert!(view.marker.is_none());
                key(&mut view, window, VK_SPACE, true);
                assert_eq!(view.marker.unwrap().at, 700);
                key(&mut view, window, VK_PRIOR, false);
                assert_eq!(view.marker.unwrap().at, 220);
                assert!(view.interrupt());
                assert!(!view.interrupt());
                assert!(view.marker.is_none());
            }
        }
    }
}
