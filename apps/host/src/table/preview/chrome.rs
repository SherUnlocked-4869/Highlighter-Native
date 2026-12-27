//! Native dialog chrome uses the same tones and compact sizing as the
//! main GPUI actions. Keep the dialog manager's focus, hotkeys and roles.
use super::*;
use windows_sys::Win32::{
    Graphics::Dwm::{
        DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
    },
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, WM_MOUSELEAVE},
        Shell::{DefSubclassProc, SetWindowSubclass},
    },
};

pub(super) fn sync_theme(hwnd: HWND) {
    let theme = ToolbarTheme::load();
    if edit(hwnd, |v| v.theme = theme).is_none() {
        return;
    }
    let t = theme.tones;
    let dark = t.dark_caption();
    let caption = |ink| dark.map_or(u32::MAX, |_| colorref(ink));
    unsafe {
        for (kind, value) in [
            (
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                u32::from(dark.unwrap_or(false)),
            ),
            (DWMWA_CAPTION_COLOR, caption(t.canvas)),
            (DWMWA_TEXT_COLOR, caption(t.ink)),
        ] {
            DwmSetWindowAttribute(hwnd, kind as _, (&raw const value).cast(), 4);
        }
        RedrawWindow(
            hwnd,
            null_mut(),
            null_mut(),
            RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_FRAME,
        );
    }
}

pub(super) fn fill(dc: HDC, r: &RECT, rgb: u32) {
    unsafe {
        SetDCBrushColor(dc, colorref(rgb));
        FillRect(dc, r, GetStockObject(DC_BRUSH));
    }
}

pub(super) fn frame(dc: HDC, r: &RECT, rgb: u32) {
    unsafe {
        SetDCBrushColor(dc, colorref(rgb));
        FrameRect(dc, r, GetStockObject(DC_BRUSH));
    }
}

fn rounded(dc: HDC, r: RECT, fill: u32, edge: u32, radius: i32) {
    unsafe {
        SelectObject(dc, GetStockObject(DC_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SetDCPenColor(dc, colorref(edge));
        SetDCBrushColor(dc, colorref(fill));
        if radius == 0 {
            Rectangle(dc, r.left, r.top, r.right, r.bottom);
        } else {
            RoundRect(dc, r.left, r.top, r.right, r.bottom, radius * 2, radius * 2);
        }
    }
}

pub(super) fn background(dc: HDC, r: RECT, layout: &layout::Layout, theme: ToolbarTheme) {
    let t = theme.tones;
    fill(dc, &r, t.canvas);
    fill(
        dc,
        &RECT {
            top: layout.footer,
            ..r
        },
        t.surface,
    );
    fill(
        dc,
        &RECT {
            top: layout.footer,
            bottom: layout.footer + 1,
            ..r
        },
        t.divider,
    );
    if let Some(&(_, mut grid)) = layout.controls.iter().find(|(id, _)| *id == CELLS) {
        unsafe { InflateRect(&mut grid, 1, 1) };
        frame(dc, &grid, t.divider);
    }
}

pub(super) fn item(dc: HDC, mut r: RECT, v: &View, d: i32, id: i32, state: u32, text: &[u16]) {
    let theme = v.theme;
    let t = theme.tones;
    let px = |n| scale(n, d);
    let flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
    let top = !matches!(id, SAVE | SAVE_SELECTED | COPY | IDCANCEL);
    let labels = UiText::new(dc, px(13));
    let draw = |bounds, ink, flags| labels.draw(bounds, text, ink, flags);
    unsafe {
        let save = SaveDC(dc);
        if save == 0 {
            return;
        }
        SetBkMode(dc, TRANSPARENT as _);
        if !v.font.is_null() {
            SelectObject(dc, v.font);
        }
        fill(dc, &r, if top { t.canvas } else { t.surface });
        match id {
            GUIDE => draw(r, t.secondary, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS),
            INFO => draw(r, t.ink, flags | DT_LEFT),
            SAMPLE => checks::paint(v, dc, &r, d),
            _ => {
                let active = (id == UNIQUE && v.checking_column()) || (id == FOLLOW && v.follow);
                let disabled = state & ODS_DISABLED != 0;
                let hover = v.hover == Some(id);
                let pressed = state & ODS_SELECTED != 0;
                let button = theme.button(id == COPY, active, hover, pressed, disabled);
                let edge = if state & ODS_FOCUS != 0 {
                    t.ink
                } else if disabled {
                    t.divider
                } else if id == COPY || active {
                    button.edge
                } else {
                    t.outline
                };
                let bg = if disabled { t.raised } else { button.fill };
                let radius = px(theme.button_radius.min(6));
                rounded(dc, r, bg, edge, radius);
                if state & ODS_FOCUS != 0 {
                    let mut focus = r;
                    InflateRect(&mut focus, -px(2), -px(2));
                    rounded(dc, focus, bg, button.ink, (radius - px(2)).max(0));
                }
                if id == FOLLOW {
                    // The thumb position communicates state even with an
                    // accent that is the same color as the dialog surface.
                    let y = (r.top + r.bottom - px(16)) / 2;
                    let x = r.left + px(9);
                    let track = RECT {
                        left: x,
                        top: y,
                        right: x + px(28),
                        bottom: y + px(16),
                    };
                    let on = theme.button(true, false, false, false, false);
                    let (rail, thumb, border) = if v.follow {
                        (on.fill, on.ink, on.edge)
                    } else {
                        (t.raised, t.secondary, t.outline)
                    };
                    rounded(dc, track, rail, border, px(8));
                    let x = if v.follow {
                        track.right - px(14)
                    } else {
                        x + px(2)
                    };
                    let dot = RECT {
                        left: x,
                        top: y + px(2),
                        right: x + px(12),
                        bottom: track.bottom - px(2),
                    };
                    rounded(dc, dot, thumb, thumb, px(6));
                    r.left = track.right + px(6);
                    r.right -= px(4);
                }
                let ink = if disabled {
                    t.secondary
                } else if id == NEXT && !pressed && !hover {
                    t.warning
                } else {
                    button.ink
                };
                draw(
                    r,
                    ink,
                    flags | if id == FOLLOW { DT_LEFT } else { DT_CENTER },
                );
            }
        }
        RestoreDC(dc, save);
    }
}

pub(super) fn draw_item(hwnd: HWND, ui: &DRAWITEMSTRUCT) {
    let mut label = [0u16; 1152];
    let count = unsafe { GetWindowTextW(ui.hwndItem, label.as_mut_ptr(), label.len() as i32) };
    let d = dpi(hwnd);
    edit(hwnd, |v| {
        item(
            ui.hDC,
            ui.rcItem,
            v,
            d,
            ui.CtlID as i32,
            ui.itemState,
            &label[..count.max(0) as usize],
        )
    });
}

pub(super) fn track(button: HWND, id: i32) -> bool {
    unsafe { SetWindowSubclass(button, Some(button_proc), id as _, 0) != 0 }
}

unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    _: usize,
) -> isize {
    unsafe {
        let id = id as i32;
        let dialog = GetParent(hwnd);
        match msg {
            WM_MOUSEMOVE | WM_MOUSELEAVE => {
                let over = msg == WM_MOUSEMOVE;
                let changed = edit(dialog, |v| {
                    let old = v.hover;
                    if over {
                        v.hover = Some(id);
                    } else if old == Some(id) {
                        v.hover = None;
                    }
                    old != v.hover
                });
                if changed == Some(true) {
                    if over {
                        TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        });
                    }
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
            WM_SETCURSOR if IsWindowEnabled(hwnd) != 0 => {
                SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                return 1;
            }
            WM_ERASEBKGND if id == FOLLOW => return 1,
            WM_PAINT | WM_PRINTCLIENT if id == FOLLOW => {
                let mut ps = PAINTSTRUCT::default();
                let dc = if msg == WM_PAINT {
                    BeginPaint(hwnd, &mut ps)
                } else {
                    wp as HDC
                };
                let mut bounds = RECT::default();
                GetClientRect(hwnd, &mut bounds);
                let focused = if GetFocus() == hwnd { ODS_FOCUS } else { 0 };
                let pressed = if SendMessageW(hwnd, BM_GETSTATE, 0, 0) & BST_PUSHED as isize != 0 {
                    ODS_SELECTED
                } else {
                    0
                };
                let d = dpi(dialog);
                let label = wide(caption(id));
                edit(dialog, |v| {
                    item(
                        dc,
                        bounds,
                        v,
                        d,
                        id,
                        focused | pressed,
                        &label[..label.len() - 1],
                    )
                });
                if msg == WM_PAINT {
                    EndPaint(hwnd, &ps);
                }
                return 0;
            }
            _ => {}
        }
        let result = DefSubclassProc(hwnd, msg, wp, lp);
        if id == FOLLOW
            && matches!(msg, BM_SETCHECK | BM_SETSTATE | WM_SETFOCUS | WM_KILLFOCUS)
            && IsWindow(hwnd) != 0
        {
            InvalidateRect(hwnd, null_mut(), 0);
        }
        result
    }
}
