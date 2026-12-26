//! Physical layout plus window identities only. No window titles, executable
//! names, desktop thumbnails or open process handles are retained.
use super::*;
use windows_sys::Win32::{
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
};

#[derive(Clone, Debug, PartialEq)]
pub(in crate::surface) struct Display {
    handle: usize,
    name: [u16; 32],
    pub(in crate::surface) screen: Area,
    primary: bool,
    dpi: (u32, u32),
}

pub(in crate::surface) fn layout() -> Option<Vec<Display>> {
    unsafe extern "system" fn visit(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> i32 {
        let items = unsafe { &mut *(lp as *mut Vec<Display>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let (mut dx, mut dy) = (0, 0);
        if items.len() >= 32
            || unsafe { GetMonitorInfoW(m, &mut info.monitorInfo) } == 0
            || unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) } < 0
            || dx == 0
            || dy == 0
            || info.szDevice[0] == 0
        {
            return 0;
        }
        let r = info.monitorInfo.rcMonitor;
        let screen = bounds(r);
        if !(1..=32767).contains(&screen.w) || !(1..=32767).contains(&screen.h) {
            return 0;
        }
        items.push(Display {
            handle: m as usize,
            name: info.szDevice,
            screen,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            dpi: (dx, dy),
        });
        1
    }
    let mut items: Vec<Display> = vec![];
    if unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null_mut(),
            Some(visit),
            (&raw mut items) as LPARAM,
        )
    } == 0
        || items.is_empty()
    {
        return None;
    }
    items.sort_by_key(|m| m.handle);
    Some(items)
}

pub(super) fn bounds(r: RECT) -> Area {
    Area {
        x: r.left,
        y: r.top,
        w: r.right.saturating_sub(r.left),
        h: r.bottom.saturating_sub(r.top),
    }
}

pub(super) fn overlaps(a: Area, b: Area) -> bool {
    a.x < b.x.saturating_add(b.w)
        && a.y < b.y.saturating_add(b.h)
        && b.x < a.x.saturating_add(a.w)
        && b.y < a.y.saturating_add(a.h)
}

pub(in crate::surface) fn contains(a: Area, b: Area) -> bool {
    b.w > 0
        && b.h > 0
        && a.x <= b.x
        && a.y <= b.y
        && b.x
            .checked_add(b.w)
            .is_some_and(|r| r <= a.x.saturating_add(a.w))
        && b.y
            .checked_add(b.h)
            .is_some_and(|y| y <= a.y.saturating_add(a.h))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::surface) struct Window {
    pub(in crate::surface) handle: usize,
    pub(in crate::surface) pid: u32,
    pub(in crate::surface) thread: u32,
    pub(in crate::surface) frame: Area,
}

pub(in crate::surface) type Watch = Vec<Window>;

// The prompt obscures WindowFromPoint. Walk Z order, stopping at the first
// complete cover. A partial occluder invalidates automatic preselection.
pub(super) fn watch(crop: Area, ignore: HWND) -> Option<Watch> {
    watch_except(crop, [ignore, null_mut()])
}

// The long capture controller and its outline are both excluded from capture.
// Other windows owned by the same host (including pins) must remain observable.
pub(in crate::surface) fn watch_except(crop: Area, ignore: [HWND; 2]) -> Option<Watch> {
    struct Scan {
        crop: Area,
        ignore: [HWND; 2],
        windows: Watch,
        done: bool,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lp: LPARAM) -> i32 {
        unsafe {
            let scan = &mut *(lp as *mut Scan);
            let mut r = RECT::default();
            let mut cloaked = 0u32;
            if scan.ignore.contains(&hwnd)
                || IsWindowVisible(hwnd) == 0
                || IsIconic(hwnd) != 0
                || GetWindowRect(hwnd, &mut r) == 0
                || r.right <= r.left
                || r.bottom <= r.top
                || !overlaps(bounds(r), scan.crop)
                || (DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4)
                    >= 0
                    && cloaked != 0)
            {
                return 1;
            }
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(hwnd, &mut pid);
            let mut affinity = 0;
            if pid == 0
                || thread == 0
                || scan.windows.len() == 64
                || (GetWindowDisplayAffinity(hwnd, &mut affinity) != 0 && affinity != WDA_NONE)
            {
                return 0;
            }
            let frame = bounds(r);
            scan.windows.push(Window {
                handle: hwnd as usize,
                pid,
                thread,
                frame,
            });
            scan.done = contains(frame, scan.crop);
            (!scan.done) as i32
        }
    }
    let mut scan = Scan {
        crop,
        ignore,
        windows: vec![],
        done: false,
    };
    let ok = unsafe { EnumWindows(Some(visit), (&raw mut scan) as LPARAM) };
    (scan.done || ok != 0).then_some(scan.windows)
}

#[cfg(test)]
pub(in crate::surface) fn sample_layout() -> Vec<Display> {
    [(-1920, 144), (0, 96)]
        .into_iter()
        .enumerate()
        .map(|(n, (x, dpi))| Display {
            handle: n + 1,
            name: [n as u16 + 65; 32],
            screen: Area {
                x,
                y: 0,
                w: 1920,
                h: 1080,
            },
            primary: x == 0,
            dpi: (dpi, dpi),
        })
        .collect()
}

#[cfg(test)]
#[test]
fn layout_detects_scale_origin_device_and_primary_changes() {
    let l = sample_layout();
    let mut changed = l.clone();
    changed[0].dpi = (96, 96);
    assert_ne!(changed, l);
    let mut changed = l.clone();
    changed[0].name[1] = 9;
    assert_ne!(changed, l);
    let mut changed = l.clone();
    changed[0].primary = true;
    assert_ne!(changed, l);
    let mut changed = l.clone();
    changed[1].screen.y = -1;
    assert_ne!(changed, l);
}
