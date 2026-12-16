//! Presets share the region path except explicit whole-screen/window copy.
//! A delayed capture owns one host timer only until the selected deadline.
use super::*;
use crate::home::{CAPTURE, REGION_DELAY, REGION_FOCUS, REGION_FULL, REGION_LONG};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Storage::Xps::PrintWindow;

const DELAY: usize = 0x4341;
static BUSY: AtomicBool = AtomicBool::new(false);

pub(crate) fn append(m: HMENU, game: bool) -> bool {
    unsafe {
        let submenu = CreatePopupMenu();
        if submenu.is_null() {
            return false;
        }
        let ok = [
            (REGION_FULL, "截取全屏"),
            (REGION_FOCUS, "截取焦点窗口"),
            (REGION_LONG, "长截图"),
            (REGION_DELAY, "延迟截图"),
        ]
        .into_iter()
        .all(|(id, text)| AppendMenuW(submenu, MF_STRING, id, wide(text).as_ptr()) != 0)
            && AppendMenuW(
                m,
                MF_POPUP | if game { MF_GRAYED } else { 0 },
                submenu as usize,
                w!("更多截图方式"),
            ) != 0;
        if !ok {
            DestroyMenu(submenu);
        }
        ok
    }
}

unsafe extern "system" fn delayed(host: HWND, _: u32, id: usize, _: u32) {
    unsafe {
        KillTimer(host, id);
    }
    if id == DELAY && crate::STATE.with_borrow(|s| s.tools.is_some() && !s.game_mode) {
        capture(host, false, None, CAPTURE);
    }
}

pub(crate) fn run(host: HWND, cmd: usize, anchor: Option<POINT>, focus: HWND) {
    if cmd & 255 == REGION_DELAY {
        let seconds = if cmd >> 8 == 0 {
            3
        } else {
            (cmd >> 8).min(65535)
        };
        if unsafe { SetTimer(host, DELAY, (seconds * 1000) as u32, Some(delayed)) } == 0 {
            crate::tools::surface_notice("无法启动延迟截图");
        }
        return;
    }
    if !matches!(cmd, REGION_FOCUS | REGION_FULL) {
        capture(host, false, anchor, cmd);
        return;
    }
    if long::activate() || session::resume() {
        return;
    }
    if BUSY.load(Ordering::Acquire) {
        crate::tools::surface_notice("正在截取焦点窗口");
        return;
    }
    let prior = unsafe { (GetClipboardSequenceNumber(), GetClipboardOwner()) };
    if cmd == REGION_FULL {
        let Some(r) = placement::monitor(anchor) else {
            return;
        };
        let area = Area {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        };
        let hidden = crate::home::hide_for_capture();
        let image = Canvas::allocate(area, None);
        if let Some(home) = hidden {
            crate::home::show_after_capture(home);
        }
        let result = image.and_then(|mut c| {
            c.selection = Area { x: 0, y: 0, ..area };
            dib::Packed::render(&c)
        });
        match result {
            None => crate::tools::surface_notice("截取全屏失败"),
            Some(data) => {
                if let Err(e) = data.copy_capture(host, prior, || unsafe { IsWindow(host) != 0 }) {
                    crate::tools::surface_notice(e);
                }
            }
        }
        return;
    }
    let Some((pid, rect)) = bounds(focus) else {
        crate::tools::surface_notice("无法捕获焦点窗口");
        return;
    };
    let target = focus as usize;
    let owner = host as usize;
    let old = prior.1 as usize;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(4);
    BUSY.store(true, Ordering::Release);
    let worker = std::thread::Builder::new()
        .name("focused-window".into())
        .spawn(move || {
            struct Release;
            impl Drop for Release {
                fn drop(&mut self) {
                    BUSY.store(false, Ordering::Release);
                }
            }
            let _release = Release;
            let target = target as HWND;
            let host = owner as HWND;
            let valid = || {
                bounds(target) == Some((pid, rect))
                    && std::time::Instant::now() < until
                    && unsafe { IsWindow(host) != 0 }
            };
            if !valid() {
                return;
            }
            let mut canvas = match Canvas::allocate_dib(
                rect,
                None,
                Some(&vec![0u8; (rect.w * rect.h * 4) as usize]),
            ) {
                Some(c) => c,
                None => return,
            };
            if unsafe { PrintWindow(target, canvas.dc, 2) } == 0 || !valid() {
                return;
            }
            canvas.selection = Area { x: 0, y: 0, ..rect };
            if let Some(data) = dib::Packed::render(&canvas) {
                let _ = data.copy_capture(host, (prior.0, old as HWND), valid);
            }
        });
    if worker.is_err() {
        BUSY.store(false, Ordering::Release);
        crate::tools::surface_notice("无法启动窗口截图");
    }
}

fn bounds(hwnd: HWND) -> Option<(u32, Area)> {
    unsafe {
        let mut rect = RECT::default();
        let mut pid = 0;
        let mut affinity = 0;
        if hwnd.is_null()
            || GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || pid == 0
            || pid == std::process::id()
            || IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
            || GetWindowRect(hwnd, &mut rect) == 0
            || (GetWindowDisplayAffinity(hwnd, &mut affinity) != 0 && affinity != WDA_NONE)
        {
            return None;
        }
        let (w, h) = (
            rect.right.checked_sub(rect.left)?,
            rect.bottom.checked_sub(rect.top)?,
        );
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 33_554_432 {
            return None;
        }
        Some((
            pid,
            Area {
                x: rect.left,
                y: rect.top,
                w,
                h,
            },
        ))
    }
}
