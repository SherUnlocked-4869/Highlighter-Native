//! Inspect GPUI frame scheduling on TestPlatform, independent of display timing.
use super::*;
use gpui::{Context, TestAppContext, VisualTestContext};

#[derive(Default)]
struct Feedback {
    busy: bool,
    waiting: Waiting,
    receipt: Receipt,
    shows_wait: bool,
}

impl Render for Feedback {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.shows_wait = self.waiting.visible(self.busy, cx);
        div().size_full().children(self.receipt.view(w, cx))
    }
}

fn advance(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

#[derive(Default)]
struct Section {
    mounted: bool,
    open: bool,
    fold: Fold,
}

impl Render for Section {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(self.mounted, |d| {
                d.child(self.fold.panel(self.open.then(|| div().h(px(160.))), false))
            })
            .child(div().debug_selector(|| "after-fold".into()).h(px(20.)))
    }
}

#[test]
fn an_open_section_mounts_at_full_height_and_reverses_without_a_jump() {
    let mut app = TestAppContext::single();
    app.update(|cx| cx.set_reduce_motion(false));
    let (section, cx) = app.add_window_view(|w, _| {
        w.activate_window();
        Section::default()
    });
    cx.simulate_resize(gpui::size(px(640.), px(420.)));
    cx.run_until_parked();
    let change = |cx: &mut VisualTestContext, open| {
        cx.update(|_, cx| {
            section.update(cx, |v, cx| {
                v.mounted = true;
                v.open = open;
                cx.notify();
            })
        });
        cx.run_until_parked();
        cx.debug_bounds("after-fold").unwrap().top()
    };
    let tick = |cx: &mut VisualTestContext, ms| {
        advance(cx, ms);
        cx.update(|w, cx| w.simulate_next_frame(cx));
        cx.run_until_parked();
        cx.debug_bounds("after-fold").unwrap().top()
    };
    assert_eq!(change(cx, true), px(160.));
    assert_eq!(change(cx, true), px(160.));
    assert_eq!(batch(cx), None);
    assert_eq!(change(cx, false), px(160.));
    let closing = tick(cx, 60);
    assert!(closing > px(10.) && closing < px(100.));
    assert_eq!(change(cx, true), closing);
    let opening = tick(cx, 80);
    assert!(opening > closing && opening < px(160.));
    assert_eq!(change(cx, false), opening);
    assert_eq!(tick(cx, 160), px(0.));
    assert_eq!(batch(cx), None);
    change(cx, true);
    assert_eq!(tick(cx, 225), px(160.));
    assert_eq!(batch(cx), None);
}

#[test]
fn waiting_wakes_once_and_a_quick_change_cannot_reuse_an_old_timer() {
    let mut app = TestAppContext::single();
    let (view, cx) = app.add_window_view(|_, _| Feedback::default());
    let set = |cx: &mut VisualTestContext, busy| {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.busy = busy;
                cx.notify();
            })
        });
        cx.run_until_parked();
        assert!(!cx.read(|cx| view.read(cx).shows_wait));
    };
    set(cx, true);
    advance(cx, 100);
    set(cx, false);
    set(cx, true);
    advance(cx, 149);
    assert!(!cx.read(|cx| view.read(cx).shows_wait));
    advance(cx, 1);
    assert!(cx.read(|cx| view.read(cx).shows_wait));
    assert_eq!(batch(cx), None);
    set(cx, false);
    advance(cx, 1000);
    assert!(!cx.read(|cx| view.read(cx).shows_wait));
}

#[test]
fn a_confirmation_expires_on_its_own_clock_without_a_second_interaction() {
    for reduced in [true, false] {
        let mut app = TestAppContext::single();
        app.update(|cx| cx.set_reduce_motion(reduced));
        let (view, cx) = app.add_window_view(|w, _| {
            w.activate_window();
            Feedback::default()
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.receipt.confirm("快捷键已更新", cx);
                cx.notify();
            })
        });
        cx.run_until_parked();
        advance(cx, 120);
        cx.update(|w, cx| w.simulate_next_frame(cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("save-confirmed").is_some());
        assert_eq!(batch(cx), None);
        advance(cx, 1780);
        assert_eq!(cx.debug_bounds("save-confirmed").is_none(), reduced);
        advance(cx, 100);
        cx.update(|w, cx| w.simulate_next_frame(cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("save-confirmed").is_none());
        assert_eq!(batch(cx), None);
    }
}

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
