//! Only for ordinary, non-layered popups. Keep the client origin, hit
//! targets and capture exclusion independent of the compositor preference.
use windows_sys::Win32::{Foundation::HWND, Graphics::Dwm::*, UI::Controls::MARGINS};

fn attribute(hwnd: HWND, name: DWMWINDOWATTRIBUTE, value: i32) -> bool {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            name as u32,
            (&value as *const i32).cast(),
            size_of::<i32>() as u32,
        ) >= 0
    }
}

pub(crate) fn instant(hwnd: HWND) {
    attribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 1);
}

/// DWM chooses the physical radius. Older systems retain the caller's
/// rectangular or region fallback. Never combine a region with DWM rounding.
pub(crate) fn compose(hwnd: HWND, radius: i32) -> bool {
    let corners = match radius {
        ..=0 => DWMWCP_DONOTROUND,
        1..=5 => DWMWCP_ROUNDSMALL,
        _ => DWMWCP_ROUND,
    };
    let enabled = attribute(hwnd, DWMWA_NCRENDERING_POLICY, DWMNCRP_ENABLED);
    let rounded = attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, corners);
    attribute(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE as i32);
    // One physical pixel requests a compositor shadow without adding a
    // non-client border or changing the client origin.
    let margin = MARGINS {
        cyBottomHeight: 1,
        ..Default::default()
    };
    enabled && rounded && unsafe { DwmExtendFrameIntoClientArea(hwnd, &margin) >= 0 }
}
