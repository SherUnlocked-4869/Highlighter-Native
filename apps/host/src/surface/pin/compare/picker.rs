//! One temporary transparent prompt, with no screen bitmap and no nested
//! message pump. A drag selects; it never takes a screenshot on release.
use super::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

struct Prompt {
    session: Session,
    crop: Option<(Area, Watch)>,
    drag: Option<(Pt, Pt)>,
    too_large: bool,
}

thread_local! {
    static ACTIVE: RefCell<Option<(HWND,Prompt)>> = const { RefCell::new(None) };
}

pub(super) fn active() -> bool {
    ACTIVE.with_borrow(Option::is_some)
}

fn edit<T>(hwnd: HWND, f: impl FnOnce(&mut Prompt) -> T) -> Option<T> {
    ACTIVE.with_borrow_mut(|slot| {
        let (h, p) = slot.as_mut()?;
        (*h == hwnd).then(|| f(p))
    })
}

fn take(hwnd: HWND) -> Option<Prompt> {
    ACTIVE.with_borrow_mut(|slot| {
        if slot.as_ref()?.0 != hwnd {
            return None;
        }
        slot.take().map(|(_, p)| p)
    })
}

fn physical(screen: Area, from: Pt, to: Pt) -> Area {
    let mut a = area(from, to, screen);
    a.x += screen.x;
    a.y += screen.y;
    a
}

fn select(hwnd: HWND, point: Pt) {
    let draft = edit(hwnd, |p| {
        let (start, _) = p.drag.take()?;
        Some(physical(p.session.screen, start, point))
    })
    .flatten();
    if unsafe { GetCapture() } == hwnd {
        unsafe {
            ReleaseCapture();
        }
    }
    let Some(crop) = draft else { return };
    let real = crop.w >= 2 && crop.h >= 2;
    let selection = (real && allowed(crop))
        .then(|| identity::watch(crop, hwnd))
        .flatten();
    edit(hwnd, |p| {
        p.crop = selection.map(|w| (crop, w));
        p.too_large = real && !allowed(crop);
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

fn confirm(hwnd: HWND) {
    if !focused(hwnd) || !unsafe { GetCapture() }.is_null() {
        return;
    }
    let Some((screen, (crop, expected))) = edit(hwnd, |p| {
        if p.drag.is_some() {
            return None;
        }
        Some((p.session.screen, p.crop.clone()?))
    })
    .flatten() else {
        return;
    };
    if !placement::covers_display(hwnd, screen)
        || identity::watch(crop, hwnd).as_ref() != Some(&expected)
    {
        edit(hwnd, |p| p.crop = None);
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
        return;
    }
    let Some(p) = take(hwnd) else { return };
    if unsafe { DestroyWindow(hwnd) } != 0 {
        p.session.finish(crop, expected);
    } else {
        failed();
    }
}

fn paint(hwnd: HWND, dc: HDC, p: &Prompt) {
    let screen = p.session.screen;
    let dpi = unsafe { GetDpiForWindow(hwnd) }.clamp(96, 384) as i32;
    let px = |d| (d * dpi + 48) / 96;
    let a = p
        .drag
        .map(|(start, point)| physical(screen, start, point))
        .or_else(|| p.crop.as_ref().map(|v| v.0));
    let guide = if p.too_large || a.is_some_and(|r| r.w > 0 && r.h > 0 && !allowed(r)) {
        pick(
            "选区过大，请缩小 · Esc 取消",
            "Selection too large. Drag a smaller area · Esc cancel",
            "選區過大，請縮小 · Esc 取消",
        )
    } else if a.is_some() {
        pick(
            "Enter 重截对比 · 拖动重选 · Esc 取消",
            "Enter compare · Drag to reselect · Esc cancel",
            "Enter 重截對比 · 拖動重選 · Esc 取消",
        )
    } else {
        pick(
            "请拖动重新框选 · Esc 取消",
            "Drag a new area · Esc cancel",
            "請拖動重新框選 · Esc 取消",
        )
    };
    unsafe {
        let saved = SaveDC(dc);
        let brush = GetStockObject(DC_BRUSH);
        let full = RECT {
            left: 0,
            top: 0,
            right: screen.w,
            bottom: screen.h,
        };
        SetDCBrushColor(dc, 0x100d09);
        FillRect(dc, &full, brush);
        if let Some(r) = a {
            let x = r.x - screen.x;
            let y = r.y - screen.y;
            let mut rect = RECT {
                left: x,
                top: y,
                right: x + r.w,
                bottom: y + r.h,
            };
            SetDCBrushColor(dc, 0x878787);
            FillRect(dc, &rect, brush);
            SetDCBrushColor(dc, 0x67ffef);
            for _ in 0..px(3).min(r.w / 2).min(r.h / 2) {
                FrameRect(dc, &rect, brush);
                InflateRect(&mut rect, -1, -1);
            }
        }
        let title = a.map_or_else(
            || guide.to_string(),
            |r| format!("{} × {}     {guide}", r.w, r.h),
        );
        let width = px(508).min(screen.w);
        let top = if a.is_some_and(|r| r.y - screen.y < px(62)) {
            screen.h - px(58)
        } else {
            px(16)
        };
        let mut rect = RECT {
            left: (screen.w - width) / 2,
            top,
            right: (screen.w + width) / 2,
            bottom: top + px(40),
        };
        editor::round(dc, rect, 0x080606, 0xffffff, px(14));
        editor::select_toolbar_font(dc, dpi);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0xffffff);
        DrawTextW(
            dc,
            wide(&title).as_ptr(),
            -1,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        RestoreDC(dc, saved);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let point = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                edit(hwnd, |p| paint(hwnd, dc, p));
                EndPaint(hwnd, &ps);
            }
            WM_ERASEBKGND => return 1,
            WM_LBUTTONDOWN => {
                if edit(hwnd, |p| {
                    p.drag = Some((point, point));
                    p.crop = None;
                    p.too_large = false;
                })
                .is_some()
                {
                    SetCapture(hwnd);
                    if GetCapture() != hwnd {
                        DestroyWindow(hwnd);
                    }
                }
            }
            WM_MOUSEMOVE if GetCapture() == hwnd => {
                edit(hwnd, |p| {
                    if let Some(drag) = p.drag.as_mut() {
                        drag.1 = point;
                    }
                });
                InvalidateRect(hwnd, null_mut(), 0);
            }
            WM_LBUTTONUP if GetCapture() == hwnd => select(hwnd, point),
            WM_CAPTURECHANGED => {
                edit(hwnd, |p| p.drag = None);
                InvalidateRect(hwnd, null_mut(), 0);
            }
            WM_KEYDOWN if wp == VK_RETURN as usize && lp & (1 << 30) == 0 => confirm(hwnd),
            WM_KEYDOWN if wp == VK_ESCAPE as usize => {
                DestroyWindow(hwnd);
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED | WM_RBUTTONUP | WM_CANCELMODE | WM_CLOSE => {
                DestroyWindow(hwnd);
            }
            WM_ACTIVATE if wp as u16 == WA_INACTIVE as u16 => {
                if edit(hwnd, |_| ()).is_some() {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
            }
            WM_NCDESTROY => {
                // Restoration may synchronously dispatch messages.
                drop(take(hwnd));
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}

pub(super) fn open(session: Session, crop: Option<(Area, Watch)>) -> bool {
    let screen = session.screen;
    if active() || !session.hidden.concealed() {
        return false;
    }
    unsafe {
        let instance = GetModuleHandleW(null_mut());
        let class = w!("Highlighter.Native.Recapture");
        RegisterClassW(&WNDCLASSW {
            lpszClassName: class,
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_CROSS),
            lpfnWndProc: Some(procedure),
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TOPMOST,
            class,
            wide(pick("重截此区域", "Recapture area", "重截此區域")).as_ptr(),
            WS_POPUP,
            screen.x,
            screen.y,
            screen.w,
            screen.h,
            session.owner,
            null_mut(),
            instance,
            null_mut(),
        );
        if hwnd.is_null() {
            return false;
        }
        if active() || SetLayeredWindowAttributes(hwnd, 0, 138, LWA_ALPHA) == 0 {
            DestroyWindow(hwnd);
            return false;
        }
        let prompt = Prompt {
            session,
            crop,
            drag: None,
            too_large: false,
        };
        ACTIVE.with_borrow_mut(|slot| *slot = Some((hwnd, prompt)));
        if SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            screen.x,
            screen.y,
            screen.w,
            screen.h,
            SWP_SHOWWINDOW,
        ) == 0
            || !placement::covers_display(hwnd, screen)
        {
            if edit(hwnd, |_| ()).is_some() {
                DestroyWindow(hwnd);
            }
            return false;
        }
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        if !focused(hwnd) {
            if edit(hwnd, |_| ()).is_some() {
                DestroyWindow(hwnd);
            }
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn negative_origin_reselection_clamps_and_supports_reverse_drag() {
        let s = Area {
            x: -1920,
            y: -720,
            w: 1920,
            h: 1080,
        };
        assert_eq!(physical(s, (1950, 1100), (-80, -10)), s);
        let expected = Area {
            x: -1810,
            y: -620,
            w: 110,
            h: 160,
        };
        assert_eq!(physical(s, (220, 260), (110, 100)), expected);
        assert_eq!(physical(s, (110, 100), (220, 260)), expected);
        assert!(!allowed(physical(s, (110, 100), (110, 100))));
    }

    #[test]
    fn cancellation_is_idempotent_and_never_removes_a_different_prompt() {
        let h = 42usize as HWND;
        for _ in 0..100 {
            let layout = identity::sample_layout();
            let session = Session {
                source: null_mut(),
                id: 2,
                owner: null_mut(),
                screen: layout[0].screen,
                layout,
                hidden: Hidden(vec![]),
            };
            let prompt = Prompt {
                session,
                crop: None,
                drag: Some(((4, 1), (6, 5))),
                too_large: false,
            };
            ACTIVE.with_borrow_mut(|slot| *slot = Some((h, prompt)));
            assert!(take(43usize as HWND).is_none());
            assert!(active());
            assert!(take(h).is_some());
            assert!(take(h).is_none());
            assert!(!active());
        }
    }
}
