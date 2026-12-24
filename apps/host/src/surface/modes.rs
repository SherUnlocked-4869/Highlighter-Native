//! Presets share the region path except explicit whole-screen/window copy.
//! A delayed capture owns one host timer only until the selected deadline.
use super::*;
use crate::home::{CAPTURE, REGION_DELAY, REGION_FOCUS, REGION_FULL, REGION_LONG};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Storage::Xps::PrintWindow;

const DELAY: usize = 0x4341;
static BUSY: AtomicBool = AtomicBool::new(false);
pub(crate) const FAILURE: u32 = WM_APP + 94;

pub(crate) fn failed(code: usize) {
    crate::tools::surface_notice(match code {
        1 => "捕获焦点窗口超时",
        2 => "窗口或剪贴板已变，未复制",
        3 => "无法写入剪贴板，未复制",
        4 => "图片已写入，剪贴板关闭失败",
        5 => "图片已复制，自动保存失败。请检查截图导出目录或稍后重试。",
        _ => "无法捕获焦点窗口",
    });
}

pub(crate) fn append(m: HMENU, game: bool) -> bool {
    unsafe {
        let submenu = CreatePopupMenu();
        if submenu.is_null() {
            return false;
        }
        let ok = [
            (REGION_FULL, "截取全屏"),
            (REGION_FOCUS, "截取焦点窗口"),
            (REGION_DELAY, "延迟截图（3 秒）"),
            (REGION_LONG, "长截图"),
        ]
        .into_iter()
        .all(|(id, text)| AppendMenuW(submenu, MF_STRING, id, wide(tr(text)).as_ptr()) != 0)
            && AppendMenuW(
                m,
                MF_POPUP | if game { MF_GRAYED } else { 0 },
                submenu as usize,
                wide(tr("更多截图方式")).as_ptr(),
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

fn begin_copy() -> Option<(u32, HWND)> {
    if long::activate() || session::resume() {
        return None;
    }
    if BUSY.load(Ordering::Acquire) {
        crate::tools::surface_notice("正在截取焦点窗口");
        return None;
    }
    Some(unsafe { (GetClipboardSequenceNumber(), GetClipboardOwner()) })
}

pub(super) fn application_window(hwnd: HWND) -> bool {
    unsafe {
        if hwnd.is_null()
            || hwnd == GetDesktopWindow()
            || hwnd == GetShellWindow()
            || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0
        {
            return false;
        }
        let mut class = [0u16; 128];
        let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        n > 0 && !matches!(
            String::from_utf16_lossy(&class[..n as usize]).as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "NotifyIconOverflowWindow"
        )
    }
}

// Only the home launcher itself takes foreground away from the intended
// application. Never resolve a different target for the tray or a hotkey.
pub(crate) fn focus_from_home(host: HWND, home: HWND) {
    let Some(prior) = begin_copy() else { return };
    if unsafe { GetForegroundWindow() } != home {
        return crate::tools::surface_notice("前台窗口已切换，已取消截图");
    }
    let hidden = match crate::home::hide_for_capture() {
        Ok(hidden) => hidden,
        Err(error) => return crate::tools::surface_notice(error),
    };
    let target = if hidden.is_some() {
        let foreground = unsafe { GetForegroundWindow() };
        if foreground == home || !application_window(foreground) {
            return crate::tools::surface_notice("未找到可截取的应用窗口");
        }
        foreground
    } else {
        home
    };
    // The worker reads this specific HWND with PrintWindow/WGC. Once the
    // target is locked it no longer depends on the desktop stacking order.
    copy_window(host, target, prior);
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
    let Some(prior) = begin_copy() else { return };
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
        let mut image = match Canvas::desktop(area, false) {
            Ok(canvas) => canvas,
            Err(error) => return crate::tools::surface_notice(error),
        };
        image.selection = Area { x: 0, y: 0, ..area };
        let result = Snapshot::finished(&image)
            .and_then(|frame| Some((dib::Packed::pack_ref(&frame)?, frame)));
        drop(image);
        match result {
            None => crate::tools::surface_notice("截取全屏失败"),
            Some((data, frame)) => {
                let plan = gallery::Writes::for_copy(host, gallery::Source::Region);
                if let Err(e) = data.copy_capture(host, prior, || unsafe { IsWindow(host) != 0 }) {
                    crate::tools::surface_notice(e);
                } else {
                    plan.submit(gallery::Frame::Image(frame.into()));
                }
            }
        }
        return;
    }
    copy_window(host, focus, prior);
}

fn copy_window(host: HWND, focus: HWND, prior: (u32, HWND)) {
    let Some((pid, rect)) = bounds(focus) else {
        crate::tools::surface_notice("无法捕获焦点窗口");
        return;
    };
    // This path reads a specific HWND directly, even when it is obscured.
    // Never silently substitute a different application for the chosen one.
    if crate::home::excluded_from_capture(pid) {
        crate::tools::surface_notice("已开启截图时隐藏主界面，请先切换到目标窗口");
        return;
    }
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
            let prior = (prior.0, old as HWND);
            let unchanged = || {
                valid() && prior == unsafe { (GetClipboardSequenceNumber(), GetClipboardOwner()) }
            };
            let picture = if unchanged() {
                printed(target, rect)
            } else {
                None
            };
            // Resolve exactly the original HWND, even if it is obscured now.
            // Never use a rectangle from a newly foreground desktop or window.
            let picture = picture.or_else(|| {
                if !unchanged() {
                    return None;
                }
                let (w, h, mut pixels) = live::snapshot(target as usize, until)?;
                if !unchanged() {
                    return None;
                }
                packed(w, h, &mut pixels)
            });
            let code = if std::time::Instant::now() >= until {
                1
            } else if !unchanged() {
                2
            } else if let Some(image) = picture {
                let plan = gallery::Writes::for_copy(host, gallery::Source::Focus);
                let history = plan
                    .needed()
                    .then(|| gallery::Frame::packed(&image))
                    .flatten();
                match image.copy_capture(host, prior, valid) {
                    Ok(()) => {
                        if let Some(frame) = history {
                            plan.submit(frame);
                        } else if plan.needed() {
                            plan.missed();
                        }
                        return;
                    }
                    Err("窗口或剪贴板已变，未复制" | "窗口已切换，未复制") => {
                        2
                    }
                    Err("图片已写入，剪贴板关闭失败") => 4,
                    Err(_) => 3,
                }
            } else {
                0
            };
            // Notices are owned by the host thread, not the capture worker.
            unsafe {
                PostMessageW(host, FAILURE, code, 0);
            }
        });
    if worker.is_err() {
        BUSY.store(false, Ordering::Release);
        crate::tools::surface_notice("无法启动窗口截图");
    }
}

fn printed(hwnd: HWND, rect: Area) -> Option<dib::Packed> {
    if unsafe { IsHungAppWindow(hwnd) } != 0 {
        return None;
    }
    let canvas = Canvas::allocate_dib(rect, BitmapSource::Fill(0))?;
    unsafe {
        if PrintWindow(hwnd, canvas.dc, 2) == 0 || GdiFlush() == 0 {
            return None;
        }
        let mut bitmap = DIBSECTION::default();
        let size = size_of::<DIBSECTION>() as i32;
        if GetObjectW(canvas.bmp, size, (&raw mut bitmap).cast()) != size
            || bitmap.dsBm.bmBits.is_null()
            || bitmap.dsBm.bmWidthBytes != rect.w * 4
            || bitmap.dsBm.bmHeight.unsigned_abs() != rect.h as u32
            || bitmap.dsBmih.biBitCount != 32
        {
            return None;
        }
        // This worker alone owns the top-down DIB until packing has finished.
        let pixels = std::slice::from_raw_parts_mut(
            bitmap.dsBm.bmBits.cast::<u8>(),
            (rect.w * rect.h * 4) as usize,
        );
        packed(rect.w as usize, rect.h as usize, pixels)
    }
}

fn packed(width: usize, height: usize, pixels: &mut [u8]) -> Option<dib::Packed> {
    if width == 0 || height == 0 || pixels.len() != width * height * 4 {
        return None;
    }
    // Same near-black threshold as the original 32 x 32 blank-frame check.
    // Work on the raw BGRA surface, without a PNG encode/decode round trip.
    let (columns, rows) = (width.min(32), height.min(32));
    let visible = (0..rows).any(|r| {
        let y = (2 * r + 1) * height / (2 * rows);
        (0..columns).any(|c| {
            let x = (2 * c + 1) * width / (2 * columns);
            let i = (y * width + x) * 4;
            pixels[i..i + 3].iter().any(|v| *v > 2)
        })
    });
    if !visible {
        return None;
    }
    for px in pixels.chunks_exact_mut(4) {
        px[3] = 255;
    }
    dib::Packed::from_top_down(width, height, pixels)
}

pub(super) fn bounds(hwnd: HWND) -> Option<(u32, Area)> {
    unsafe {
        let mut rect = RECT::default();
        let mut pid = 0;
        let mut affinity = 0;
        let mut cloaked = 0u32;
        if hwnd.is_null()
            || GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || pid == 0
            || pid == std::process::id()
            || IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
            || (DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4)
                == 0
                && cloaked != 0)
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
