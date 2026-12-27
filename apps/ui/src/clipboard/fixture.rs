//! GPUI TestPlatform only. No launch(), listener, session pipe, archive,
//! user settings, OS clipboard or paste destination. All input is synthetic.
use super::*;
use gpui::{ClipboardItem, Pixels, TestAppContext, VisualTestContext};

thread_local! {
    static EXCLUDE_UNKNOWN: Cell<bool> = const { Cell::new(false) };
    static LAST_PRIVATE: Cell<Option<bool>> = const { Cell::new(None) };
}

pub(super) fn policy() -> prefs::ClipboardPolicy {
    prefs::ClipboardPolicy {
        options: prefs::TEXT,
        limits: Default::default(),
        storage: Default::default(),
        excluded: if EXCLUDE_UNKNOWN.get() {
            vec!["excluded.exe".into()]
        } else {
            vec![]
        },
    }
}

// Only the native boundary changes. Mouse-down capture, release, async
// preparation, selection and policy checks still run in Panel.
pub(super) struct CopyTarget;

impl CopyTarget {
    pub(super) fn capture(w: &Window) -> Result<Self, &'static str> {
        Self.verify(w)?;
        Ok(Self)
    }

    pub(super) fn verify(&self, w: &Window) -> Result<(), &'static str> {
        w.is_window_active()
            .then_some(())
            .ok_or("inactive test window")
    }

    pub(super) fn panel_active(&self, w: &Window) -> bool {
        w.is_window_active()
    }
}

pub(super) fn prepare(content: &Content) -> Result<String, &'static str> {
    let Content::Text(text) = content else {
        panic!("unexpected nontext transfer")
    };
    Ok(text.clone())
}

pub(super) fn publish(
    text: String,
    target: &CopyTarget,
    w: &Window,
    private: bool,
    cx: &App,
) -> Result<Option<native::Published>, &'static str> {
    target.verify(w)?;
    LAST_PRIVATE.set(Some(private));
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    // TestPlatform never owns a Win32 receipt or a paste destination.
    Ok(None)
}

const SENTINEL: &str = "synthetic unrelated clipboard";
// The merge footer reuses the single-record task button's tab stop.
const COMPARE: &str = "clip-Todo";

fn panel<'a>(
    app: &'a mut TestAppContext,
    text: &[&str],
    width: f32,
    height: f32,
) -> (Entity<Panel>, &'a mut VisualTestContext) {
    EXCLUDE_UNKNOWN.set(false);
    LAST_PRIVATE.set(None);
    app.update(|cx| {
        bind_panel(cx);
        cx.write_to_clipboard(ClipboardItem::new_string(SENTINEL.to_owned()));
    });
    let (view, cx) = app.add_window_view(|w, cx| {
        let mut panel = Panel::new(w, cx);
        let mut first = None;
        for t in text.iter().rev() {
            first = Some(panel.history.add((*t).to_owned()).unwrap());
        }
        panel.refresh(first, cx);
        panel
    });
    cx.simulate_resize(size(px(width), px(height)));
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    cx.update(|w, cx| {
        assert!(w.is_window_active());
        assert_eq!(view.read(cx).rows.len(), text.len());
    });
    (view, cx)
}

fn clipboard(cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap())
}

fn key(cx: &mut VisualTestContext, keys: &'static str) {
    // The convenience helper dispatches key-down only. GPUI buttons also
    // require a matching key-up in the same focus generation.
    for key in keys.split_whitespace() {
        cx.simulate_keystrokes(key);
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
        });
        cx.run_until_parked();
    }
}

fn bounds(cx: &mut VisualTestContext, id: &'static str) -> Bounds<Pixels> {
    let rect = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    let size = cx.update(|w, _| w.viewport_size());
    assert!(
        rect.size.width > px(3.)
            && rect.size.height > px(3.)
            && rect.top() >= px(0.)
            && rect.left() >= px(0.)
            && rect.right() <= size.width + px(1.)
            && rect.bottom() <= size.height + px(1.),
        "{id} {rect:?} in {size:?}"
    );
    rect
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let at = bounds(cx, id).center();
    cx.simulate_click(at, Default::default());
    cx.run_until_parked();
}

fn compare(view: &Entity<Panel>, cx: &mut VisualTestContext) {
    // Stop::Todo has a different action outside the merge selection screen.
    cx.update(|_, cx| {
        let p = view.read(cx);
        assert!(!p.merge.as_ref().unwrap().reviewing());
    });
    click(cx, COMPARE);
}

fn pair(view: &Entity<Panel>, cx: &mut VisualTestContext, expected: [&str; 2]) {
    cx.update(|_, cx| {
        let p = view.read(cx);
        let mode = p.merge.as_ref().unwrap();
        assert_eq!(mode.shown_pair(), Some(expected));
        assert!(p.pending_copy.is_none() && !p.publishing);
    });
    assert_eq!(clipboard(cx), SENTINEL);
}

#[test]
fn compare_reverses_only_the_view_and_preserves_order_on_exit() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["A B\none", "A\tB\ntwo"], 380., 420.);
    click(cx, "clip-Merge");
    key(cx, "space down space");
    compare(&view, cx);
    pair(&view, cx, ["A·B⟨LF⟩", "A⇥B⟨LF⟩"]);
    assert!(bounds(cx, "diff-left").bottom() <= bounds(cx, "diff-right").top());
    click(cx, "clip-MergeSpace");
    pair(&view, cx, ["A⇥B⟨LF⟩", "A·B⟨LF⟩"]);
    click(cx, "clip-MergeComma");
    pair(&view, cx, ["A\tB\n", "A B\n"]);
    key(cx, "right");
    pair(&view, cx, ["two", "one"]);
    key(cx, "ctrl-enter ctrl-c");
    pair(&view, cx, ["two", "one"]);
    cx.simulate_resize(size(px(720.), px(500.)));
    cx.run_until_parked();
    assert!(bounds(cx, "diff-left").right() <= bounds(cx, "diff-right").left());
    key(cx, "escape");
    cx.update(|w, cx| {
        let p = view.read(cx);
        let m = p.merge.as_ref().unwrap();
        assert!(!m.reviewing());
        assert_eq!(m.number(p.rows[0]), Some(1));
        assert_eq!(m.number(p.rows[1]), Some(2));
        assert_eq!(p.nav.focused(w), Some(Stop::History));
    });
    compare(&view, cx);
    pair(&view, cx, ["A·B⟨LF⟩", "A⇥B⟨LF⟩"]);
    click(cx, "clip-MergeBack");
    key(cx, "escape");
    cx.update(|w, cx| {
        let p = view.read(cx);
        assert!(p.merge.is_none());
        assert_eq!(p.selected, Some(p.rows[0]));
        assert_eq!(p.nav.focused(w), Some(Stop::History));
    });
    assert_eq!(clipboard(cx), SENTINEL);
}

#[test]
fn reverse_pick_order_keyboard_compare_and_blur_do_not_publish_text() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["alpha", "beta", "gamma"], 404., 500.);
    key(cx, "ctrl-m down space up space");
    bounds(cx, COMPARE);
    key(cx, "tab");
    cx.update(|w, cx| assert_eq!(view.read(cx).nav.focused(w), Some(Stop::Todo)));
    key(cx, "enter");
    pair(&view, cx, ["beta", "alpha"]);
    key(cx, "tab space");
    pair(&view, cx, ["alpha", "beta"]);
    cx.deactivate_window();
    cx.update(|_, cx| {
        let p = view.read(cx);
        assert!(p.merge.is_none());
        assert!(p.pending_copy.is_none() && !p.publishing);
    });
    assert_eq!(clipboard(cx), SENTINEL);
}

#[test]
fn local_date_can_copy_only_the_conversion_or_selected_original() {
    const DATE: &str = "2026-12-31T18:30Z";
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &[DATE], 380., 420.);
    key(cx, "ctrl-p ctrl-a");
    click(cx, "clip-Moment");
    cx.update(|_, cx| assert!(view.read(cx).sheet.converting_time()));
    key(cx, "ctrl-enter ctrl-shift-c");
    assert_eq!(clipboard(cx), SENTINEL);
    click(cx, "clip-MomentCopy");
    assert_eq!(clipboard(cx), "2027-01-01 周五 02:30 +08:00");
    assert_eq!(LAST_PRIVATE.get(), Some(false));
    key(cx, "ctrl-c");
    assert_eq!(clipboard(cx), DATE);
    key(cx, "escape");
    cx.update(|_, cx| {
        let p = view.read(cx);
        assert!(p.preview && !p.sheet.converting_time());
        assert_eq!(p.selected_text().as_deref(), Some(DATE));
    });
    key(cx, "escape");
    cx.update(|_, cx| assert!(!view.read(cx).preview));
}

#[test]
fn double_click_unix_value_then_switch_units_without_copying_the_record() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["1798741800 extra words"], 380., 420.);
    key(cx, "ctrl-p");
    let rect = bounds(cx, "clip-detail-text");
    let at = rect.origin + gpui::point(px(12.), px(8.));
    cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        modifiers: Default::default(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    assert!(cx.debug_bounds("clip-Moment").is_none());
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).selected_text().as_deref(), Some("1798741800")));
    click(cx, "clip-Moment");
    assert!(cx.debug_bounds("clip-MomentCopy").is_none());
    click(cx, "clip-UnixSeconds");
    cx.update(|_, cx| {
        let scroll = view.read(cx).nav.scroll.bounds();
        assert!(scroll.size.height >= px(19.), "text viewport {scroll:?}");
    });
    click(cx, "clip-Copy");
    click(cx, "clip-Paste");
    key(cx, "ctrl-enter");
    assert_eq!(clipboard(cx), SENTINEL);
    click(cx, "clip-MomentCopy");
    assert_eq!(clipboard(cx), "2027-01-01 周五 02:30:00 +08:00");
    click(cx, "clip-UnixMillis");
    click(cx, "clip-MomentCopy");
    assert_eq!(clipboard(cx), "1970-01-22 周四 03:39:01.800 +08:00");
    click(cx, "clip-MomentClose");
    key(cx, "ctrl-c");
    assert_eq!(clipboard(cx), "1798741800");
}

#[test]
fn keyboard_focus_follows_moment_and_never_falls_through_to_paste() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["2026-12-31 18:30 UTC"], 404., 500.);
    key(cx, "ctrl-p ctrl-a tab");
    cx.update(|w, cx| assert_eq!(view.read(cx).nav.focused(w), Some(Stop::Moment)));
    key(cx, "enter");
    cx.update(|w, cx| assert_eq!(view.read(cx).nav.focused(w), Some(Stop::MomentCopy)));
    key(cx, "ctrl-enter");
    assert_eq!(clipboard(cx), SENTINEL);
    key(cx, "shift-enter");
    assert_eq!(clipboard(cx), "2027-01-01 周五 02:30 +08:00");
    assert_eq!(LAST_PRIVATE.get(), Some(true));
    cx.update(|_, cx| assert_eq!(view.read(cx).status, "已复制并标记跳过历史"));
    key(cx, "escape");
    cx.update(|w, cx| assert_eq!(view.read(cx).nav.focused(w), Some(Stop::Moment)));
}

#[test]
fn changed_shift_or_focus_after_mouse_down_cannot_commit_a_time_copy() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["2026-12-31 18:30 UTC"], 404., 500.);
    key(cx, "ctrl-p ctrl-a");
    click(cx, "clip-Moment");
    let at = bounds(cx, "clip-MomentCopy").center();
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::shift());
    cx.update(|_, cx| assert!(view.read(cx).pending_copy.is_some()));
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| assert!(view.read(cx).pending_copy.is_none()));
    assert_eq!(clipboard(cx), SENTINEL);
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| assert!(view.read(cx).pending_copy.is_some()));
    key(cx, "tab");
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| assert!(view.read(cx).pending_copy.is_none()));
    assert_eq!(clipboard(cx), SENTINEL);
}

#[test]
fn new_exclusion_revokes_both_the_comparison_and_a_previously_armed_copy() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["2026-12-31 18:30 UTC", "second"], 404., 500.);
    key(cx, "ctrl-m space down space");
    compare(&view, cx);
    cx.update(|_, cx| assert!(view.read(cx).merge.as_ref().unwrap().reviewing()));
    EXCLUDE_UNKNOWN.set(true);
    click(cx, "clip-MergeSpace");
    cx.update(|_, cx| assert!(!view.read(cx).merge.as_ref().unwrap().reviewing()));
    assert_eq!(clipboard(cx), SENTINEL);
    EXCLUDE_UNKNOWN.set(false);
    key(cx, "escape ctrl-p ctrl-a");
    click(cx, "clip-Moment");
    let at = bounds(cx, "clip-MomentCopy").center();
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| assert!(view.read(cx).pending_copy.is_some()));
    EXCLUDE_UNKNOWN.set(true);
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| assert!(view.read(cx).pending_copy.is_none()));
    assert_eq!(clipboard(cx), SENTINEL);
}

fn check_source_line(view: &Entity<Panel>, cx: &mut VisualTestContext) {
    bounds(cx, "clip-MomentCopy");
    let line = bounds(cx, "clip-detail-text");
    let (scroll, list) = cx.update(|_, cx| {
        let p = view.read(cx);
        (p.nav.scroll.bounds(), p.list.viewport_bounds())
    });
    let viewport = scroll.intersect(&list);
    assert!(
        line.top() >= viewport.top() && line.bottom() <= viewport.bottom() + px(1.),
        "line {line:?} viewport {scroll:?} list {list:?}"
    );
}

#[test]
fn a_millisecond_conversion_keeps_the_first_line_visible_at_minimum_size() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["1798741800123", "other row"], 380., 420.);
    key(cx, "ctrl-p ctrl-a");
    click(cx, "clip-Moment");
    click(cx, "clip-UnixMillis");
    check_source_line(&view, cx);
    click(cx, "clip-MomentCopy");
    assert_eq!(clipboard(cx), "2027-01-01 周五 02:30:00.123 +08:00");
    key(cx, "down");
    cx.update(|_, cx| {
        let p = view.read(cx);
        assert_eq!(p.selected, Some(p.rows[1]));
        assert!(!p.preview && !p.sheet.converting_time());
    });
    assert!(cx.debug_bounds("clip-MomentCopy").is_none());
}

#[test]
fn unrelated_arrival_disarms_the_press_but_preserves_the_selected_value() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["1798741800123"], 380., 420.);
    key(cx, "ctrl-p ctrl-a");
    click(cx, "clip-Moment");
    click(cx, "clip-UnixMillis");
    let at = bounds(cx, "clip-MomentCopy").center();
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| {
        view.update(cx, |p, cx| {
            assert!(p.pending_copy.is_some());
            let other = p.history.add("unrelated".to_owned()).unwrap();
            p.rebuild(Change::Background(other), cx);
        });
    });
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = view.read(cx);
        assert!(p.pending_copy.is_none() && p.recent.is_some());
        assert_eq!(p.selected_text().as_deref(), Some("1798741800123"));
    });
    assert_eq!(clipboard(cx), SENTINEL);
    check_source_line(&view, cx);
    click(cx, "clip-MomentCopy");
    assert_eq!(clipboard(cx), "2027-01-01 周五 02:30:00.123 +08:00");
}

#[test]
fn missing_offset_offers_no_result_and_reselecting_restores_focus() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["2026-12-31 18:30"], 380., 420.);
    key(cx, "ctrl-p ctrl-a tab enter");
    cx.update(|w, cx| assert_eq!(view.read(cx).nav.focused(w), Some(Stop::MomentClose)));
    assert!(cx.debug_bounds("clip-MomentCopy").is_none());
    key(cx, "ctrl-enter ctrl-shift-c");
    assert_eq!(clipboard(cx), SENTINEL);
    key(cx, "ctrl-a");
    cx.update(|w, cx| {
        let p = view.read(cx);
        assert!(!p.sheet.converting_time() && p.preview);
        assert!(
            matches!(p.nav.focused(w), Some(Stop::Moment | Stop::History)),
            "{:?}",
            p.nav.focused(w)
        );
    });
    assert_eq!(clipboard(cx), SENTINEL);
}
