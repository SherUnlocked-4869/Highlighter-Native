use super::*;
use platform_win::MemoryBitmap;

struct Frame {
    target: MemoryBitmap,
    bits: *mut u32,
    screen: Area,
}

impl Frame {
    fn new(screen: Area) -> Self {
        let (target, bits) =
            unsafe { MemoryBitmap::dib32(null_mut(), screen.w, screen.h) }.unwrap();
        Self {
            target,
            bits,
            screen,
        }
    }

    fn render(&mut self, view: &View, dirty: Option<RECT>) {
        let a = self.screen;
        let target = self.target.dc();
        let paint = |dc| {
            unsafe {
                SetDCBrushColor(dc, 0x847565);
                FillRect(
                    dc,
                    &RECT {
                        left: 0,
                        top: 0,
                        right: a.w,
                        bottom: a.h,
                    },
                    GetStockObject(DC_BRUSH),
                );
            }
            view.paint(dc, a, a, a, dc);
        };
        if let Some(damage) = dirty {
            editor::pin_strip(target, damage, paint).unwrap();
        } else {
            paint(target);
        }
    }

    fn pixels(&self) -> &[u32] {
        unsafe {
            assert_ne!(GdiFlush(), 0);
            std::slice::from_raw_parts(self.bits, (self.screen.w * self.screen.h) as usize)
        }
    }
}

fn sample(a: Area) -> View {
    let mut view = View {
        visible: true,
        result: Some(ResultText {
            text: "Synthetic".into(),
            lines: vec![],
        }),
        ..Default::default()
    };
    if a.w < 380 {
        view.marks.enable();
    }
    view
}

#[test]
fn dirty_hover_and_full_paint_match_on_entry_wrap_crossing_and_leave() {
    for (w, h) in [(230, 240), (450, 250), (970, 650)] {
        let a = Area { x: 0, y: 0, w, h };
        let mut view = sample(a);
        let mut target = Frame::new(a);
        let mut expected = Frame::new(a);
        target.render(&view, None);
        let points: Vec<_> = view
            .controls(a)
            .map(|(_, _, r)| Some(((r.left + r.right) / 2, (r.top + r.bottom) / 2)))
            .collect();
        assert!(points.len() >= 3);
        let mut partial = false;
        for at in points.into_iter().chain([Some((w - 1, h - 1)), None]) {
            let change = view.hover_change(a, at).unwrap();
            for rect in change.damage.into_iter().flatten() {
                partial |= rect.left > 0 || rect.top > 0;
                assert!(rect.bottom - rect.top < h / 2);
                target.render(&view, Some(rect));
            }
            assert!(view.hover_change(a, at).is_none());
            expected.render(&view, None);
            let mismatch = target
                .pixels()
                .iter()
                .zip(expected.pixels())
                .position(|(left, right)| left != right);
            assert_eq!(mismatch, None, "{w}×{h} at {at:?}");
        }
        assert!(partial);
        assert!(
            editor::pin_strip(
                target.target.dc(),
                RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h
                },
                |_| panic!("large repaint")
            )
            .is_none()
        );
    }
}

#[test]
#[ignore = "Release memory DC comparison, no native window or clock assertion"]
fn ocr_toolbar_paint_times() {
    for (w, h) in [(480, 320), (1920, 1080)] {
        let a = Area { x: 0, y: 0, w, h };
        let mut view = sample(a);
        let points: Vec<_> = view
            .controls(a)
            .take(2)
            .map(|(_, _, r)| (r.left + 5, r.top + 5))
            .collect();
        let frames = [Frame::new(a), Frame::new(a)];
        let source = Frame::new(a);
        unsafe {
            PatBlt(source.target.dc(), 0, 0, w, h, WHITENESS);
        }
        let mut times = [Vec::new(), Vec::new()];
        for n in 0..260 {
            let change = view.hover_change(a, Some(points[n % 2])).unwrap();
            let dirty = change.damage[0].unwrap();
            // Identical state, source and new visuals for each pair. Only
            // presentation differs. Vary order independently of hover target.
            for i in if n % 4 < 2 { [0, 1] } else { [1, 0] } {
                let paint = |dc| {
                    assert_ne!(
                        unsafe { BitBlt(dc, 0, 0, w, h, source.target.dc(), 0, 0, SRCCOPY) },
                        0
                    );
                    view.paint(dc, a, a, a, source.target.dc());
                };
                let at = std::time::Instant::now();
                if n == 0 || i == 0 {
                    paint(frames[i].target.dc());
                } else {
                    editor::pin_strip(frames[i].target.dc(), dirty, paint).unwrap();
                }
                assert_ne!(unsafe { GdiFlush() }, 0);
                if n >= 20 {
                    times[i].push(at.elapsed().as_nanos());
                }
            }
        }
        assert!(frames[0].pixels() == frames[1].pixels());
        for (name, samples) in ["full", "strip"].into_iter().zip(times.iter_mut()) {
            samples.sort_unstable();
            println!(
                "pin_us,{w},{name},{},{:.2},{:.2}",
                samples.len(),
                samples[119] as f64 / 1000.,
                samples[227] as f64 / 1000.
            );
        }
    }
}

#[test]
fn hover_damages_only_the_old_and_new_targets_and_never_a_hidden_view() {
    let a = Area {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    };
    let mut view = sample(a);
    let boxes: Vec<_> = view.controls(a).map(|(_, _, r)| r).collect();
    let first = view.hover_change(a, Some((1, 1))).unwrap();
    assert!(first.entered);
    let change = view.hover_change(a, Some((boxes[1].left + 1, 1))).unwrap();
    let dirty = change.damage[0].unwrap();
    assert_eq!(
        (dirty.left, dirty.top, dirty.right, dirty.bottom),
        (0, 0, boxes[1].right, 30)
    );
    assert!(change.damage[1].is_none());
    view.visible = false;
    assert!(
        view.hover_change(a, None)
            .unwrap()
            .damage
            .iter()
            .all(Option::is_none)
    );
}
