//! A small, non-activating owned window is the only mouse target on a
//! click-through pin. No polling or global input hook is needed.
use super::*;

const CLASS_NAME: *const u16 = w!("Highlighter.Native.PinReturn");
const MOUSE_LEAVE: u32 = 0x02a3;

fn rect(pin: HWND) -> Option<Area> {
    let (a, true) = placement::current(pin)? else {
        return None;
    };
    let w = a.w.min(148);
    let h = a.h.min(26);
    Some(Area {
        x: a.x + (a.w - w - 10).max(0),
        y: a.y + (a.h - h).min(10),
        w,
        h,
    })
}

fn current(pin: HWND) -> HWND {
    CANVASES.with_borrow(|all| all.get(&pin).map_or(null_mut(), |c| c.editor.pin.badge))
}

pub(in crate::surface) fn move_badge(pin: HWND) {
    let badge = current(pin);
    if !badge.is_null()
        && let Some(a) = rect(pin)
    {
        unsafe {
            SetWindowPos(badge, HWND_TOPMOST, a.x, a.y, a.w, a.h, SWP_NOACTIVATE);
        }
    }
}

pub(super) fn show(pin: HWND) {
    let Some(a) = rect(pin) else { return };
    if !current(pin).is_null()
        || unsafe { IsWindowVisible(pin) == 0 || GetWindow(pin, GW_OWNER).is_null() }
    {
        return;
    }
    unsafe {
        let instance = GetModuleHandleW(null_mut());
        RegisterClassW(&WNDCLASSW {
            lpszClassName: CLASS_NAME,
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_HAND),
            lpfnWndProc: Some(proc),
            ..Default::default()
        });
        let badge = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            CLASS_NAME,
            wide(tr("退出穿透")).as_ptr(),
            WS_POPUP,
            a.x,
            a.y,
            a.w,
            a.h,
            pin,
            null_mut(),
            instance,
            null_mut(),
        );
        if badge.is_null() {
            return;
        }
        update(pin, |c| c.editor.pin.badge = badge);
        let mut cursor = POINT::default();
        if GetCursorPos(&mut cursor) != 0
            && (a.x..a.x + a.w).contains(&cursor.x)
            && (a.y..a.y + a.h).contains(&cursor.y)
        {
            SetWindowLongPtrW(badge, GWLP_USERDATA, 1);
        }
        ShowWindow(badge, SW_SHOWNOACTIVATE);
    }
}

pub(super) fn hide(pin: HWND) {
    let badge = current(pin);
    if !badge.is_null() {
        update(pin, |c| c.editor.pin.badge = null_mut());
        unsafe {
            DestroyWindow(badge);
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
            WM_MOUSEMOVE if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0 => {
                TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
            }
            MOUSE_LEAVE => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN => {
                let pin = GetWindow(hwnd, GW_OWNER);
                if current(pin) == hwnd {
                    change(pin, Request::Recover);
                }
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r = RECT::default();
                GetClientRect(hwnd, &mut r);
                SetDCBrushColor(dc, 0x302118);
                FillRect(dc, &r, GetStockObject(DC_BRUSH));
                SetTextColor(dc, 0xffffff);
                SetBkMode(dc, TRANSPARENT as _);
                dib::select_caption_font(dc);
                let mut label = wide(if r.right >= 136 {
                    tr("穿透中 · 悬停退出")
                } else {
                    pick("退出", "Exit", "退出")
                });
                DrawTextW(
                    dc,
                    label.as_mut_ptr(),
                    -1,
                    &mut r,
                    DT_VCENTER | DT_CENTER | DT_SINGLELINE,
                );
                EndPaint(hwnd, &ps);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}
