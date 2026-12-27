//! Shared physical bounds for native controls and the offscreen review.
use super::*;

// At narrow widths put the two export actions in a separate row.
fn action_layout(width: i32, d: i32) -> (i32, i32) {
    let gap = scale(10, d);
    let cols = if width < scale(4 * 166, d) + 3 * gap {
        2
    } else {
        4
    };
    let button = ((width - gap * (cols - 1)) / cols).max(1);
    let button = if cols == 2 {
        button
    } else {
        button.min(scale(180, d))
    };
    (cols, button)
}

#[test]
fn selection_and_full_export_controls_fit_narrow_and_wide_dialogs() {
    for d in [96, 120, 144, 168, 192, 240, 480] {
        for logical in [346, 460, 660, 690, 697, 890, 1600] {
            let width = scale(logical, d);
            let (cols, button) = action_layout(width, d);
            assert_eq!(cols, if logical < 694 { 2 } else { 4 });
            assert!(button >= scale(164, d));
            assert!(button * cols + (cols - 1) * scale(10, d) <= width);
        }
    }
}

// Reserve a legible source excerpt before splitting the row into buttons.
// With three equal buttons computed first, the excerpt could end up 0 px wide.
struct CheckRow {
    button: i32,
    sample_offset: i32,
    extra_height: i32,
}

fn check_layout(width: i32, d: i32, samples: bool) -> CheckRow {
    let gap = scale(10, d);
    let minimum = scale(128, d);
    let inline = samples && width >= 3 * (scale(112, d) + gap) + minimum;
    let available = width - 2 * gap - if inline { minimum + gap } else { 0 };
    let button = (available / 3).min(scale(132, d)).max(1);
    CheckRow {
        button,
        sample_offset: if inline { 3 * (button + gap) } else { 0 },
        extra_height: if samples && !inline { scale(38, d) } else { 0 },
    }
}

#[test]
fn sample_keeps_space_in_narrow_dialogs_without_wasting_a_row_on_clean_tables() {
    for d in [96, 120, 144, 168, 192, 240, 480] {
        for logical in [346, 460, 492, 495, 520, 660, 890, 1600] {
            let width = scale(logical, d);
            let gap = scale(10, d);
            let row = check_layout(width, d, true);
            assert!(row.button >= scale(107, d));
            assert!(width - row.sample_offset >= scale(128, d));
            if row.extra_height == 0 {
                assert!(row.sample_offset >= 3 * row.button + 3 * gap);
            } else {
                assert_eq!(row.sample_offset, 0);
                assert!(row.extra_height > scale(34, d));
            }
            let clean = check_layout(width, d, false);
            assert_eq!(clean.extra_height, 0);
            assert!(clean.button * 3 + 2 * gap <= width);
        }
    }
}

pub(super) struct Layout {
    pub controls: [(i32, RECT); 11],
    pub footer: i32,
}

impl Layout {
    pub fn new(area: RECT, d: i32, theme: ToolbarTheme, samples: bool) -> Self {
        let px = |v| scale(v, d);
        let compact = theme.side == 30;
        let pad = px(if area.right < px(520) || compact {
            10
        } else {
            16
        });
        let gap = px(10);
        let block = px(if compact { 28 } else { 32 });
        let inset = px(if compact { 8 } else { 12 });
        let width = (area.right - pad * 2).max(1);
        let right = pad + width;
        let (cols, button) = action_layout(width, d);
        let row = check_layout(width, d, samples);
        let rect = |left, top, w, h| RECT {
            left,
            top,
            right: left + w,
            bottom: top + h,
        };
        let bottom = area.bottom - inset - block;
        let first = if cols == 4 {
            bottom
        } else {
            bottom - block - gap
        };
        let footer = first - inset;
        let guide_h = if width >= px(pick(590, 790, 590)) {
            px(22)
        } else if width < px(430) {
            px(54)
        } else {
            px(38)
        };
        let guide = footer - guide_h - px(4);
        let info = guide - px(24);
        let top = inset + block + row.extra_height + gap;
        let grid = rect(pad, top, width, (info - top - px(5)).max(1));
        let check = |index| rect(pad + (row.button + gap) * index, inset, row.button, block);
        let sample = rect(
            pad + row.sample_offset,
            inset + row.extra_height,
            if samples {
                width - row.sample_offset
            } else {
                0
            },
            block,
        );
        let action = |n| rect(right - button - (button + gap) * n, first, button, block);
        let export = i32::from(cols == 4);
        Self {
            controls: [
                (NEXT, check(0)),
                (UNIQUE, check(1)),
                (FOLLOW, check(2)),
                (SAMPLE, sample),
                (CELLS, grid),
                (INFO, rect(pad, info, width, px(24))),
                (GUIDE, rect(pad, guide, width, guide_h)),
                (
                    IDCANCEL,
                    rect(pad, bottom, if cols == 4 { px(82) } else { button }, block),
                ),
                (SAVE, action(export + 1)),
                (SAVE_SELECTED, action(export)),
                (COPY, rect(right - button, bottom, button, block)),
            ],
            footer,
        }
    }
}

pub(super) fn current(hwnd: HWND) -> Option<(RECT, Layout, ToolbarTheme)> {
    let (theme, samples) = edit(hwnd, |v| (v.theme, !v.table.review.samples.is_empty()))?;
    let mut area = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut area) } == 0 {
        return None;
    }
    Some((area, Layout::new(area, dpi(hwnd), theme, samples), theme))
}

pub(super) fn layout(hwnd: HWND) {
    let Some((area, layout, _)) = current(hwnd) else {
        return;
    };
    if area.right <= 0 || area.bottom <= 0 {
        return;
    }
    unsafe {
        if GetDlgItem(hwnd, CELLS).is_null() {
            return;
        }
        for (id, r) in layout.controls {
            MoveWindow(
                GetDlgItem(hwnd, id),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                1,
            );
        }
        InvalidateRect(hwnd, null_mut(), 0);
    }
}
