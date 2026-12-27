//! Production review panes with a blank anonymous image, no native host or
//! translation service. Run with tools/test-todo-ui.ps1 -Suite Review.
use super::*;
use gpui::{MouseButton, TestAppContext, VisualTestContext};
use highlighter_host::comparison::audit::Audit;
use tests::sample;

fn mismatch(id: usize, value: &str) -> Row {
    let mut row = sample(id, "15", value);
    row.audit = Some(Audit {
        corrected: true,
        missing: vec![("15".into(), 1)],
        extra: vec![(value.into(), 1)],
        more: false,
    });
    row
}

fn panel(
    app: &mut TestAppContext,
    items: Vec<Row>,
    width: f32,
    height: f32,
) -> (
    Entity<Review>,
    &mut VisualTestContext,
    async_channel::Receiver<Request>,
) {
    app.update(input::bind);
    let (commands, inbox) = async_channel::bounded(8);
    let (view, cx) = app.add_window_view(move |w, cx| {
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        Review {
            focus,
            active: items[0].id,
            list: ListState::new(items.len(), ListAlignment::Top, px(180.)),
            items,
            commands,
            edit: None,
            status: String::new(),
            batch: batch::Batch::default(),
            checks: audit::Checks::default(),
            font: 16,
            source: false,
            pending_scroll: false,
            selection: text::Selection::default(),
            hidden: false,
            initial_rect: [0, 0, width as i32, height as i32],
            split: 0.5,
            split_drag: None,
            picture: Picture::new(Image::synthetic(240, 160).unwrap(), None),
            announced: true,
            returning: false,
        }
    });
    cx.simulate_resize(size(px(width), px(height)));
    cx.run_until_parked();
    (view, cx, inbox)
}

fn target(cx: &mut VisualTestContext, name: &'static str) -> gpui::Point<gpui::Pixels> {
    let b = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"));
    let size = cx.update(|w, _| w.viewport_size());
    assert!(
        b.size.height >= px(4.) && b.size.width >= px(4.),
        "{name} {b:?}"
    );
    let p = b.center();
    assert!(
        p.x > px(0.) && p.y > px(0.) && p.x < size.width && p.y < size.height,
        "{name} {b:?} {size:?}"
    );
    p
}

fn click(cx: &mut VisualTestContext, name: &'static str) {
    let p = target(cx, name);
    cx.simulate_click(p, Default::default());
    cx.run_until_parked();
}

fn changed(view: &Entity<Review>, cx: &mut VisualTestContext, item: Row, saved: bool) {
    cx.update(|w, cx| {
        view.update(cx, |review, cx| {
            review.receive(
                Update::Changed {
                    index: item.id,
                    item,
                    error: None,
                    saved,
                },
                w,
                cx,
            );
        })
    });
    cx.run_until_parked();
}

#[test]
fn next_reveals_a_distant_paragraph_and_ignore_never_submits_a_command() {
    for (width, height) in [(350., 500.), (680., 500.), (1080., 730.)] {
        let mut app = TestAppContext::single();
        let mut items: Vec<Row> = (0..40).map(|i| sample(i, "符合", "OK")).collect();
        items[2] = mismatch(2, "150");
        items[2].skipped = true;
        items[13] = sample(13, "缺译", "");
        items[37] = mismatch(37, "160");
        let (view, cx, inbox) = panel(&mut app, items, width, height);
        cx.simulate_keystrokes("ctrl-a");
        click(cx, "review-next-audit");
        cx.update(|_, cx| {
            let review = view.read(cx);
            assert_eq!(review.active, 37);
            assert!(review.selection.copy(&review.items).is_none());
        });
        click(cx, "ignore-audit-37");
        assert!(
            cx.debug_bounds("review-next-audit").is_none(),
            "{width} × {height}"
        );
        assert!(inbox.is_empty());
        cx.simulate_keystrokes("ctrl-a");
        cx.update(|_, cx| {
            let review = view.read(cx);
            assert!(
                review.selection.copy(&review.items).is_some(),
                "dismiss lost keyboard focus"
            );
        });
        changed(&view, cx, mismatch(37, "161"), false);
        click(cx, "review-next-audit");
        assert!(cx.debug_bounds("ignore-audit-37").is_some());
        assert!(inbox.is_empty());
    }
}

#[test]
fn editing_blocks_navigation_and_rechecks_only_after_a_reply() {
    let mut app = TestAppContext::single();
    let (view, cx, inbox) = panel(&mut app, vec![mismatch(2, "150")], 960., 700.);
    click(cx, "编辑-2");
    assert!(cx.debug_bounds("review-next-audit").is_none());
    assert!(cx.debug_bounds("ignore-audit-2").is_none());
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("15");
    cx.simulate_keystrokes("ctrl-enter");
    cx.run_until_parked();
    assert!(matches!(inbox.try_recv(), Ok(Request::Edit(2, value)) if value=="15"));
    cx.update(|_, cx| assert!(view.read(cx).edit.as_ref().unwrap().saving));
    let mut corrected = sample(2, "15", "15");
    corrected.edited = true;
    corrected.audit = Some(Audit {
        corrected: true,
        missing: vec![],
        extra: vec![],
        more: false,
    });
    changed(&view, cx, corrected, true);
    cx.update(|w, cx| {
        let review = view.read(cx);
        assert!(review.edit.is_none() && review.focus.is_focused(w));
        assert!(review.checks.hint(&review.items[0]).is_none());
    });
    assert!(inbox.is_empty());
}

#[test]
fn changing_a_translation_during_a_pointer_press_cannot_ignore_its_new_warning() {
    let mut app = TestAppContext::single();
    let (view, cx, inbox) = panel(&mut app, vec![mismatch(2, "150")], 1080., 730.);
    let p = target(cx, "ignore-audit-2");
    cx.simulate_mouse_down(p, MouseButton::Left, Default::default());
    changed(&view, cx, mismatch(2, "160"), false);
    cx.simulate_mouse_up(p, MouseButton::Left, Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("ignore-audit-2").is_some());
    click(cx, "ignore-audit-2");
    assert!(cx.debug_bounds("ignore-audit-2").is_none());
    assert!(inbox.is_empty());
}
