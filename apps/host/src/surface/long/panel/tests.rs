//! Synthetic work areas and a disconnected worker channel only. Never open
//! the controller, create an overlay or capture data from a monitor.
use super::*;
use platform_win::MemoryBitmap;

fn sample(theme: ToolbarTheme, ready: bool) -> State {
    State {
        hwnd: null_mut(),
        theme,
        region: false,
        hidden_home: None,
        overlay: null_mut(),
        link: worker::disconnected(),
        source: None,
        preparing: None,
        adjusted: false,
        running: false,
        horizontal: false,
        skip_history: ready,
        adjusting: false,
        busy: false,
        sampling: false,
        hover: Some(Button::Save),
        pressed: None,
        status: "准备就绪".into(),
        confidence: 100,
        count: if ready { 2 } else { 0 },
        revision: 0,
        width: if ready { 320 } else { 0 },
        height: if ready { 438 } else { 0 },
        preview: ready.then(|| {
            let mut bgra = vec![0xff; 320 * 438 * 4];
            for (n, p) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, y) = (n % 320, n / 320);
                if (12..308).contains(&x) {
                    if (16..64).contains(&y) {
                        *p = [195, 122, 47, 255];
                    }
                    if y >= 80 && y % 24 < 8 && x < [238, 270, 102, 184][y / 24 % 4] {
                        *p = [220, 211, 205, 255];
                    }
                }
            }
            Preview {
                width: 320,
                height: 438,
                bgra,
            }
        }),
        seam: ready.then_some(210),
        copy_start: None,
    }
}

#[test]
fn work_area_limits_keep_actions_and_native_inputs_in_the_client_at_all_dpis() {
    for (w, h) in [
        (640, 480),
        (800, 560),
        (1366, 728),
        (1920, 1040),
        (3840, 2112),
        (5120, 2820),
    ] {
        let work = rect(-w, -100, w, h);
        for dpi in [96, 120, 144, 168, 192, 240, 288, 384, 480] {
            let placed = place(work, rect(0, 0, 0, 0), dpi);
            assert!(
                placed.left >= work.left
                    && placed.top >= work.top
                    && placed.right <= work.right
                    && placed.bottom <= work.bottom
            );
            let d = Dpi::for_width(placed.right - placed.left);
            assert_eq!(Dpi::fit(work, dpi).0, d.0);
            let client = d.bounds(FRAME);
            assert_eq!(
                (client.left, client.top, client.right, client.bottom),
                (0, 0, placed.right - placed.left, placed.bottom - placed.top)
            );
            for (b, logical) in BUTTONS {
                let r = d.bounds(logical);
                assert!(
                    r.left >= 0
                        && r.top >= 0
                        && r.right <= client.right
                        && r.bottom <= client.bottom
                );
                for p in [(r.left, r.top), (r.right - 1, r.bottom - 1)] {
                    assert!(d.hit(p) == Some(b), "{w}x{h} at {dpi}, {p:?}");
                }
                assert!(d.hit((r.right, r.top)) != Some(b));
                assert!(d.hit((r.left, r.bottom)) != Some(b));
                for (_, x) in INPUTS {
                    let input = d.bounds(rect(x + 7, 439, 52, 14));
                    assert!(
                        r.bottom <= input.top
                            || r.top >= input.bottom
                            || r.right <= input.left
                            || r.left >= input.right
                    );
                }
            }
        }
    }
}

fn draw(target: HDC, dpi: Dpi, dirty: RECT, s: &State, buffer: &PanelBuffer) {
    buffer.paint(target, dpi.bounds(FRAME), dirty, |dc| {
        paint::Paint {
            dc,
            target,
            dpi,
            theme: s.theme,
        }
        .draw(s, Some(71))
    })
}

#[test]
fn hovering_disjoint_commands_keeps_the_scaled_preview_and_matches_a_full_frame() {
    let mut s = sample(ToolbarTheme::default(), true);
    let cache = PanelBuffer::default();
    for scale in [96, 120, 124, 144, 192] {
        let dpi = Dpi(scale);
        let r = dpi.bounds(FRAME);
        let image = || unsafe { MemoryBitmap::dib32(null_mut(), r.right, r.bottom) }.unwrap();
        let (partial, bits) = image();
        let (full, other) = image();
        let old = dpi.bounds(BUTTONS[0].1);
        let new = dpi.bounds(BUTTONS[10].1);
        s.hover = Some(BUTTONS[0].0);
        draw(partial.dc(), dpi, r, &s, &cache);
        s.hover = Some(BUTTONS[10].0);
        draw(full.dc(), dpi, r, &s, &cache);
        unsafe {
            let saved = SaveDC(partial.dc());
            let a = CreateRectRgnIndirect(&old);
            let b = CreateRectRgnIndirect(&new);
            assert_ne!(CombineRgn(a, a, b, RGN_OR), 0);
            assert!(SelectClipRgn(partial.dc(), a) > 1);
            DeleteObject(a);
            DeleteObject(b);
            let mut bounds = RECT::default();
            assert!(GetClipBox(partial.dc(), &mut bounds) > 1);
            let preview = dpi.bounds(rect(21, 63, 378, 258));
            assert!(bounds.top < preview.top && bounds.bottom > preview.bottom);
            assert_eq!(RectVisible(partial.dc(), &preview), 0);
            draw(partial.dc(), dpi, bounds, &s, &cache);
            RestoreDC(partial.dc(), saved);
            assert_ne!(GdiFlush(), 0);
            let len = (r.right * r.bottom) as usize;
            let left = std::slice::from_raw_parts(bits, len);
            let right = std::slice::from_raw_parts(other, len);
            assert!(
                left == right,
                "{}: {:?}",
                scale,
                left.iter().zip(right).position(|(a, b)| a != b)
            );
        }
    }
}

#[cfg(feature = "ui-test-fixtures")]
#[test]
fn scrolling_capture_panel_uses_the_application_palette_and_shared_icons() {
    use platform_win::appearance::Tones;
    use platform_win::locale::{Language::*, with_test_language};
    for (tag, language, dpi, theme) in [
        ("ready", Simplified, 96, Tones::resolve(false, 0x155fb0)),
        ("scaled", English, 124, Tones::resolve(true, 0x88c8ff)),
        ("contrast", Traditional, 120, Tones::sample_contrast(true)),
    ] {
        with_test_language(language, || {
            let s = sample(ToolbarTheme::new(theme, 12, false), tag != "ready");
            let d = Dpi(dpi);
            let r = d.bounds(FRAME);
            crate::surface::paint_sample(&format!("scroll-panel-{tag}"), r.right, r.bottom, |dc| {
                draw(dc, d, r, &s, &PanelBuffer::default());
                let p = d.bounds(rect(21, 472, 208, 32));
                assert_eq!(
                    unsafe { GetPixel(dc, p.left + d.px(15), p.top + d.px(16)) },
                    color(theme.primary)
                );
            });
        });
    }
}

#[test]
fn a_full_bleed_preview_cannot_overpaint_the_rounded_controller_frame() {
    let mut s = sample(ToolbarTheme::default(), true);
    s.seam = None;
    s.preview = Some(Preview {
        width: 752,
        height: 512,
        bgra: [0xfa, 0x70, 0x23, 0xff].repeat(752 * 512),
    });
    let cache = PanelBuffer::default();
    for dpi in [96, 120, 144, 192] {
        let d = Dpi(dpi);
        let r = d.bounds(FRAME);
        let (image, _) = unsafe { MemoryBitmap::dib32(null_mut(), r.right, r.bottom) }.unwrap();
        draw(image.dc(), d, r, &s, &cache);
        let dest = d.bounds(rect(21, 63, 378, 258));
        let get = |x, y| unsafe { GetPixel(image.dc(), x, y) };
        assert_eq!(
            get((dest.left + dest.right) / 2, (dest.top + dest.bottom) / 2),
            0xfa7023
        );
        for x in [dest.left + 1, dest.right - 2] {
            for y in [dest.top + 1, dest.bottom - 2] {
                assert_eq!(get(x, y), color(s.theme.tones.surface));
            }
        }
    }
}
