use super::*;
use gpui::Pixels;
use std::cell::Cell;

/// The page owns the value, drag lifetime and save policy. Both input methods
/// and the accessible range must agree on the same endpoints.
pub(in crate::home) struct RangeSlider {
    label: &'static str,
    min: u32,
    max: u32,
    track: Rc<Cell<Bounds<Pixels>>>,
}

impl RangeSlider {
    pub(in crate::home) fn new(label: &'static str, min: u32, max: u32) -> Self {
        assert!(min < max);
        Self {
            label,
            min,
            max,
            track: Rc::default(),
        }
    }

    pub(in crate::home) fn value_at(&self, x: Pixels) -> Option<u32> {
        let bounds = self.track.get();
        if bounds.size.width <= px(0.) {
            return None;
        }
        let ratio = ((x - bounds.left()) / bounds.size.width).clamp(0., 1.);
        Some(self.min + (ratio * (self.max - self.min) as f32).round() as u32)
    }

    fn key_value(min: u32, max: u32, value: u32, key: &str) -> Option<u32> {
        let page = ((max - min) / 10).max(1);
        let next = match key {
            "left" | "down" => value.saturating_sub(1),
            "right" | "up" => value.saturating_add(1),
            "home" => min,
            "end" => max,
            "pageup" => value.saturating_add(page),
            "pagedown" => value.saturating_sub(page),
            _ => return None,
        };
        Some(next.clamp(min, max))
    }

    pub(in crate::home) fn view(
        &self,
        id: impl Into<gpui::ElementId>,
        value: u32,
        enabled: bool,
        adjust: impl Fn(&u32, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let value = value.clamp(self.min, self.max);
        let ratio = (value - self.min) as f32 / (self.max - self.min) as f32;
        let track = self.track.clone();
        let t = general::colors();
        let slider = div()
            .id(id)
            .role(Role::Slider)
            .aria_label(tr(self.label))
            .aria_min_numeric_value(self.min as f64)
            .aria_max_numeric_value(self.max as f64)
            .aria_numeric_value(value as f64)
            .aria_numeric_value_step(1.)
            .h(px(32.))
            .flex()
            .items_center()
            .px(px(7.))
            .rounded(general::edge(6.))
            .border_1()
            .border_color(gpui::transparent_black())
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(gpui::rgb(t.divider))
                    .child(
                        gpui::canvas(move |bounds, _, _| track.set(bounds), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .h_full()
                            .w(gpui::relative(ratio))
                            .rounded_full()
                            .bg(gpui::rgb(t.link)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(gpui::relative(ratio))
                            .ml(px(-7.))
                            .top(px(-5.))
                            .size(px(14.))
                            .rounded_full()
                            .border_1()
                            .border_color(gpui::rgb(t.link))
                            .bg(gpui::rgb(t.primary)),
                    ),
            );
        if !enabled {
            return slider.opacity(0.45);
        }
        let (min, max) = (self.min, self.max);
        slider
            .tab_index(0)
            .cursor_pointer()
            .focus_visible(|v| v.border_color(field_focus_color()))
            .on_key_down(move |event, w, cx| {
                let mods = event.keystroke.modifiers;
                if mods.control || mods.alt || mods.platform {
                    return;
                }
                let Some(next) = Self::key_value(min, max, value, &event.keystroke.key) else {
                    return;
                };
                if next != value {
                    adjust(&next, w, cx);
                }
                w.prevent_default();
                cx.stop_propagation();
            })
    }
}

#[test]
fn keyboard_and_drag_cover_the_same_limits_and_page_steps() {
    for (min, max, step) in [(0, 20, 2), (0, 100, 10), (100, 5000, 490)] {
        let rail = RangeSlider::new("test", min, max);
        assert_eq!(rail.value_at(px(0.)), None);
        rail.track.set(Bounds::new(
            gpui::point(px(8.), px(12.)),
            gpui::size(px(100.), px(4.)),
        ));
        let middle = (min + max) / 2;
        let key = |value, name| RangeSlider::key_value(min, max, value, name);
        assert_eq!(rail.value_at(px(-1.)), key(middle, "home"));
        assert_eq!(rail.value_at(px(58.)), Some(middle));
        assert_eq!(rail.value_at(px(110.)), key(middle, "end"));
        assert_eq!(key(middle, "pageup"), Some(middle + step));
        assert_eq!(key(middle, "pagedown"), Some(middle - step));
        assert_eq!(key(min, "left"), Some(min));
        assert_eq!(key(max, "up"), Some(max));
        assert_eq!(key(middle, "right"), Some(middle + 1));
        assert_eq!(key(middle, "down"), Some(middle - 1));
        assert_eq!(key(middle, "tab"), None);
    }
}
