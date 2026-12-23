//! Optional fallback for Winc's custom Windows editor. Use only its client DC
//! and only while a physical selection and the foreground window still match.
//! No full-screen capture, clipboard access, keystrokes or persistent images.
use super::{Area, Gesture, Target, confirmed};
use std::{
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows::Win32::UI::Accessibility::*;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::Threading::*,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

#[path = "winc/highlight.rs"]
mod highlight;
pub(super) use highlight::Sample;

pub(super) fn editor(target: Target) -> bool {
    if target.window != target.focus {
        return false;
    }
    unsafe {
        let mut name = [0u16; 64];
        let n = GetClassNameW(target.window as HWND, name.as_mut_ptr(), name.len() as i32);
        if n <= 0
            || !name[..n as usize]
                .iter()
                .copied()
                .eq("Window Class".encode_utf16())
        {
            return false;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, target.pid);
        if process.is_null() {
            return false;
        }
        let mut path = [0u16; 1024];
        let mut n = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut n);
        CloseHandle(process);
        ok != 0
            && path[..n as usize]
                .rsplit(|&ch| ch == b'\\' as u16)
                .next()
                .is_some_and(|file| String::from_utf16_lossy(file).eq_ignore_ascii_case("winc.exe"))
    }
}

fn focus(
    client: &IUIAutomation2,
    target: Target,
    gesture: Gesture,
) -> Option<IUIAutomationElement> {
    if !target.accepts(Target::current()) || target.focus != target.window {
        return None;
    }
    unsafe {
        let element = client.GetFocusedElement().ok()?;
        confirmed(&element, target)?;
        // The Windows version exposes the editor only as its top-level window.
        // Do not opt a child field, a new UIA provider or an overlay into OCR.
        if element.CurrentNativeWindowHandle().ok()?.0 as usize != target.window
            || element.CurrentControlType().ok()? != UIA_WindowControlTypeId
            || super::pattern::<IUIAutomationTextPattern>(&element, UIA_TextPatternId).is_some()
        {
            return None;
        }
        for p in [gesture.start, gesture.end] {
            if Gesture::window_at(p) as usize != target.window
                || !client
                    .CompareElements(&element, &client.ElementFromPoint(p).ok()?)
                    .ok()?
                    .as_bool()
            {
                return None;
            }
        }
        target.accepts(Target::current()).then_some(element)
    }
}

pub(super) fn sample(
    client: &IUIAutomation2,
    target: Target,
    screen: Area,
    g: Gesture,
    original: Option<&IUIAutomationElement>,
    allowed: &impl Fn() -> bool,
) -> Option<(IUIAutomationElement, Sample)> {
    let mut first = original.cloned();
    let start = Instant::now();
    loop {
        if !allowed() {
            return None;
        }
        let now = focus(client, target, g)?;
        if let Some(previous) = &first {
            if !unsafe { client.CompareElements(previous, &now).ok()?.as_bool() } {
                return None;
            }
        } else {
            first = Some(now.clone());
        }
        match frame(target, screen, g)? {
            highlight::Highlight::Ready(sample) => {
                let Area(l, t, r, b) = sample.bounds;
                // A floating panel can cover the interior of the selection
                // even when the two drag endpoints still belong to Winc.
                for (x, y) in [
                    (l, t),
                    (r - 1, t),
                    (r - 1, b - 1),
                    (l, b - 1),
                    (l + (r - l) / 2, t + (b - t) / 2),
                ] {
                    if Gesture::window_at(super::ScreenPoint { x, y }) as usize != target.window {
                        return None;
                    }
                }
                return target.accepts(Target::current()).then_some((now, sample));
            }
            highlight::Highlight::Covered if start.elapsed() < Duration::from_millis(600) => {
                std::thread::sleep(Duration::from_millis(65));
            }
            _ => return None,
        }
    }
}

fn frame(target: Target, screen: Area, g: Gesture) -> Option<highlight::Highlight> {
    let hwnd = target.window as HWND;
    let mut origin = POINT::default();
    let mut client = RECT::default();
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if !(72..=768).contains(&dpi)
        || unsafe { GetClientRect(hwnd, &mut client) } == 0
        || unsafe { ClientToScreen(hwnd, &mut origin) } == 0
    {
        return None;
    }
    let px = |v| (v * dpi as i32 + 48) / 96;
    let a = g.start;
    let b = g.end;
    let dx = a.x.abs_diff(b.x);
    let dy = a.y.abs_diff(b.y);
    // Short drags need a small rim. A double-click or wrapped line has
    // unknown horizontal endpoints, so allow more room on that axis.
    let pad = if dx <= px(5) as u32 || dy > px(10) as u32 {
        px(520)
    } else {
        px(22)
    };
    let area = Area(
        a.x.min(b.x).checked_sub(pad)?.max(origin.x).max(screen.0),
        a.y.min(b.y)
            .checked_sub(px(52))?
            .max(origin.y + px(24))
            .max(screen.1),
        a.x.max(b.x)
            .checked_add(pad)?
            .min(origin.x + client.right)
            .min(screen.2),
        a.y.max(b.y)
            .checked_add(px(52))?
            .min(origin.y + client.bottom - px(14))
            .min(screen.3),
    );
    let w = area.2.checked_sub(area.0)?;
    let h = area.3.checked_sub(area.1)?;
    if !(8..=2600).contains(&w)
        || !(8..=448).contains(&h)
        || ![a, b]
            .iter()
            .all(|p| (area.0..area.2).contains(&p.x) && (area.1..area.3).contains(&p.y))
    {
        return None;
    }
    let pixels = blit(hwnd, area.0 - origin.x, area.1 - origin.y, w, h)?;
    highlight::extract(area, &pixels, g, px(32) as usize)
}

fn blit(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) -> Option<Vec<u32>> {
    unsafe {
        let source = GetDC(hwnd);
        if source.is_null() {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as _;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let dc = CreateCompatibleDC(source);
        let bitmap = CreateDIBSection(source, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut output = None;
        if !bitmap.is_null() && !bits.is_null() && !dc.is_null() {
            let old = SelectObject(dc, bitmap);
            if !old.is_null()
                && BitBlt(dc, 0, 0, w, h, source, x, y, SRCCOPY) != 0
                && GdiFlush() != 0
            {
                let data = std::slice::from_raw_parts(bits.cast::<u32>(), (w * h) as usize);
                output = Some(data.iter().map(|p| p & 0xffffff).collect());
            }
            if !old.is_null() {
                SelectObject(dc, old);
            }
        }
        if !dc.is_null() {
            DeleteDC(dc);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        ReleaseDC(hwnd, source);
        output
    }
}
