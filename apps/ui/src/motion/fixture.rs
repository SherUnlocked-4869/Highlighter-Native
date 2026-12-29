//! Inspect GPUI frame scheduling on TestPlatform, independent of display timing.
use super::*;
use gpui::{Context, TestAppContext, VisualTestContext};

#[derive(Default)]
struct Burst {
    pending: usize,
    accepted: usize,
    paints: usize,
}

impl Render for Burst {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.paints += 1;
        for _ in 0..std::mem::take(&mut self.pending) {
            self.accepted += usize::from(frame(w));
        }
        div().size_full()
    }
}

fn batch(cx: &mut VisualTestContext) -> Option<(u8, usize)> {
    cx.update(|w, _| {
        let id = w.window_handle().window_id();
        FRAMES.with_borrow(|frames| {
            frames
                .iter()
                .find(|item| item.window == id)
                .map(|item| (item.requests, item.owners.len()))
        })
    })
}

#[test]
fn a_burst_is_bounded_deduplicated_and_has_no_follow_up_after_settling() {
    let mut app = TestAppContext::single();
    let (probe, cx) = app.add_window_view(|w, _| {
        w.activate_window();
        Burst::default()
    });
    cx.run_until_parked();
    assert_eq!(batch(cx), None);
    cx.update(|_, cx| {
        probe.update(cx, |p, cx| {
            p.pending = 256;
            cx.notify();
        })
    });
    cx.run_until_parked();
    let before = cx.read(|cx| {
        assert_eq!(probe.read(cx).accepted, 8);
        probe.read(cx).paints
    });
    assert_eq!(batch(cx), Some((8, 1)));
    cx.update(|w, cx| w.simulate_next_frame(cx));
    cx.run_until_parked();
    assert_eq!(batch(cx), None);
    let after = cx.read(|cx| probe.read(cx).paints);
    assert_eq!(after, before + 1);
    cx.update(|w, cx| w.simulate_next_frame(cx));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| probe.read(cx).paints), after);
}

#[test]
fn reduced_motion_skips_nested_transitions_and_immediately_settles_existing_ones() {
    struct Overlay(bool);
    impl Render for Overlay {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().when(self.0, |root| {
                let menu = enter(div().size_full(), "motion-menu", Effect::Menu);
                let overlay = enter(div().child(menu), "motion-overlay", Effect::Overlay);
                root.child(enter(div().child(overlay), "motion-root", Effect::Drawer))
            })
        }
    }

    for reduced in [false, true] {
        let mut app = TestAppContext::single();
        app.update(|cx| cx.set_reduce_motion(reduced));
        let (view, cx) = app.add_window_view(|w, _| {
            w.activate_window();
            Overlay(false)
        });
        cx.run_until_parked();
        // Initial layout can run before TestPlatform delivers window activation.
        // Trigger a user-visible transition on the active window.
        cx.update(|w, cx| {
            assert!(w.is_window_active());
            assert_eq!(cx.reduce_motion(), reduced);
            view.update(cx, |v, cx| {
                v.0 = true;
                cx.notify();
            });
        });
        cx.run_until_parked();
        if reduced {
            assert_eq!(batch(cx), None);
        } else {
            assert_eq!(batch(cx), Some((3, 1)));
        }
        cx.update(|w, cx| {
            cx.set_reduce_motion(true);
            w.simulate_next_frame(cx);
        });
        cx.run_until_parked();
        assert_eq!(batch(cx), None);
    }
}
