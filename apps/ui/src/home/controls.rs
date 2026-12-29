//! Shared controls for the main window and its embedded pages.
use super::*;
#[cfg(all(test, todo_view_tests))]
mod fixture;
mod slider;
pub(super) use slider::RangeSlider;

pub(crate) fn page_heading(text: &'static str, width: f32) -> Div {
    div()
        .min_w_0()
        .text_ellipsis()
        .text_size(px(if width < 800. { 20. } else { 22. }))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text)
}

/// Bubble after a field, menu or modal has had the chance to consume Tab.
pub(crate) fn tab_navigation(event: &gpui::KeyDownEvent, w: &mut Window, cx: &mut App) {
    let mods = event.keystroke.modifiers;
    if event.keystroke.key == "tab" && !mods.control && !mods.alt && !mods.platform {
        if mods.shift {
            w.focus_prev(cx);
        } else {
            w.focus_next(cx);
        }
        if w.root::<Home>().flatten().is_some() && let Some(target) = w.focused(cx) {
            target.dispatch_action(&TabTarget::default(), w, cx);
        }
        w.prevent_default();
        cx.stop_propagation();
    }
}

// Only Tab navigation asks the newly focused control for its current bounds.
// The action bubbles up the actual focus path. A title bar, drawer or separate
// dialog cannot accidentally scroll the page behind it.
#[derive(Clone, Default, PartialEq, gpui::Action)]
#[action(no_json, no_register)]
pub(crate) struct TabTarget {
    control: std::cell::Cell<Option<Bounds<gpui::Pixels>>>,
    row: std::cell::Cell<Option<Bounds<gpui::Pixels>>>,
}

impl TabTarget {
    pub(crate) fn report(&self, bounds: Bounds<gpui::Pixels>) {
        if self.control.get().is_none() { self.control.set(Some(bounds)); }
        self.row.set(Some(bounds));
    }
}

pub(super) fn tab_row(row: Div) -> Div {
    measured_tab_row(row, |_| {})
}

pub(super) fn measured_tab_row(row: Div, measure: impl Fn(&[Bounds<gpui::Pixels>]) + 'static) -> Div {
    let rect = std::rc::Rc::new(std::cell::Cell::new(None));
    let measured = rect.clone();
    row.on_children_prepainted(move |children, _, _| {
        measure(&children);
        measured.set(children.into_iter().filter(|b| b.size.height > px(0.))
            .reduce(|a, b| a.union(&b)));
    }).on_action(move |target: &TabTarget, _, cx| {
        if let Some(bounds) = rect.get() {
            target.report(bounds);
        }
        cx.propagate();
    })
}

pub(super) fn tab_scroll(page: Stateful<Div>, scroll: &gpui::ScrollHandle) -> Stateful<Div> {
    let scroll = scroll.clone();
    page.track_scroll(&scroll).on_action(move |target: &TabTarget, w, _| {
        let area = scroll.bounds();
        // Prefer the label and control together. Fall back to the control if
        // a long description makes the complete row taller than the viewport.
        let Some(row) = target.row.get()
            .filter(|b| b.size.height + px(24.) <= area.size.height)
            .or_else(|| target.control.get()) else { return };
        let mut offset = scroll.offset();
        let delta = if row.top() < area.top() + px(4.) {
            area.top() + px(12.) - row.top()
        } else if row.bottom() > area.bottom() - px(4.) {
            area.bottom() - px(12.) - row.bottom()
        } else {
            return;
        };
        offset.y = (offset.y + delta).clamp(-scroll.max_offset().y, px(0.));
        if offset != scroll.offset() {
            scroll.set_offset(offset);
            w.refresh();
        }
    })
}

pub(crate) fn segments() -> Div {
    div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(2.))
        .p(px(2.))
        .rounded(general::edge(8.))
        .bg(gpui::rgb(general::colors().raised))
}

/// A selected view is persistent state. Reserve the solid accent for actions.
pub(crate) fn segment(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    selected: bool,
) -> Stateful<Div> {
    let label = label.into();
    let t = general::colors();
    let ink = if selected { t.selected_ink } else { t.ink };
    let id = id.into();
    #[cfg(all(test, todo_view_tests))]
    let selector = id.to_string();
    let button = tab_row(div())
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(selected.into())
        .tab_index(0)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .h(px(if general::compact() { 24. } else { 28. }))
        .px(px(10.))
        .gap(px(5.))
        .rounded(general::edge(6.))
        .border_1()
        .border_color(gpui::transparent_black())
        .text_size(px(12.5))
        .text_color(gpui::rgb(ink))
        .when(selected, |d| {
            d.bg(gpui::rgb(t.selected))
                .border_color(gpui::rgb(t.link))
                .font_weight(gpui::FontWeight::SEMIBOLD)
        })
        .when(!selected, |d| d.active(move |v| v.bg(gpui::rgb(t.pressed))))
        .focus_visible(move |d| d.border_color(gpui::rgb(ink)))
        .cursor_pointer()
        .child(label);
    #[cfg(all(test, todo_view_tests))]
    let button = super::fixture::track(button.debug_selector(|| selector.clone()), selector);
    motion::interactive(button, gpui::rgb(ink), general::edge(6.))
}

pub(super) fn disclosure(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    expanded: bool,
) -> Stateful<Div> {
    control(id, label, false)
        .aria_expanded(expanded)
        .gap(px(6.))
        .child(motion::chevron(expanded, rgb(0x637486)))
}

/// The owner remains the only click target, including for list rows.
pub(crate) fn check_mark(checked: bool, size: f32) -> Div {
    let t = general::colors();
    div()
        .flex_none()
        .size(px(size))
        .rounded(general::edge(4.))
        .border_1()
        .border_color(gpui::rgb(if checked { t.link } else { t.outline }))
        .bg(gpui::rgb(if checked { t.primary } else { t.surface }))
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |d| {
            d.child(fluent("\u{e73e}", size - 5.).text_color(gpui::rgb(t.on_primary)))
        })
}

pub(crate) fn check_control(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    checked: bool,
    enabled: bool,
) -> Stateful<Div> {
    action_button(id, label.into(), false, enabled)
        .role(Role::CheckBox)
        .aria_toggled(checked.into())
        .flex_row_reverse()
        .gap(px(6.))
        .child(check_mark(checked, 16.).when(!enabled, |d| d.opacity(0.6)))
}

pub(super) fn add_button(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    primary: bool,
    enabled: bool,
) -> Stateful<Div> {
    action_button(id, tr(label).into(), primary, enabled)
        .flex_row_reverse()
        .gap(px(6.))
        .child(fluent("\u{e710}", 13.))
}

pub(super) fn icon_action(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    glyph: &'static str,
    enabled: bool,
) -> Stateful<Div> {
    let label = label.into();
    action_button(id, "".into(), false, enabled)
        .aria_label(label.clone())
        .tooltip(move |_, cx| cx.new(|_| crate::panel_chrome::Tooltip(label.clone())).into())
        .size(px(if general::compact() { 26. } else { 28. }))
        .flex_none()
        .px_0()
        .child(fluent(glyph, 13.))
}
