//! Only the problem dropdown. TestPlatform owns the keyboard and the view,
//! and no shortcut registration, trigger or settings writer is connected.
use super::*;
use gpui::{TestAppContext, VisualTestContext};

const F2: usize = 0x71 << 16;
const F3: usize = 0x72 << 16;
struct Problems {
    keys: Keys,
    picker: Picker,
    selected: Option<&'static str>,
    recording: bool,
}

impl Render for Problems {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = Snapshot::read(64, false, &self.keys).unwrap();
        let mut surface = div().size_full().flex().flex_col().items_end().p(px(12.));
        for row in snapshot.visible_problems(&self.picker) {
            surface = surface.children(snapshot.problem_button(
                row.0,
                &self.picker,
                !self.recording,
                cx,
                |panel, choice, _, _| {
                    panel.selected = Snapshot::read(64, false, &panel.keys)
                        .and_then(|current| choice.resolve(current));
                },
            ));
        }
        surface
    }
}

fn panel(app: &mut TestAppContext) -> (Entity<Problems>, &mut VisualTestContext) {
    app.update(input::bind);
    let mut keys = [ANSWERED; KEY_COMMANDS.len()];
    keys[index(CAPTURE).unwrap()] |= F2;
    keys[index(REGION_FULL).unwrap()] |= F2 | UNREGISTERED | UNSAVED;
    keys[index(CLIPBOARD).unwrap()] |= F3 | UNREGISTERED;
    let (view, cx) = app.add_window_view(|w, cx| Problems {
        keys,
        picker: Picker::new(w, cx),
        selected: None,
        recording: false,
    });
    cx.simulate_resize(size(px(360.), px(255.)));
    cx.run_until_parked();
    (view, cx)
}

fn hit(cx: &mut VisualTestContext, name: &'static str) {
    let bounds = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"));
    assert!(bounds.size.width > px(12.) && bounds.size.height > px(12.));
    assert!(
        bounds.left() >= px(0.) && bounds.right() <= px(360.),
        "{bounds:?}"
    );
    assert!(
        bounds.top() >= px(0.) && bounds.bottom() <= px(255.),
        "{bounds:?}"
    );
    cx.simulate_click(bounds.center(), Default::default());
    cx.run_until_parked();
}

#[test]
fn escape_and_keyboard_navigation_preserve_the_published_shortcuts() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app);
    let before = cx.update(|_, cx| view.read(cx).keys);
    hit(cx, "shortcut-issue-4");
    assert!(cx.debug_bounds("filter-option-1").is_some());
    assert!(cx.debug_bounds("filter-option-2").is_none());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|w, cx| {
        let state = view.read(cx);
        assert!(state.picker.trigger_focused(w) && !state.picker.is_open());
        assert!(state.selected.is_none());
    });
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert!(cx.debug_bounds("filter-panel").is_some());
    cx.simulate_keystrokes("end enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let state = view.read(cx);
        assert_eq!(state.selected, Some("截取全屏"));
        assert!(!state.picker.is_open());
        assert_eq!(state.keys, before);
    });
}

#[test]
fn resolving_the_current_issue_cannot_reopen_a_stale_menu() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app);
    hit(cx, "shortcut-issue-4");
    assert!(cx.debug_bounds("filter-panel").is_some());
    let original = cx.update(|_, cx| {
        view.update(cx, |p, cx| {
            let original = p.keys;
            p.keys[index(REGION_FULL).unwrap()] = ANSWERED;
            cx.notify();
            original
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("shortcut-issue-4").is_none());
    assert!(cx.debug_bounds("filter-panel").is_none());
    cx.update(|_, cx| {
        view.update(cx, |p, cx| {
            p.keys = original;
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("shortcut-issue-4").is_some());
    assert!(cx.debug_bounds("filter-panel").is_none());
    cx.update(|_, cx| assert!(view.read(cx).selected.is_none()));
}

#[test]
fn pointer_navigation_cannot_switch_to_unrelated_keys_or_survive_recording() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app);
    hit(cx, "shortcut-issue-33");
    hit(cx, "filter-option-0");
    cx.update(|_, cx| assert_eq!(view.read(cx).selected, Some("区域截图")));
    hit(cx, "shortcut-issue-4");
    assert!(cx.debug_bounds("filter-panel").is_some());
    cx.update(|_, cx| {
        view.update(cx, |p, cx| {
            p.recording = true;
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("filter-panel").is_none());
    hit(cx, "shortcut-issue-4");
    cx.update(|_, cx| {
        assert!(!view.read(cx).picker.is_open());
        assert_eq!(view.read(cx).selected, Some("区域截图"));
    });
}
