//! GPUI TestPlatform, via tools/test-todo-ui.ps1 -Suite QR. Synthetic pixels
//! only. Neither the clipboard nor the link control is activated.
use super::*;
use gpui::{TestAppContext, VisualTestContext};
#[path = "../../../host/src/surface/qr/scan/poster.rs"]
mod poster;
use poster::{A, B, poster};

// QR version 1-L for "WIFI:S:demo;;". No credential or network access.
const WIFI: [u32; 21] = [
    0x1fc17f, 0x104541, 0x17475d, 0x17555d, 0x17595d, 0x104a41, 0x1fd57f, 0x0, 0x18e218, 0xfb5c1,
    0x12510e, 0x6369f, 0x14fead, 0x12be, 0x1fd9a2, 0x1056ef, 0x174467, 0x174ae0, 0x174757,
    0x105294, 0x1fd67a,
];

fn result<'a>(
    app: &'a mut TestAppContext,
    items: &[([u32; 21], bool)],
) -> (Entity<ResultView>, &'a mut VisualTestContext) {
    let (width, height, frame) = poster(items, 6);
    let (view, cx) =
        app.add_window_view(move |w, cx| ResultView::scan(width, height, frame, w, cx));
    cx.simulate_resize(gpui::size(px(480.), px(320.)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.loading);
        assert_eq!(v.choices.count(), items.len());
    });
    (view, cx)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    assert!(
        b.size.width > px(4.) && b.size.height > px(4.),
        "{id}: {b:?}"
    );
    let at = b.center();
    assert!(
        at.x < px(480.) && at.y < px(320.) && at.x > px(0.) && at.y > px(0.),
        "{id}: {b:?}"
    );
    cx.simulate_click(at, Default::default());
    cx.run_until_parked();
}

#[test]
fn changing_theme_keeps_the_selected_position_and_actions_inside_the_minimum_window() {
    use crate::palette::Palette;
    use highlighter_host::settings::Appearance;
    let mut app = TestAppContext::single();
    let (view, cx) = result(&mut app, &[(A, false), (B, true)]);
    cx.simulate_keystrokes("2");
    cx.run_until_parked();
    for (dark, compact, accent) in [(true, true, 0xf9c777), (false, false, 0x155fb0)] {
        cx.update(|w, cx| {
            Palette::preview(
                Appearance {
                    theme: if dark { 2 } else { 1 },
                    radius: if compact { 0 } else { 12 },
                    compact,
                    accent,
                },
                w,
            );
            view.update(cx, |_, cx| cx.notify());
        });
        cx.run_until_parked();
        cx.update(|w, cx| {
            let v = view.read(cx);
            let t = home::general::colors();
            assert!(v.choosing() && v.text.is_empty() && v.link.is_none());
            assert_eq!(v.choices.outline, Some((accent, t.on_primary)));
            let palette = Palette::current(w);
            assert_eq!(palette.soft, gpui::rgb(t.selected));
            assert_eq!(palette.on_soft, gpui::rgb(t.selected_ink));
            assert_eq!(palette.compact, compact);
        });
        let row = cx.debug_bounds("qr-position-1").unwrap();
        let confirm = cx.debug_bounds("qr-confirm").unwrap();
        assert!(row.left() >= confirm.right() && row.right() <= px(480.));
        assert!(row.top() > px(0.) && row.bottom() < px(320.));
        assert!(confirm.left() >= px(0.) && confirm.bottom() < px(320.));
    }
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).text.as_ref(), "B"));
}

#[test]
fn position_navigation_and_more_keep_the_confirmed_text() {
    let mut app = TestAppContext::single();
    let (view, cx) = result(&mut app, &[(A, false), (B, true)]);
    assert!(cx.debug_bounds("qr-copy").is_none());
    cx.simulate_keystrokes("2");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.choosing() && v.text.is_empty() && v.link.is_none());
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).text.as_ref(), "B"));
    click(cx, "qr-more");
    assert!(cx.debug_bounds("qr-more").is_none());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.loading && !v.choosing());
        assert_eq!(v.text.as_ref(), "B");
    });
    click(cx, "qr-change");
    assert!(cx.debug_bounds("qr-copy").is_none());
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    click(cx, "qr-confirm");
    cx.update(|_, cx| assert_eq!(view.read(cx).text.as_ref(), "A"));
}

#[test]
fn tab_to_close_does_not_confirm_the_hidden_position_on_enter() {
    let mut app = TestAppContext::single();
    let (view, cx) = result(&mut app, &[(WIFI, false)]);
    cx.simulate_keystrokes("tab enter");
    cx.run_until_parked();
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert!(!v.focus.is_focused(w));
        assert!(v.choosing() && v.text.is_empty() && v.link.is_none());
    });
    assert!(cx.debug_bounds("qr-copy").is_none());
}

#[test]
fn a_single_wifi_code_remains_hidden_until_explicit_confirmation() {
    let mut app = TestAppContext::single();
    let (view, cx) = result(&mut app, &[(WIFI, false)]);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.choosing() && v.choice_warning().is_some());
        assert!(v.text.is_empty() && v.link.is_none());
    });
    assert!(cx.debug_bounds("qr-copy").is_none());
    assert!(cx.debug_bounds("qr-link").is_none());
    click(cx, "qr-confirm");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.text.as_ref(), "WIFI:S:demo;;");
        assert!(v.link.is_none());
    });
    assert!(cx.debug_bounds("qr-copy").is_some());
    assert!(cx.debug_bounds("qr-link").is_none());
}

#[test]
fn ninth_position_is_reachable_without_dragging_the_list() {
    let mut app = TestAppContext::single();
    let mut items = [(A, false); 9];
    items[8] = (B, false);
    let (view, cx) = result(&mut app, &items);
    cx.simulate_keystrokes("9");
    cx.run_until_parked();
    click(cx, "qr-confirm");
    cx.update(|_, cx| assert_eq!(view.read(cx).text.as_ref(), "B"));
    click(cx, "qr-change");
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).text.as_ref(), "A"));
}
