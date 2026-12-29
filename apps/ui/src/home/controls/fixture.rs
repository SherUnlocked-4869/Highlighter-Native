//! A synthetic settings panel on GPUI TestPlatform. No application state,
//! user preferences, device queries or settings writers are connected.
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use highlighter_host::settings::Appearance;

struct Sample {
    style: Appearance,
    bottom: bool,
    picker: Picker,
    count: usize,
    selected: usize,
    checked: bool,
    rail: RangeSlider,
    value: u32,
}

impl Render for Sample {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        general::apply(self.style, w);
        let picker = self
            .picker
            .button(
                "sample-options",
                "Mode".into(),
                format!("Option {}", self.selected),
                148.,
                true,
                Some(self.selected.to_string()),
                || {
                    (0..self.count)
                        .map(|i| {
                            (
                                Some(i.to_string()),
                                format!("A long option name for the narrow window {i}"),
                            )
                        })
                        .collect()
                },
                |this, key, _, cx| {
                    this.selected = key.unwrap().parse().unwrap();
                    cx.notify();
                },
                cx,
            )
            .debug_selector(|| "sample-trigger".into());
        let row = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(picker)
            .child(icon_action("sample-before", "Previous", "\u{e76b}", false))
            .child(
                check_control("sample-check", "All", self.checked, true).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.checked = !this.checked;
                        cx.notify();
                    },
                )),
            );
        let controls = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                self.rail
                    .view(
                        "sample-rail",
                        self.value,
                        true,
                        cx.listener(|this, &next, _, cx| {
                            this.value = next;
                            cx.notify();
                        }),
                    )
                    .w(px(140.))
                    .debug_selector(|| "sample-track".into()),
            )
            .child(
                segments()
                    .child(segment("sample-tab", "One", true))
                    .debug_selector(|| "sample-strip".into()),
            )
            .child(crate::panel_chrome::close("sample-close"));
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .when(self.bottom, |d| d.flex_col_reverse())
            .px(px(12.))
            .pt(px(58.))
            .pb(px(12.))
            .on_key_down(tab_navigation)
            .child(row)
            .child(controls)
    }
}

fn panel(
    app: &mut TestAppContext,
    compact: bool,
    bottom: bool,
    count: usize,
) -> (Entity<Sample>, &mut VisualTestContext) {
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
    });
    let (view, cx) = app.add_window_view(|w, cx| Sample {
        style: Appearance {
            theme: if compact { 2 } else { 1 },
            radius: if compact { 0 } else { 13 },
            accent: if compact { 0xf9c777 } else { 0x155fb0 },
            compact,
        },
        bottom,
        count,
        picker: Picker::new(w, cx),
        selected: 0,
        checked: false,
        rail: RangeSlider::new("Radius", 0, 20),
        value: 10,
    });
    cx.simulate_resize(size(px(304.), px(270.)));
    cx.run_until_parked();
    (view, cx)
}

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Bounds<gpui::Pixels> {
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"))
}

fn press(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).unwrap(),
    });
    cx.run_until_parked();
}

#[test]
fn nested_page_transitions_never_move_controls_or_popup_anchors() {
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Probe {
        samples: Rc<RefCell<Vec<Bounds<gpui::Pixels>>>>,
        showing: bool,
    }
    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let samples = self.samples.clone();
            let anchor = div()
                .w(px(148.))
                .h(px(32.))
                .child(gpui::canvas(
                    move |bounds, _, _| samples.borrow_mut().push(bounds),
                    |_, _, _, _| {},
                ).size_full());
            let section = crate::motion::feedback(div().child(anchor), "test-message");
            div().size_full().pt(px(52.)).pl(px(16.)).when(self.showing, |root| {
                root.child(crate::motion::feedback(div().child(section), "test-feedback"))
            })
        }
    }

    for reduced in [false, true] {
        let mut app = TestAppContext::single();
        app.update(|cx| cx.set_reduce_motion(reduced));
        let samples = Rc::new(RefCell::new(Vec::new()));
        let (probe, cx) = app.add_window_view(|w, _| {
            w.activate_window();
            Probe { samples: samples.clone(), showing: false }
        });
        cx.simulate_resize(size(px(680.), px(450.)));
        cx.run_until_parked();
        cx.update(|w, cx| {
            assert!(w.is_window_active());
            probe.update(cx, |p, cx| {
                p.showing = true;
                cx.notify();
            })
        });
        cx.run_until_parked();
        cx.update(|w, cx| w.simulate_next_frame(cx));
        cx.run_until_parked();
        cx.update(|w, cx| {
            cx.set_reduce_motion(true);
            w.refresh();
        });
        cx.run_until_parked();
        let frames = samples.borrow();
        assert!(frames.len() >= 2);
        for bounds in frames.iter() {
            assert_eq!(bounds.origin, gpui::point(px(16.), px(52.)));
            assert_eq!(bounds.size, size(px(148.), px(32.)));
        }
    }
}

#[test]
fn popup_respects_square_corners_and_system_contrast_colors() {
    for (compact, contrast) in [(false, false), (true, false), (false, true)] {
        let sample = contrast.then(|| crate::tones::Tones::sample_contrast(true));
        crate::tones::with_sample_colors(sample, || {
            let mut app = TestAppContext::single();
            let (_view, cx) = panel(&mut app, compact, false, 3);
            let trigger = bounds(cx, "sample-trigger");
            cx.simulate_click(trigger.center(), Default::default());
            cx.run_until_parked();
            let menu = bounds(cx, "filter-panel");
            cx.update(|w, _| {
                let scale = w.scale_factor();
                let rect = menu.scale(scale);
                let expected = if compact || contrast { 0. } else { 8. * scale };
                let quads = w.painted_quads();
                // GPUI paints an unrounded center and clipped edge strips.
                let at = |point| {
                    quads
                        .iter()
                        .find(|q| {
                            q.bounds == rect
                                && q.content_mask.bounds.contains(&point)
                                && q.background.as_solid().is_some_and(|c| c.a > 0.)
                        })
                        .unwrap()
                };
                let corners = at(rect.origin).corner_radii;
                assert_eq!(corners.top_left.0, expected);
                assert_eq!(corners.bottom_right.0, expected);
                if let Some(t) = sample {
                    let fill = at(rect.center()).background.as_solid().unwrap();
                    assert_eq!(fill, gpui::Hsla::from(gpui::rgb(t.surface)));
                    assert_eq!(crate::home::popup::scrim().a, 0.);
                }
            });
        });
    }
}

#[test]
fn popup_first_frame_is_opaque_and_dismissal_leaves_no_ghost() {
    for (bottom, reduced) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut app = TestAppContext::single();
        let (_view, cx) = panel(&mut app, bottom, bottom, 3);
        cx.update(|w, cx| {
            cx.set_reduce_motion(reduced);
            w.activate_window();
        });
        cx.run_until_parked();
        let trigger = bounds(cx, "sample-trigger");
        for _ in 0..3 {
            cx.simulate_click(trigger.center(), Default::default());
            cx.run_until_parked();
            let menu = bounds(cx, "filter-panel");
            let alphas = |cx: &mut VisualTestContext| crate::popup_fixture::fills(cx, menu);
            let first = alphas(cx);
            cx.update(|w, cx| w.simulate_next_frame(cx));
            cx.run_until_parked();
            assert_eq!(bounds(cx, "filter-panel"), menu);
            assert_eq!(bounds(cx, "sample-trigger"), trigger);
            let second = alphas(cx);
            press(cx, "escape");
            assert!(cx.debug_bounds("filter-panel").is_none());
            let closed = alphas(cx);
            assert_eq!((first, second, closed), (vec![1.], vec![1.], vec![]));
        }
    }
}

#[test]
fn compact_and_normal_controls_share_heights_and_leave_caption_targets_intact() {
    for compact in [false, true] {
        let mut app = TestAppContext::single();
        let (_view, cx) = panel(&mut app, compact, false, 3);
        let height = px(if compact { 28. } else { 32. });
        assert_eq!(general::edge(6.), px(if compact { 0. } else { 6. }));
        assert_eq!(
            general::colors().on_primary,
            if compact { 0 } else { 0xffffff }
        );
        for name in ["sample-trigger", "sample-check", "sample-strip"] {
            let b = bounds(cx, name);
            assert_eq!(b.size.height, height, "{name}");
            assert!(b.left() >= px(0.) && b.right() <= px(304.), "{name}");
        }
        assert_eq!(bounds(cx, "sample-close").size, size(px(32.), px(32.)));
    }
}

#[test]
fn opening_above_or_below_never_moves_the_page_and_escape_returns_focus() {
    for bottom in [false, true] {
        let mut app = TestAppContext::single();
        let (view, cx) = panel(&mut app, bottom, bottom, 3);
        let trigger = bounds(cx, "sample-trigger");
        let track = bounds(cx, "sample-track");
        cx.simulate_click(trigger.center(), Default::default());
        cx.run_until_parked();
        let menu = bounds(cx, "filter-panel");
        assert_eq!(bounds(cx, "sample-trigger"), trigger);
        assert_eq!(bounds(cx, "sample-track"), track);
        assert!(
            menu.left() >= px(8.) && menu.right() <= px(296.),
            "{menu:?}"
        );
        assert!(
            menu.top() >= px(56.) && menu.bottom() <= px(262.),
            "{menu:?}"
        );
        assert!(if bottom {
            menu.bottom() <= trigger.top()
        } else {
            menu.top() >= trigger.bottom()
        });
        cx.simulate_keystrokes("down escape");
        cx.update(|w, cx| {
            let s = view.read(cx);
            assert!(s.picker.trigger_focused(w));
            assert!(!s.picker.is_open());
            assert_eq!(s.selected, 0);
        });
    }
}

#[test]
fn page_step_follows_the_visible_rows_and_a_resize_dismisses_the_popup() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, false, false, 25);
    let trigger = bounds(cx, "sample-trigger");
    cx.simulate_click(trigger.center(), Default::default());
    cx.run_until_parked();
    let h = f32::from(bounds(cx, "filter-panel").size.height);
    let visible = ((h - 48.) / 30.).floor() as usize;
    assert!((1..8).contains(&visible));
    cx.simulate_keystrokes("pagedown enter");
    cx.update(|_, cx| assert_eq!(view.read(cx).selected, visible));
    press(cx, "enter");
    bounds(cx, "filter-panel");
    cx.simulate_resize(size(px(360.), px(300.)));
    cx.run_until_parked();
    cx.update(|w, cx| {
        let s = view.read(cx);
        assert!(!s.picker.is_open());
        assert!(s.picker.trigger_focused(w));
        assert_eq!(s.selected, visible);
    });
}

#[test]
fn tab_skips_disabled_arrows_and_space_activates_the_checkbox_only_once() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, true, false, 3);
    let trigger = bounds(cx, "sample-trigger");
    cx.simulate_click(trigger.center(), Default::default());
    cx.run_until_parked();
    press(cx, "tab");
    press(cx, "space");
    cx.update(|_, cx| assert!(view.read(cx).checked));
    press(cx, "tab");
    for (key, expected) in [
        ("end", 20),
        ("right", 20),
        ("pagedown", 18),
        ("home", 0),
        ("up", 1),
    ] {
        press(cx, key);
        cx.update(|_, cx| assert_eq!(view.read(cx).value, expected, "{key}"));
    }
    press(cx, "shift-tab");
    press(cx, "enter");
    cx.update(|_, cx| assert!(!view.read(cx).checked));
}

#[test]
#[ignore = "use tools/test-todo-ui.ps1 -Suite PopupTime in isolation"]
fn picker_frame_times() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, false, false, 8);
    cx.update(|w, cx| {
        cx.set_reduce_motion(false);
        w.activate_window();
    });
    cx.run_until_parked();
    // Release omits debug selectors. The 148 × 32 button starts at (12, 58).
    let trigger = gpui::point(px(86.), px(74.));
    crate::popup_fixture::measure(
        "picker",
        cx,
        |cx| cx.simulate_click(trigger, Default::default()),
        |cx| cx.update(|_, cx| view.read(cx).picker.is_open()),
    );
}
