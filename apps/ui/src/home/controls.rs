//! Shared presentation for page headings, related choices and disclosures.
use super::*;

pub(super) fn page_heading(text: &'static str, width: f32) -> Div {
    div()
        .min_w_0()
        .text_ellipsis()
        .text_size(px(if width < 800. { 20. } else { 22. }))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text)
}

pub(super) fn segments() -> Div {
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
pub(super) fn segment(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    selected: bool,
) -> Stateful<Div> {
    let label = label.into();
    let t = general::colors();
    let ink = if selected { t.selected_ink } else { t.ink };
    let button = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(if selected { Toggled::True } else { Toggled::False })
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
