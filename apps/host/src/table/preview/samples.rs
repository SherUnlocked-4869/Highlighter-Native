//! Exercise the production GDI drawing paths on synthetic cells, without
//! invoking DialogBox, OCR, the desktop or any clipboard API.
use super::*;
use crate::table::review::{Reason, Review, Sample};
use platform_win::appearance::Tones;

#[test]
fn owner_drawn_controls_keep_native_labels_and_check_state_without_a_visible_window() {
    // HWND_MESSAGE has no presentation surface. Exercise the real Win32
    // controls without creating a dialog, changing focus or sending input.
    unsafe {
        let create = |owner, class, id, style| {
            CreateWindowExW(
                0,
                class,
                wide(caption(id)).as_ptr(),
                style,
                0,
                0,
                132,
                32,
                owner,
                id as HMENU,
                GetModuleHandleW(null_mut()),
                null_mut(),
            )
        };
        let parent = create(HWND_MESSAGE, w!("STATIC"), 0, 0);
        assert!(!parent.is_null());
        let read = |item| {
            let mut label = [0u16; 1024];
            let n = GetWindowTextW(item, label.as_mut_ptr(), label.len() as i32);
            String::from_utf16_lossy(&label[..n as usize])
        };
        for id in [INFO, GUIDE] {
            let child = create(parent, w!("STATIC"), id, WS_CHILD | 13);
            assert!(!child.is_null());
            if id == INFO {
                notice(parent, "C4 · 12  8");
                assert_eq!(read(child), "C4 · 12  8");
            } else {
                assert_eq!(read(child), caption(id));
            }
        }
        for id in [FOLLOW, UNIQUE, COPY, SAVE, SAVE_SELECTED, IDCANCEL] {
            let style = if id == FOLLOW {
                BS_AUTOCHECKBOX
            } else {
                BS_OWNERDRAW
            };
            let button = create(
                parent,
                w!("BUTTON"),
                id,
                WS_CHILD | WS_TABSTOP | style as u32,
            );
            assert!(!button.is_null() && chrome::track(button, id));
            assert_eq!(read(button), caption(id));
            if id == FOLLOW {
                SendMessageW(button, BM_SETCHECK, 1, 0);
                assert_eq!(SendMessageW(button, BM_GETCHECK, 0, 0), 1);
            }
        }
        assert_eq!(IsWindowVisible(parent), 0);
        assert_ne!(DestroyWindow(parent), 0);
    }
}

fn sample_view(theme: ToolbarTheme, excerpt: bool) -> View {
    let rows = [
        ["编号", "项目", "数量", "单位", "核对状态"],
        ["HL-001", "便签纸", "120", "本", "已入库"],
        ["HL-002", "资料夹", "36", "个", "已入库"],
        ["HL-003", "记号笔", "12  8", "支", "待确认"],
        ["HL-004", "索引贴", "48", "包", "已入库"],
        ["HL-005", "白板擦", "6", "个", "已入库"],
        ["HL-006", "长尾夹", "20", "盒", "已入库"],
        ["HL-007", "文件袋", "60", "个", "待确认"],
        ["HL-008", "笔记本", "36", "本", "已入库"],
        ["HL-009", "标签纸", "28", "卷", "已入库"],
        ["HL-010", "中性笔", "72", "支", "已入库"],
    ];
    let tip = Pos { row: 3, col: 2 };
    let mut review = Review::default();
    review.issues.insert(tip, Reason::Joined);
    review
        .issues
        .insert(Pos { row: 7, col: 1 }, Reason::Overlap);
    if excerpt {
        review.samples.insert(
            tip,
            Sample {
                w: 16,
                h: 8,
                bgra: [0x77, 0xbb, 0x53, 0xff].repeat(16 * 8),
            },
        );
    }
    let table = Table {
        rows: rows
            .into_iter()
            .map(|r| r.into_iter().map(String::from).enumerate().collect())
            .collect(),
        columns: 5,
        merges: Vec::new(),
        review,
    };
    let mut v = View::new(Arc::new(table), false);
    v.theme = theme;
    v.follow = true;
    v.selection.start(Kind::Cells, tip, false);
    v
}

#[test]
fn native_table_samples_use_theme_and_preserve_source_pixels() {
    for (name, dark, compact, d, width, height, excerpt) in [
        ("table", false, false, 96, 914, 548, false),
        ("table-dark", true, false, 96, 914, 548, false),
        ("table-compact", true, true, 144, 480, 446, false),
        ("table-source", false, false, 120, 368, 368, true),
    ] {
        let t = Tones::resolve(dark, if dark { 0x8171d9 } else { 0x155fb0 });
        let theme = ToolbarTheme::new(t, if compact { 3 } else { 10 }, compact);
        let mut v = sample_view(theme, excerpt);
        v.font = ui_font(d);
        assert!(!v.font.is_null());
        let area = RECT {
            left: 0,
            top: 0,
            right: scale(width, d),
            bottom: scale(height, d),
        };
        let layout = layout::Layout::new(area, d, theme, excerpt);
        crate::surface::paint_sample(name, area.right, area.bottom, |dc| unsafe {
            chrome::background(dc, area, &layout, theme);
            for (id, r) in layout.controls {
                if r.right <= r.left {
                    continue;
                }
                if id == CELLS {
                    let saved = SaveDC(dc);
                    IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
                    SetViewportOrgEx(dc, r.left, r.top, null_mut());
                    let cells = grid::Layout::for_table(r.right - r.left, r.bottom - r.top, d, &v);
                    grid::paint(dc, &cells, &v, true);
                    assert_eq!(GetPixel(dc, 4, 4), colorref(t.raised));
                    if width > 600 {
                        let hit = cells.hit(v.start, r.right - r.left - 1, scale(48, d));
                        assert_eq!(hit, (Kind::Cells, Pos { row: 0, col: 4 }));
                        assert_eq!(
                            GetPixel(dc, scale(60, d), scale(40, d)),
                            colorref(t.surface)
                        );
                        assert_eq!(
                            GetPixel(dc, scale(402, d), scale(136, d)),
                            colorref(t.selected)
                        );
                    }
                    RestoreDC(dc, saved);
                } else {
                    let label = match id {
                        INFO => grid::detail(&v),
                        NEXT => checks::next_label(v.issues().len()),
                        _ => caption(id).to_owned(),
                    };
                    let text: Vec<_> = label.encode_utf16().collect();
                    chrome::item(dc, r, &v, d, id, 0, &text);
                    if id == COPY {
                        assert_eq!(
                            GetPixel(dc, r.left + scale(12, d), r.top + scale(4, d)),
                            colorref(t.primary)
                        );
                    } else if id == SAMPLE {
                        assert_eq!(
                            GetPixel(
                                dc,
                                (r.left + r.right) / 2 + scale(35, d),
                                (r.top + r.bottom) / 2
                            ),
                            colorref(0x53bb77)
                        );
                    }
                }
            }
        });
        unsafe {
            DeleteObject(v.font);
        }
    }
}

#[test]
fn controls_never_overlap_and_the_grid_keeps_room_for_a_data_row() {
    for d in [96, 120, 144, 168, 192, 240, 480] {
        for compact in [false, true] {
            for excerpt in [false, true] {
                for width in [364, 368, 390, 458, 514, 519, 520, 672, 710, 726, 914, 1440] {
                    let area = RECT {
                        left: 0,
                        top: 0,
                        right: scale(width, d),
                        bottom: scale(360, d),
                    };
                    let theme = ToolbarTheme::new(Tones::resolve(false, 0x155fb0), 12, compact);
                    let layout = layout::Layout::new(area, d, theme, excerpt);
                    for (index, &(id, r)) in layout.controls.iter().enumerate() {
                        if id == SAMPLE && !excerpt {
                            continue;
                        }
                        assert!(
                            r.left >= 0
                                && r.top >= 0
                                && r.right <= area.right
                                && r.bottom <= area.bottom
                        );
                        assert!(r.left < r.right && r.top < r.bottom);
                        if id == CELLS {
                            assert!(r.bottom - r.top >= scale(80, d), "{width} at {d} dpi");
                        }
                        for &(other, s) in &layout.controls[..index] {
                            if other == SAMPLE && !excerpt {
                                continue;
                            }
                            assert!(
                                r.right <= s.left
                                    || s.right <= r.left
                                    || r.bottom <= s.top
                                    || s.bottom <= r.top,
                                "{id} vs {other}, width {width} dpi {d}"
                            );
                        }
                    }
                }
            }
        }
    }
}
