use super::*;
use crate::table::review::{self, Reason};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Checks {
    column: Option<usize>,
    issues: BTreeMap<Pos, Reason>,
    current: Option<Pos>,
}

impl View {
    pub(super) fn issues(&self) -> &BTreeMap<Pos, Reason> {
        if self.checks.column.is_some() {
            &self.checks.issues
        } else {
            &self.table.review.issues
        }
    }

    pub(super) fn checking_column(&self) -> bool {
        self.checks.column.is_some()
    }
}

pub(super) fn unique_label() -> &'static str {
    pick("查本列空值重号", "Check unique", "查本欄空值重號")
}

pub(super) fn reason(v: &View) -> String {
    let mut detail = String::new();
    if let Some(col) = v.checks.column {
        detail.push_str(pick("核对列 ", "Check column ", "核對欄 "));
        detail.push_str(&xlsx::column(col));
        detail.push_str("  ·  ");
    }
    if let Some(why) = v.issues().get(&v.selection.tip) {
        detail.push_str(match why {
            Reason::Overlap => pick(
                "与邻格重叠，已分格",
                "Overlap, values kept",
                "與鄰格重疊，已分格",
            ),
            Reason::Cross => pick(
                "合并交叉，已分格",
                "Crossing spans split",
                "合併交叉，已分格",
            ),
            Reason::Joined => pick("同格多段", "Multiple segments", "同格多段"),
            Reason::Empty => pick("空值", "Blank", "空值"),
            Reason::Duplicate => pick("重复值", "Duplicate", "重複值"),
        });
        detail.push_str("  ·  ");
    }
    detail
}

pub(super) fn next_label(n: usize) -> String {
    if n == 0 {
        pick("无待核对项", "No flags", "無待核對項").to_owned()
    } else {
        platform_win::tr_format!(
            "下一处 · 共 {n} 处",
            "Next · {n} flagged",
            "下一處 · 共 {n} 處"
        )
    }
}

pub(super) fn refresh(dialog: HWND) {
    let Some((n, unique)) = edit(dialog, |v| (v.issues().len(), v.checking_column())) else {
        return;
    };
    let text = next_label(n);
    let toggle = if unique {
        pick("返回合并核对", "Show spans", "返回合併核對")
    } else {
        unique_label()
    };
    unsafe {
        SetDlgItemTextW(dialog, NEXT, wide(&text).as_ptr());
        SetDlgItemTextW(dialog, UNIQUE, wide(toggle).as_ptr());
        EnableWindow(GetDlgItem(dialog, NEXT), i32::from(n > 0));
    }
}

fn next(issues: &BTreeMap<Pos, Reason>, current: Option<Pos>) -> Option<Pos> {
    use std::ops::Bound::{Excluded, Unbounded};
    current
        .and_then(|p| issues.range((Excluded(p), Unbounded)).next())
        .or_else(|| issues.first_key_value())
        .map(|(&pos, _)| pos)
}

pub(super) fn command(dialog: HWND, id: i32) {
    let Some((grid, target)) = edit(dialog, |v| {
        if id == UNIQUE {
            v.checks = if v.checks.column.is_some() {
                Checks::default()
            } else {
                let col = v.selection.tip.col;
                Checks {
                    column: Some(col),
                    issues: review::column(&v.table, col),
                    current: None,
                }
            };
        }
        let pos = next(v.issues(), v.checks.current);
        v.checks.current = pos;
        (v.grid, pos)
    }) else {
        return;
    };
    if id == UNIQUE {
        refresh(dialog);
    }
    if let Some(pos) = target {
        grid::jump(grid, pos);
    } else {
        grid::refresh(grid, true);
    }
}

pub(super) fn paint(v: &View, dc: HDC, rect: &RECT, d: i32) {
    let t = v.theme.tones;
    let Some(sample) = v.table.review.samples.get(&v.selection.tip) else {
        return;
    };
    let label_space = if rect.right - rect.left >= scale(200, d) {
        scale(70, d)
    } else {
        0
    };
    if label_space > 0 {
        let label = RECT {
            right: rect.left + label_space,
            ..*rect
        };
        UiText::new(dc, scale(13, d)).draw(
            label,
            &wide(pick("原图", "Source", "原圖")),
            t.secondary,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }
    let rect = RECT {
        left: rect.left + label_space,
        ..*rect
    };
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width <= 0 || height <= 0 {
        return;
    }
    chrome::fill(dc, &rect, t.surface);
    let factor = (width as f32 / sample.w as f32).min(height as f32 / sample.h as f32);
    let w = (sample.w as f32 * factor).round().max(1.) as i32;
    let h = (sample.h as f32 * factor).round().max(1.) as i32;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: sample.w,
            biHeight: -sample.h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        StretchDIBits(
            dc,
            rect.left + (width - w) / 2,
            rect.top + (height - h) / 2,
            w,
            h,
            0,
            0,
            sample.w,
            sample.h,
            sample.bgra.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
    chrome::frame(dc, &rect, t.divider);
}

#[test]
fn next_cycles_by_row_then_column_and_handles_no_flags() {
    let one = Pos { row: 1, col: 7 };
    let two = Pos { row: 4, col: 0 };
    let mut issues = BTreeMap::new();
    assert_eq!(next(&issues, None), None);
    issues.insert(two, Reason::Overlap);
    issues.insert(one, Reason::Joined);
    assert_eq!(next(&issues, None), Some(one));
    assert_eq!(next(&issues, Some(one)), Some(two));
    assert_eq!(next(&issues, Some(two)), Some(one));
}
