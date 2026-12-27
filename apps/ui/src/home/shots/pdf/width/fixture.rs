//! No native file chooser or catalog. Reflow is real, the roll is uniform.
use super::*;
use crate::home::shots::fixture::{bounds, click, escape, page};
use gpui::{TestAppContext, VisualTestContext};

pub(super) fn scan(item: Item, stop: &AtomicBool) -> Result<WidthPages, &'static str> {
    assert!(!stop.load(Ordering::Relaxed));
    WidthPages::synthetic(item)
}

pub(super) fn pixels(item: &Item, top: u32, height: u32, stop: &AtomicBool) -> Option<Vec<u8>> {
    assert!(top + height <= item.height);
    (!stop.load(Ordering::Relaxed)).then(|| vec![255; (item.width * height * 4) as usize])
}

fn open(
    app: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (Entity<Gallery>, &mut VisualTestContext) {
    let (view, cx) = page(app, width, height);
    cx.update(|w, cx| {
        view.update(cx, |g, cx| {
            g.pdf = Some(Review {
                pages: vec![Page {
                    item: Item::synthetic("roll", 1080, 5600),
                    available: true,
                }],
                start: 0,
                images: Default::default(),
                loading: None,
                offer_width: true,
                width: None,
            });
            w.focus(&g.focus, cx);
            cx.notify();
        });
    });
    click(cx, "pdf-paginate");
    bounds(cx, "pdf-whole");
    bounds(cx, "pdf-save-width");
    (view, cx)
}

fn current(view: &Entity<Gallery>, cx: &mut VisualTestContext) -> (usize, Vec<u32>) {
    cx.update(|_, cx| {
        let state = view.read(cx).pdf.as_ref().unwrap().width.as_ref().unwrap();
        (state.cut, state.plan.as_ref().unwrap().ends().to_vec())
    })
}

#[test]
fn adjusting_reflows_only_later_pages_then_escape_leaves_the_editor() {
    let mut app = TestAppContext::single();
    let (view, cx) = open(&mut app, 990., 680.);
    let (index, initial) = current(&view, cx);
    assert_eq!(index, 0);
    assert_eq!(initial.len(), 4);
    click(cx, "up1");
    let (_, adjusted) = current(&view, cx);
    assert_eq!(adjusted[0] + 1, initial[0]);
    click(cx, "next");
    assert_eq!(current(&view, cx).0, 1);
    click(cx, "up50");
    let (_, second) = current(&view, cx);
    assert_eq!(second[0], adjusted[0]);
    assert_eq!(second[1] + 50, adjusted[1]);
    click(cx, "pdf-auto");
    assert_eq!(current(&view, cx), (1, adjusted));
    click(cx, "prev");
    click(cx, "down1");
    assert_eq!(current(&view, cx), (0, initial));
    escape(cx);
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).pdf.is_none()));
}

#[test]
fn switching_to_whole_and_back_does_not_orphan_keyboard_focus() {
    let mut app = TestAppContext::single();
    let (view, cx) = open(&mut app, 530., 330.);
    click(cx, "pdf-whole");
    assert!(cx.debug_bounds("pdf-paginate").is_some());
    escape(cx);
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).pdf.is_none()));
}

#[test]
fn escape_after_entering_pagination_or_reaching_either_end() {
    for steps in [vec![], vec!["next", "next"], vec!["next", "prev"]] {
        let mut app = TestAppContext::single();
        let (view, cx) = open(&mut app, 990., 680.);
        for &id in &steps {
            click(cx, id);
        }
        escape(cx);
        cx.run_until_parked();
        cx.update(|_, cx| assert!(view.read(cx).pdf.is_none(), "steps {steps:?}"));
    }
}

fn second_click(cx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Default::default(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Default::default(),
        click_count: 2,
    });
    cx.run_until_parked();
}

#[test]
fn double_click_does_not_skip_a_cut() {
    let mut app = TestAppContext::single();
    let (view, cx) = open(&mut app, 990., 680.);
    let at = bounds(cx, "next").center();
    click(cx, "next");
    assert_eq!(current(&view, cx).0, 1);
    second_click(cx, at);
    assert_eq!(current(&view, cx).0, 1);
}

#[test]
fn consecutive_fine_adjustments_each_apply_in_both_directions() {
    let mut app = TestAppContext::single();
    let (view, cx) = open(&mut app, 990., 680.);
    let (_, original) = current(&view, cx);
    for (id, amount) in [("up1", -1), ("up50", -50), ("down50", 50), ("down1", 1)] {
        let first = current(&view, cx).1[0];
        let at = bounds(cx, id).center();
        click(cx, id);
        assert_eq!(
            current(&view, cx).1[0],
            first.checked_add_signed(amount).unwrap()
        );
        second_click(cx, at);
        assert_eq!(
            current(&view, cx).1[0],
            first.checked_add_signed(2 * amount).unwrap()
        );
    }
    assert_eq!(current(&view, cx), (0, original));
}

#[test]
fn seam_click_uses_the_drawn_band_and_drag_cancellation_preserves_the_cut() {
    let mut app = TestAppContext::single();
    let (view, cx) = open(&mut app, 1000., 680.);
    let (_, original) = current(&view, cx);
    let rect = cx.update(|_, cx| {
        let s = view.read(cx).pdf.as_ref().unwrap().width.as_ref().unwrap();
        s.band.as_ref().unwrap().bounds.get()
    });
    assert!(rect.size.height > px(100.));
    let target = rect.center() - point(px(0.), rect.size.height / 8.);
    cx.simulate_mouse_down(target, MouseButton::Left, Default::default());
    cx.update(|_, cx| {
        view.update(cx, |g, cx| {
            assert!(g.width_edit().unwrap().drag.is_some());
            g.cancel_cut_drag(cx);
        });
    });
    cx.simulate_mouse_up(target, MouseButton::Left, Default::default());
    cx.run_until_parked();
    assert_eq!(current(&view, cx).1, original);
    cx.simulate_click(target, Default::default());
    cx.run_until_parked();
    let (_, now) = current(&view, cx);
    assert!(original[0] - now[0] >= 33 && original[0] - now[0] <= 34);
    assert_eq!(*now.last().unwrap(), 5600);
}
