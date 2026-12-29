//! Clipboard and selection-result windows share the same frame and controls.
//! Each window owns its focus order, commands and close policy.
use super::*;
use crate::palette::Palette;
use gpui::{Div, Rgba, SharedString, Stateful};
use platform_win::locale::panel_label as tr;

pub(super) const FIELD_HEIGHT: gpui::Pixels = px(34.);

pub(super) struct Hint(pub(super) &'static str);
impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        tooltip(tr(self.0).into())
    }
}

/// Dynamic captions have already been localized or contain user-supplied names.
pub(super) struct Tooltip(pub(super) SharedString);
impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        tooltip(self.0.clone())
    }
}

pub(super) fn tooltip(text: SharedString) -> Div {
    // Use the host's applied snapshot. Loading a utility palette on hover
    // would overwrite the main window's custom skin.
    let t = home::general::colors();
    div()
        .max_w(px(360.))
        .font_family("Segoe UI Variable Text")
        .px(px(10.))
        .py(px(6.))
        .rounded(home::general::edge(6.))
        .shadow_sm()
        .bg(gpui::rgb(t.ink))
        .text_size(px(12.))
        .text_color(gpui::rgb(t.surface))
        .child(text)
}

pub(super) fn title(p: Palette, title: &'static str, badge: impl Into<SharedString>) -> Div {
    let badge: SharedString = badge.into();
    window_frame::title_region()
        .bg(p.panel)
        .h(px(52.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .pl(px(18.))
        .pr(px(10.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .h_full()
                .child(
                    div()
                        .debug_selector(|| "panel-title".into())
                        .flex_none()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_size(px(16.))
                        .child(title),
                )
                .child(
                    div()
                        .id("panel-badge")
                        .debug_selector(|| "panel-badge".into())
                        .min_w_0()
                        .text_ellipsis()
                        .rounded_full()
                        .text_size(px(12.))
                        .px(px(8.))
                        .py(px(4.))
                        .bg(p.positive.alpha(0.14))
                        .text_color(p.positive)
                        .child(badge.clone())
                        .when(!badge.is_empty(), |d| {
                            d.tooltip(move |_, cx| cx.new(|_| Tooltip(badge.clone())).into())
                        }),
                ),
        )
}

pub(super) fn status(p: Palette, id: &'static str, color: Rgba, status: String) -> Div {
    let status: SharedString = status.into();
    div()
        .flex_none()
        .h(px(30.))
        .border_t_1()
        .border_color(p.line)
        .flex()
        .items_center()
        .gap(px(9.))
        .pl(px(18.))
        .pr(px(12.))
        .child(div().size(px(6.)).rounded(px(2.)).bg(color))
        .child(
            div()
                .id(id)
                .role(Role::Status)
                .debug_selector(|| id.to_owned())
                .aria_label(status.clone())
                .flex_1()
                .min_w_0()
                .text_ellipsis()
                .text_size(px(12.))
                .text_color(p.muted)
                .child(status.clone())
                .when(!status.is_empty(), |d| {
                    d.tooltip(move |_, cx| cx.new(|_| Tooltip(status.clone())).into())
                }),
        )
}

pub(super) fn field(p: Palette, focused: bool) -> Div {
    div()
        .pl(px(11.))
        .bg(home::input_background())
        .border_1()
        .border_color(if focused { p.accent } else { p.outline })
        .rounded(p.radius)
        .overflow_hidden()
}

pub(super) fn body(p: Palette) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .relative()
        .rounded(p.radius)
        .bg(p.background)
        .border_1()
        .border_color(p.line)
        .overflow_hidden()
}

pub(super) fn footer(p: Palette, w: &Window) -> (Div, gpui::Pixels) {
    let narrow = window_frame::breakpoint_width(w) < px(432.);
    let bar = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(if narrow { 4. } else { 7. }))
        .h(px(45.))
        .pl(px(if narrow { 12. } else { 18. }))
        .pr(px(12.))
        .border_t_1()
        .border_color(p.line)
        .bg(p.panel);
    (bar, px(if narrow { 5. } else { 9. }))
}

pub(super) fn button(
    p: Palette,
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    primary: bool,
) -> Stateful<Div> {
    let label = tr(label);
    let id = id.into();
    #[cfg(all(test, todo_view_tests))]
    let selector = id.to_string();
    let button = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .h(px(if p.compact { 28. } else { 32. }))
        .px(px(9.))
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .flex()
        .items_center()
        .justify_center()
        .rounded(p.radius.min(px(6.)))
        .text_size(px(12.5))
        .border_1()
        .border_color(if primary { p.primary } else { p.outline })
        .bg(if primary { p.primary } else { p.surface })
        .text_color(if primary { p.on_primary } else { p.text })
        .child(label);
    #[cfg(all(test, todo_view_tests))]
    let button = button.debug_selector(|| selector);
    if primary {
        return crate::motion::primary(button, p.primary_hover, p.primary_pressed, p.on_primary);
    }
    crate::motion::interactive(button, p.text, p.radius.min(px(6.)))
        .active(move |v| v.bg(p.pressed))
        .focus_visible(move |v| v.border_color(p.text))
}

pub(super) fn quiet(p: Palette, button: Stateful<Div>) -> Stateful<Div> {
    button
        .h(px(28.))
        .text_size(px(12.))
        .bg(p.background.alpha(0.))
        .border_color(p.line.alpha(0.))
        .text_color(p.muted)
}

#[derive(Clone, Copy)]
pub(super) enum Caption {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// Keep the hit area and hover/focus feedback identical. The owner retains
/// its own focus order and close semantics (hide, confirm, or remove).
pub(super) fn caption(id: impl Into<gpui::ElementId>, action: Caption) -> Stateful<Div> {
    use platform_win::locale::tr;
    let (label, mark) = match action {
        Caption::Minimize => ("最小化", "\u{e921}"),
        Caption::Maximize => ("最大化", "\u{e922}"),
        Caption::Restore => ("还原窗口", "\u{e923}"),
        Caption::Close => ("关闭", "\u{e8bb}"),
    };
    let t = home::general::colors();
    let id = id.into();
    #[cfg(all(test, todo_view_tests))]
    let selector = id.to_string();
    let button = div()
        .id(id)
        .role(Role::Button)
        .aria_label(tr(label))
        .occlude()
        .cursor_pointer()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded(home::general::edge(7.))
        .border_1()
        .border_color(gpui::transparent_black())
        .text_color(rgb(t.secondary))
        .hover(move |d| {
            if crate::tones::high_contrast() {
                d.bg(rgb(t.selected)).text_color(rgb(t.selected_ink))
            } else if matches!(action, Caption::Close) {
                d.bg(rgb(0xc63340)).text_color(rgb(0xffffff))
            } else {
                d.bg(rgb(t.hover)).text_color(rgb(t.ink))
            }
        })
        .active(move |d| d.bg(rgb(t.pressed)).text_color(rgb(t.ink)))
        .focus_visible(move |d| d.border_color(rgb(t.ink)))
        .child(home::fluent(mark, 12.));
    #[cfg(all(test, todo_view_tests))]
    let button = button.debug_selector(|| selector);
    button
}

pub(super) fn close(id: impl Into<gpui::ElementId>) -> Stateful<Div> {
    caption(id, Caption::Close)
}
