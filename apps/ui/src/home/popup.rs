//! Shared floating surfaces. Read the window's already applied theme, including
//! custom skin overrides. Keep modal hit testing and focus with each owner.
use super::general::{edge, rgb};
use crate::tones::high_contrast;
use gpui::{Rgba, Styled, px};

pub(crate) const ROW: f32 = 30.;
pub(crate) const PAD: f32 = 5.;
pub(crate) const FRAME: f32 = (PAD + 1.) * 2.;

fn surface<T: Styled>(body: T, radius: f32) -> T {
    body.rounded(if high_contrast() {
        px(0.)
    } else {
        edge(radius)
    })
    .bg(rgb(0xffffff))
    .border_1()
    .border_color(rgb(0xe0e6ee))
}

pub(crate) fn menu<T: Styled>(body: T) -> T {
    let body = surface(body, 8.);
    if high_contrast() {
        body
    } else {
        body.shadow_md()
    }
}

pub(crate) fn dialog<T: Styled>(body: T) -> T {
    sheet(surface(body, 12.))
}

/// Drawers and sheets are flush with a window edge and provide their own
/// border. In system contrast there is no drop shadow over adjacent content.
pub(crate) fn sheet<T: Styled>(body: T) -> T {
    if high_contrast() {
        body
    } else {
        body.shadow_lg()
    }
}

pub(crate) fn scrim() -> Rgba {
    if high_contrast() {
        gpui::rgba(0)
    } else {
        gpui::rgba(0x13263666)
    }
}
