//! No native window, OCR, file picker or export job is started.
use super::*;
use gpui::{TestAppContext, VisualTestContext};

fn hit(cx: &mut VisualTestContext, id: &'static str) {
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    assert!(b.left() >= px(0.) && b.right() <= px(720.), "{id} {b:?}");
    assert!(b.top() >= px(0.) && b.bottom() <= px(560.), "{id} {b:?}");
    cx.simulate_click(b.center(), Default::default());
    cx.run_until_parked();
}

#[test]
fn mode_changes_and_undo_respect_the_locked_state_at_minimum_size() {
    let mut app = TestAppContext::single();
    app.update(input::bind);
    let (view, cx) =
        app.add_window_view(|w, cx| Editor::panel(Source::new(RgbaImage::new(320, 180)), w, cx));
    cx.simulate_resize(size(px(720.), px(560.)));
    cx.run_until_parked();
    for id in [
        "mode-0",
        "mode-1",
        "mode-2",
        "open-source",
        "fit",
        "actual",
        "close-split",
    ] {
        let b = cx.debug_bounds(id).unwrap();
        assert!(
            b.top() >= px(0.) && b.bottom() <= px(58.) && b.right() <= px(720.),
            "{id} {b:?}"
        );
    }
    hit(cx, "mode-1");
    hit(cx, "axis-2");
    view.update_in(cx, |editor, _, cx| {
        assert!(editor.plan.mode == Mode::Equal && editor.plan.axis == 2);
        assert_eq!(editor.past.len(), 2);
        editor.pending = true;
        cx.notify();
    });
    cx.run_until_parked();
    hit(cx, "mode-2");
    hit(cx, "undo");
    hit(cx, "all");
    view.update_in(cx, |editor, _, cx| {
        assert!(editor.plan.mode == Mode::Equal && editor.plan.axis == 2);
        assert!(editor.plan.chosen.iter().all(|on| *on));
        assert_eq!(editor.past.len(), 2);
        editor.pending = false;
        cx.notify();
    });
    cx.run_until_parked();
    hit(cx, "undo");
    hit(cx, "all");
    cx.update(|_, cx| {
        let editor = view.read(cx);
        assert_eq!(editor.plan.axis, 0);
        assert_eq!(editor.future.len(), 1);
        assert!(editor.plan.chosen.iter().all(|on| !*on));
    });
}
