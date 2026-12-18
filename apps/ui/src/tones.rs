//! Shared semantic colors. Resolve system colors on a preference change,
//! never per row. Keep the original saved accent and CSS values untouched.
use gpui::{Rgba, rgb};
use std::cell::Cell;
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor,
};

#[derive(Clone, Copy)]
pub(crate) struct Tones {
    pub canvas: u32,
    pub rail: u32,
    pub surface: u32,
    pub raised: u32,
    pub ink: u32,
    pub secondary: u32,
    pub divider: u32,
    pub outline: u32,
    pub hover: u32,
    pub pressed: u32,
    pub success: u32,
    pub warning: u32,
    pub danger: u32,
    pub danger_soft: u32,
    pub primary: u32,
    pub on_primary: u32,
    pub link: u32,
    pub selected: u32,
    pub selected_ink: u32,
}

thread_local! {
    static SYSTEM: Cell<Option<Tones>> = const { Cell::new(None) };
}

pub(crate) fn high_contrast() -> bool {
    SYSTEM.get().is_some()
}

pub(crate) fn use_system_colors(active: bool) {
    SYSTEM.set(active.then(|| {
        let color = |index| {
            let bgr = unsafe { GetSysColor(index) };
            (bgr & 0xff) << 16 | (bgr & 0xff00) | ((bgr >> 16) & 0xff)
        };
        let bg = color(COLOR_WINDOW);
        let fg = color(COLOR_WINDOWTEXT);
        let highlight = color(COLOR_HIGHLIGHT);
        let text = color(COLOR_HIGHLIGHTTEXT);
        Tones {
            canvas: bg, rail: bg, surface: bg, raised: bg, ink: fg, secondary: fg,
            divider: fg, outline: fg, hover: bg, pressed: bg, success: fg, warning: fg,
            danger: fg, danger_soft: bg, primary: highlight, on_primary: text, link: fg,
            selected: highlight, selected_ink: text,
        }
    }));
}

fn luminance(color: u32) -> f32 {
    let linear = |channel: u32| {
        let s = (channel & 255) as f32 / 255.;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(color >> 16) + 0.7152 * linear(color >> 8) + 0.0722 * linear(color)
}

fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl Tones {
    pub fn resolve(dark: bool, accent: u32) -> Self {
        if let Some(system) = SYSTEM.get() { return system; }
        let tone = |light, deep| if dark { deep } else { light };
        let ink = tone(0x19272f, 0xf1f5f7);
        let surface = tone(0xffffff, 0x222a30);
        let primary = accent;
        let on_primary = if contrast(primary, 0xffffff) >= 4.5 { 0xffffff } else { 0x000000 };
        let link = if contrast(primary, surface) >= 4.5 { primary } else { ink };
        let selected = u32::from(rgb(surface).blend(rgb(primary).alpha(if dark { 0.24 } else { 0.12 }))) >> 8;
        let selected_ink = if contrast(primary, selected) >= 4.5 { primary } else { ink };
        Self {
            canvas: tone(0xf6f8f9, 0x171c20), rail: tone(0xeef3f4, 0x1c2227),
            surface, raised: tone(0xf2f6f7, 0x2a343a), ink, secondary: tone(0x50636e, 0xb6c4ca),
            divider: tone(0xdce4e7, 0x384349), outline: tone(0x788991, 0x82939c),
            hover: tone(0xe9eff2, 0x2f3b42), pressed: tone(0xdce6ea, 0x384850),
            success: tone(0x126c48, 0x78deab), warning: tone(0x865100, 0xf9c777),
            danger: tone(0xac302c, 0xffa29b), danger_soft: tone(0xfdedec, 0x46272b),
            primary, on_primary, link, selected, selected_ink,
        }
    }

    pub fn emphasis(self, pressed: bool) -> Rgba {
        let fill = rgb(self.primary);
        if high_contrast() { return fill; }
        // Strengthen the contrast with the existing foreground.
        let end = if self.on_primary == 0xffffff { 0 } else { 0xffffff };
        fill.blend(rgb(end).alpha(if pressed { 0.22 } else { 0.12 }))
    }
}
