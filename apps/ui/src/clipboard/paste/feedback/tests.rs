//! No GPUI window, clipboard or destination. Only a synthetic work area and
//! the memory bitmap that would be submitted before showing the notification.
use super::*;

fn style(dark: bool) -> Style {
    let t = platform_win::appearance::Tones::resolve(dark, 0x165cb8);
    Style {
        surface: t.surface,
        ink: t.ink,
        muted: t.secondary,
        line: t.divider,
        accent: t.link,
        danger: t.danger,
        radius: 10,
        contrast: false,
    }
}

#[test]
fn placement_tracks_the_original_panel_and_stays_inside_a_negative_work_area() {
    let work = RECT {
        left: -1440,
        top: -120,
        right: 0,
        bottom: 900,
    };
    for dpi in [96, 120, 144, 168, 192, 240, 384] {
        for (x, y, width) in [(-1650, -500, 480), (-1200, 300, 1120), (-250, 820, 310)] {
            let r = placement(
                RECT {
                    left: x,
                    top: y,
                    right: x + width,
                    bottom: y + 780,
                },
                work,
                dpi,
            )
            .unwrap();
            assert!(
                r.left >= work.left
                    && r.right <= work.right
                    && r.top >= work.top
                    && r.bottom <= work.bottom
            );
            assert!(r.right > r.left && r.bottom > r.top);
        }
    }
    assert!(placement(work, RECT::default(), 96).is_none());
}

#[test]
fn countdown_never_touches_text_or_translucent_corners() {
    for (dpi, cancelled) in [(96, true), (120, false), (144, true), (192, false)] {
        let s = style(dpi > 120);
        let (w, h) = (300 * dpi / 96, HEIGHT * dpi / 96);
        let mut frame = Frame::new(w, h, dpi, cancelled, s).unwrap();
        let first = frame.layer.pixels().unwrap().to_vec();
        assert_eq!(first[0], 0);
        assert!(first.iter().any(|p| (1..255).contains(&(p >> 24))));
        assert_eq!(first[w as usize / 2], 0xff000000 | s.line);
        let bar = frame.track;
        assert_eq!(
            first[(bar.top * w + bar.left) as usize],
            0xff000000 | if cancelled { s.danger } else { s.accent }
        );
        assert!(frame.advance(DURATION).is_none());
        for ms in [3920, 3200, 1600, 80, 0] {
            let r = frame.advance(ms).unwrap();
            assert!(frame.advance(ms).is_none());
            assert!(frame.advance(ms + 80).is_none());
            assert!(
                bar.left <= r.left
                    && r.right <= bar.right
                    && r.top == bar.top
                    && r.bottom == bar.bottom
            );
            let pixels = frame.layer.pixels().unwrap();
            for (i, &p) in pixels.iter().enumerate() {
                let (x, y) = (i as i32 % w, i as i32 / w);
                if (bar.top..bar.bottom).contains(&y) && (r.left..bar.right).contains(&x) {
                    assert_eq!(p, 0xff000000 | s.line);
                } else {
                    assert_eq!(p, first[i]);
                }
            }
        }
        let mut s = s;
        s.contrast = true;
        let mut high = Frame::new(w, h, dpi, cancelled, s).unwrap();
        assert_eq!(high.layer.pixels().unwrap()[0], 0xff000000 | s.line);
    }
}

#[cfg(todo_view_tests)]
#[test]
fn localized_feedback_first_frame_samples() {
    use platform_win::locale::{Language::*, with_test_language};
    let folder = std::env::var("HIGHLIGHTER_TEST_RENDER_DIR").ok();
    for (language, tag, cancel, dpi) in [
        (Simplified, "copied", false, 96),
        (English, "cancelled", true, 120),
        (Traditional, "copied-tw", false, 144),
    ] {
        with_test_language(language, || {
            let original = tr(if cancel {
                super::super::CANCELLED
            } else {
                super::super::COPIED
            });
            let shown = message(cancel);
            assert_eq!(shown.lines().count(), 2);
            let compact = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
            assert_eq!(compact(original), compact(&shown));
            let (w, h) = (300 * dpi / 96, HEIGHT * dpi / 96);
            let s = style(cancel);
            let mut frame = Frame::new(w, h, dpi, cancel, s).unwrap();
            let pixels = frame.layer.pixels().unwrap();
            let body =
                &pixels[(47 * dpi / 96 * w) as usize..((HEIGHT - 21) * dpi / 96 * w) as usize];
            assert!(body.contains(&(0xff000000 | s.ink)));
            if let Some(folder) = &folder {
                assert!(folder.starts_with(".tmp-") && !folder.contains(['/', '\\', ':']));
                let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .parent()
                    .unwrap();
                assert!(root.join("apps/ui/src").is_dir());
                let out = root.join(folder).join(format!("paste-{tag}.png"));
                let file = std::fs::File::create_new(out).unwrap();
                let img = image::RgbaImage::from_fn(w as u32, h as u32, |x, y| {
                    let p = pixels[(y * w as u32 + x) as usize];
                    let a = p >> 24;
                    let c = |n: u32| ((((p >> n) & 255) * 255 + a / 2) / a.max(1)).min(255) as u8;
                    image::Rgba([c(16), c(8), c(0), a as u8])
                });
                img.write_to(&mut std::io::BufWriter::new(file), image::ImageFormat::Png)
                    .unwrap();
            }
        })
    }
}
