//! Non-essential GPUI transitions only. Leave timing of capture, playback,
//! hotkeys, transient messages and native menus to their existing owners.
use gpui::{Animation, AnimationElement, AnimationExt, App, ElementId, IntoElement, Styled};
use highlighter_host::settings::{REDUCE_MOTION, enabled};
use std::{mem::size_of, ptr::addr_of_mut, time::Duration};
use windows_sys::Win32::UI::{
    Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
    WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SystemParametersInfoW},
};

fn windows_allows_motion() -> bool {
    let mut animated = 0i32;
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // Both calls must succeed. Never override system accessibility settings.
    unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, addr_of_mut!(animated).cast(), 0) != 0
            && animated != 0
            && SystemParametersInfoW(SPI_GETHIGHCONTRAST, contrast.cbSize, addr_of_mut!(contrast).cast(), 0) != 0
            && contrast.dwFlags & HCF_HIGHCONTRASTON == 0
    }
}

pub(crate) fn refresh(cx: &mut App) {
    cx.set_reduce_motion(enabled(REDUCE_MOTION) || !windows_allows_motion());
}

#[derive(Clone, Copy)]
pub(crate) enum Effect {
    Page,
    Section,
    Overlay,
    Menu,
    Feedback,
}

pub(crate) fn enter<E: Styled + IntoElement + 'static>(
    element: E,
    id: impl Into<ElementId>,
    effect: Effect,
) -> AnimationElement<E> {
    let (millis, start) = match effect {
        Effect::Page => (120, 0.85),
        Effect::Section => (100, 0.85),
        Effect::Overlay => (140, 0.65),
        Effect::Menu => (100, 0.70),
        Effect::Feedback => (100, 0.85),
    };
    // GPUI resolves one-shot animations straight to their final state when
    // reduce_motion is active. Fixed geometry keeps focus and hit targets stable.
    let animation = Animation::new(Duration::from_millis(millis))
        .with_easing(|t| 1. - (1. - t).powi(3));
    element.with_animation(id, animation, move |el, t| el.opacity(start + (1. - start) * t))
}
