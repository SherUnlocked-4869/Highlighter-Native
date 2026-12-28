//! Coordinates are client pixels of this frozen bitmap, even on a monitor
//! whose virtual-desktop origin is negative. Only chrome is scaled.
use super::*;

fn contains(a: Area, (x, y): Pt, gap: i32) -> bool {
    x >= a.x - gap && x < a.x + a.w + gap && y >= a.y - gap && y < a.y + a.h + gap
}

// The endpoint may be right against a display edge. Use the exact segment,
// not its entire bounding box, to keep a diagonal readable near a corner.
pub(super) fn crosses(a: Area, start: Pt, end: Pt) -> bool {
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for (x, y, left, right) in [
        (start.0, end.0, a.x, a.x + a.w),
        (start.1, end.1, a.y, a.y + a.h),
    ] {
        if x == y {
            if x < left || x > right {
                return false;
            }
        } else {
            let begin = f64::from(left - x) / f64::from(y - x);
            let finish = f64::from(right - x) / f64::from(y - x);
            lo = lo.max(begin.min(finish));
            hi = hi.min(begin.max(finish));
        }
    }
    lo <= hi
}

impl Canvas {
    // The entire dock is stationary while the pointer moves. Reuse the
    // history row if possible, including on wrapped high-DPI toolbars.
    pub(in crate::surface::editor::toolbar) fn probe_panel(&self) -> Option<Panel> {
        let state = self.editor.sampling?;
        if !self.editing
            || self.pinned
            || self.editor.hide_tools
            || self.editor.reedit.is_some()
            || self.editor.whiteboard
        {
            return None;
        }
        let dpi = self.toolbar_dpi();
        let s = |v| px(v, dpi);
        let bar = self.strip().outer;
        let [toggle, hint] = self.history_bounds();
        let gap = s(5);
        let h = s(25);
        let row = toggle.map_or(bar.y - gap - h, |a| a.y);
        let other = if row < bar.y {
            bar.y + bar.h + gap
        } else {
            bar.y - gap - h
        };
        let start = toggle.map_or(bar.x, |a| a.x + a.w + gap);
        let (ideal, min) = match state.mode {
            probe::Mode::Single => (s(406), s(112)),
            probe::Mode::Contrast => (s(434), s(244)),
            probe::Mode::Distance => (s(410), s(128)),
        };
        let mut rows = [(row, start), (other, bar.x)];
        if state.flip {
            rows.reverse();
        }
        for (y, x) in rows {
            if y < 0 || y + h > self.screen.h {
                continue;
            }
            let left = if y == row { start } else { gap };
            let aligned = bar.x + bar.w - left;
            let width = if aligned >= s(376) {
                ideal.min(aligned)
            } else {
                ideal
            };
            let w = width.min(self.screen.w - gap - left);
            if w < min {
                continue;
            }
            let right = self.screen.w - gap - w;
            let x = if state.flip { bar.x + bar.w - w } else { x };
            let area = Area {
                x: x.clamp(left, right),
                y,
                w,
                h,
            };
            if !overlaps(area, bar)
                && ![toggle, hint]
                    .into_iter()
                    .flatten()
                    .any(|a| overlaps(area, a))
            {
                return Some(Panel { area, state, dpi });
            }
        }
        None
    }

    pub(super) fn readout(&self, dock: Option<&Panel>) -> Option<Readout> {
        let state = self.editor.sampling?;
        let (at, _) = state.current.or(state.first)?;
        if self.editor.hide_tools || !self.editing || self.pinned {
            return None;
        }
        let dpi = self.toolbar_dpi();
        let s = |v| px(v, dpi);
        let [toggle, hint] = self.history_bounds();
        let obstacles = [Some(self.strip().outer), toggle, hint, dock.map(|p| p.area)];
        let distance = state.mode == probe::Mode::Distance;
        let lens = distance && !state.locked && !self.editor.marked() && state.current.is_some();
        let (width, height) = match state.mode {
            probe::Mode::Single => (186, 58),
            probe::Mode::Contrast if state.colors().is_some() => (264, 84),
            probe::Mode::Contrast => (202, 58),
            probe::Mode::Distance => (220, 86),
        };
        let gap = s(18);
        let margin = s(5);
        let (x, y) = at;
        let first = state.first.map(|a| a.0).filter(|&a| a != at);
        // Prefer the right of the pointer. Tab reverses the preference.
        // With little room defer the magnifier, never the measurements.
        let mut pick = None;
        for (zoom, compact) in [(lens, false), (lens, true), (false, false)] {
            let (w, h) = if zoom && compact {
                (s(width + 78), s(86))
            } else if zoom {
                (s(width + 102), s(110))
            } else {
                (s(width).min(self.screen.w - margin * 2), s(height))
            };
            if w < s(130) || w + margin * 2 > self.screen.w || h + margin * 2 > self.screen.h {
                continue;
            }
            let right = x + gap;
            let left = x - gap - w;
            let above = y - gap - h;
            let below = y + gap;
            let mut choices = [
                (right, below),
                (right, above),
                (x - w / 2, below),
                (right, y - h / 2),
                (left, below),
                (x - w / 2, above),
                (left, y - h / 2),
                (left, above),
            ];
            if state.flip {
                choices.reverse();
            }
            let mut consider = |index, cx: i32, cy: i32| {
                let a = Area {
                    x: cx.clamp(margin, self.screen.w - w - margin),
                    y: cy.clamp(margin, self.screen.h - h - margin),
                    w,
                    h,
                };
                if contains(a, at, 7) {
                    return;
                }
                let dx = (a.x - x).max(x - a.x - w);
                let dy = (a.y - y).max(y - a.y - h);
                let detour = (dx.max(dy) - gap).max(0);
                let padded = Area {
                    x: a.x - margin,
                    y: a.y - margin,
                    w: w + margin * 2,
                    h: h + margin * 2,
                };
                let score = (
                    obstacles.into_iter().flatten().any(|o| overlaps(a, o)),
                    // If a wrapped strip blocks the entire edge, prefer the
                    // nearest clear space across it to drawing under a button.
                    (detour - h).max(0),
                    first.is_some_and(|p| contains(a, p, 7)),
                    distance && first.is_some_and(|p| crosses(a, p, at)),
                    detour > 0,
                    !zoom,
                    obstacles.into_iter().flatten().any(|o| overlaps(padded, o)),
                    detour,
                    compact,
                    a.x != cx || a.y != cy,
                    index,
                );
                if pick.as_ref().is_none_or(|(rank, _)| score < *rank) {
                    pick = Some((
                        score,
                        Readout {
                            area: a,
                            state,
                            dpi,
                            zoom,
                        },
                    ));
                }
            };
            for (index, (cx, cy)) in choices.into_iter().enumerate() {
                consider(index, cx, cy);
            }
            // A card in a corner may be blocked by a toolbar on one side
            // and the measured diagonal on the other. Slide along the edge
            // of the obstacle, then try a short offset away from the line.
            for o in obstacles.into_iter().flatten() {
                for ox in [o.x - w - margin, o.x + o.w + margin] {
                    consider(8, ox, y - h / 2);
                }
                for oy in [o.y - h - margin, o.y + o.h + margin] {
                    consider(9, x - w / 2, oy);
                }
            }
            if distance && first.is_some() {
                for offset in [h / 2, h] {
                    consider(10, x - w / 2, above - offset);
                    consider(10, x - w / 2, below + offset);
                    consider(10, left - offset, y - h / 2);
                    consider(10, right + offset, y - h / 2);
                    for o in obstacles.into_iter().flatten() {
                        for cy in [o.y - h - margin, o.y + o.h + margin] {
                            consider(11, left - offset, cy);
                            consider(11, right + offset, cy);
                        }
                    }
                }
            }
            if !zoom
                || pick
                    .as_ref()
                    .is_some_and(|(s, _)| matches!(s, (false, 0, false, false, false, ..)))
            {
                break;
            }
        }
        pick.map(|(_, r)| r)
    }
}
