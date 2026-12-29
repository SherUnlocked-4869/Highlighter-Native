//! Simulate the panel and its child clipping with memory DCs only.
//! Do not create edit controls, invoke the color picker or read preferences.
use super::*;
use platform_win::appearance::Tones;

#[test]
fn watermark_avoids_the_toolbar_when_the_preferred_side_is_too_short() {
    for (w, h, x, y, bw, bh, dpi) in [
        (1366, 768, 128, 348, 1080, 64, 144),
        (1280, 720, 926, 319, 348, 78, 192),
        (800, 600, 8, 280, 784, 48, 120),
        (1920, 1080, 740, 1004, 1030, 62, 192),
        (1280, 720, 12, 8, 1060, 76, 120),
    ] {
        let bar = Area { x, y, w: bw, h: bh };
        let p = layout(
            Area {
                x: -w,
                y: -27,
                w,
                h,
            },
            bar,
            dpi,
        );
        assert!(p.x >= 0 && p.y >= 0 && p.x + p.w <= w && p.y + p.h <= h);
        assert!(
            p.x + p.w <= x || p.x >= x + bw || p.y + p.h <= y || p.y >= y + bh,
            "{w}x{h} / {dpi} -> ({},{}) {}x{}",
            p.x,
            p.y,
            p.w,
            p.h
        );
        assert!(p.w >= 210 && p.h == Scale(p.w).px(HEIGHT));
    }
}

#[test]
fn date_and_action_rows_share_their_first_and_last_physical_hit_pixels() {
    for width in [209, 252, 315, 378, 441, 504, 630, 756, 1260] {
        let scale = Scale(width);
        for (id, x, w, _) in ACTIONS {
            let r = scale.rect(x, 244, w, 30);
            for (x, y) in [(r.left, r.top), (r.right - 1, r.bottom - 1)] {
                assert_eq!(hit(scale.dip(x), scale.dip(y)), id);
            }
            assert_eq!(hit(scale.dip(r.right), scale.dip(r.top)), 0);
            assert_eq!(hit(scale.dip(r.left - 1), scale.dip(r.top)), 0);
        }
        let y = scale.px(ROWS[1] + 9);
        for x in scale.px(60)..scale.px(DATE_END) {
            assert_eq!(hit(scale.dip(x), scale.dip(y)), DATE);
        }
    }
}

#[test]
fn watermark_child_clipping_preserves_coverage_and_exact_document_color() {
    for (dpi, dark) in [(96, false), (120, true), (144, false), (192, true)] {
        let scale = Scale((WIDTH * dpi + 48) / 96);
        let r = scale.rect(0, 0, WIDTH, HEIGHT);
        let theme = ToolbarTheme::new(Tones::resolve(dark, 0x155fb0), 12, false);
        let mark = Watermark {
            date: true,
            color: 0x2d64d9,
            ..Default::default()
        };
        let ui = Controls {
            focus: DATE,
            hover: APPLY,
            pressed: 0,
        };
        let background = colorref(if dark { 0xc8d8fd } else { 0x415275 });
        crate::surface::paint_sample(
            &format!("watermark-{dpi}"),
            r.right,
            r.bottom,
            |dc| unsafe {
                SetDCBrushColor(dc, background);
                FillRect(dc, &r, GetStockObject(DC_BRUSH));
                paint_panel::shell(dc, r, theme);
                let side = (scale.diameter(theme) + 1) / 2;
                let corner = |dc| {
                    (0..side)
                        .flat_map(|x| (0..side).map(move |y| GetPixel(dc, x, y)))
                        .collect::<Vec<_>>()
                };
                let original = corner(dc);
                assert_eq!(original[0], background);
                assert!(
                    original
                        .iter()
                        .copied()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        > 5
                );
                let clip = scale.region(theme);
                assert!(!clip.is_null());
                let saved = SaveDC(dc);
                assert!(SelectClipRgn(dc, clip) > 1);
                DeleteObject(clip);
                let cache = PanelBuffer::default();
                cache.paint(dc, r, r, |d| {
                    paint_panel::draw(d, scale, &mark, ui, theme, true)
                });
                let row = scale.control_row(APPLY).unwrap();
                cache.paint(dc, r, row, |d| {
                    paint_panel::draw(d, scale, &mark, ui, theme, true)
                });
                RestoreDC(dc, saved);
                assert_eq!(original, corner(dc));
                for x in 0..side {
                    for y in 0..side {
                        let pixel = GetPixel(dc, x, y);
                        assert_eq!(pixel, GetPixel(dc, r.right - 1 - x, y));
                        assert_eq!(pixel, GetPixel(dc, x, r.bottom - 1 - y));
                    }
                }
                assert_eq!(GetPixel(dc, scale.px(80), scale.px(117)), mark.color);
            },
        );
        assert!(
            scale
                .region(ToolbarTheme::new(theme.tones, 0, false))
                .is_null()
        );
    }
}
