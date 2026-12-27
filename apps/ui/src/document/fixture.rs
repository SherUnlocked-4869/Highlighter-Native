//! Test the layout with an in-memory source and no recognition destination.
use super::*;
use gpui::TestAppContext;

#[test]
fn minimum_width_switches_between_source_and_review_without_submitting() {
    let mut app = TestAppContext::single();
    app.update(input::bind);
    let (view, cx) = app.add_window_view(|w, cx| {
        Document::panel(
            160,
            96,
            vec![255; 160 * 96 * 4],
            None,
            Default::default(),
            w,
            cx,
        )
    });
    cx.simulate_resize(size(px(480.), px(440.)));
    cx.run_until_parked();
    for (label, result) in [("doc-after", true), ("doc-before", false)] {
        let button = cx.debug_bounds(label).unwrap();
        let close = cx.debug_bounds("doc-close").unwrap();
        assert!(button.left() > px(0.) && button.right() < close.left());
        assert!(close.right() <= px(480.) && close.size == size(px(32.), px(32.)));
        cx.simulate_click(button.center(), Default::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            let doc = view.read(cx);
            assert_eq!(doc.show_result, result);
            assert!(doc.review && !doc.busy() && doc.queue.is_empty());
            assert_eq!(doc.regions.len(), 1);
        });
        if result {
            let submit = cx.debug_bounds("doc-start-1").unwrap();
            assert!(
                submit.right() <= px(480.) && submit.bottom() <= px(440. - 58.),
                "{submit:?}"
            );
        }
    }
    cx.simulate_resize(size(px(1024.), px(720.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("doc-after").is_none());
    assert!(cx.debug_bounds("doc-start-1").is_some());
}
