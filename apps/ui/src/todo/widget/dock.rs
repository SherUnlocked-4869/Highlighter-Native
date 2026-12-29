//! Work in physical client coordinates. The window never straddles two
//! monitors just to expose a grip. A temporary window region also makes
//! the covered part pass clicks to the desktop without another HWND.
use super::*;
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::*,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
        WindowsAndMessaging::*,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BoxPx {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl From<RECT> for BoxPx {
    fn from(r: RECT) -> Self {
        Self {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        }
    }
}
impl BoxPx {
    fn right(self) -> i32 {
        self.x + self.w
    }
    fn bottom(self) -> i32 {
        self.y + self.h
    }
    fn inside(self, p: POINT) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }
}

fn scaled(n: i32, dpi: i32) -> i32 {
    (n * dpi + 48) / 96
}

fn snap(work: BoxPx, client: BoxPx, dpi: i32) -> Option<(Edge, BoxPx)> {
    if client.w <= 0
        || client.h <= 0
        || client.w > work.w
        || client.h > work.h
        || (client.w == work.w && client.h == work.h)
    {
        return None;
    }
    let (edge, distance) = [
        (Edge::Left, client.x - work.x),
        (Edge::Right, work.right() - client.right()),
        (Edge::Top, client.y - work.y),
        (Edge::Bottom, work.bottom() - client.bottom()),
    ]
    .into_iter()
    .min_by_key(|p| p.1.abs())?;
    if distance.abs() > scaled(14, dpi) {
        return None;
    }
    let mut rect = client;
    rect.x = rect.x.clamp(work.x, work.right() - rect.w);
    rect.y = rect.y.clamp(work.y, work.bottom() - rect.h);
    match edge {
        Edge::Left => rect.x = work.x,
        Edge::Right => rect.x = work.right() - rect.w,
        Edge::Top => rect.y = work.y,
        Edge::Bottom => rect.y = work.bottom() - rect.h,
    }
    Some((edge, rect))
}

pub(super) const GRIP: i32 = 12;
pub(super) const LENGTH: i32 = 60;

// Slide toward the chosen edge first. Contract the other axis more gently
// so the contents keep their scale and settle into a short centered grip.
fn region(client: BoxPx, window: BoxPx, dpi: i32, edge: Edge, amount: f32) -> BoxPx {
    let amount = amount.clamp(0., 1.);
    let shrink = |full: i32, end: i32, portion: f32| {
        full - ((full - scaled(end, dpi).min(full)) as f32 * portion).round() as i32
    };
    let narrow = |full| shrink(full, GRIP, amount);
    let long = |full| shrink(full, LENGTH, amount * amount);
    let (w, h) = match edge {
        Edge::Left | Edge::Right => (narrow(client.w), long(client.h)),
        _ => (long(client.w), narrow(client.h)),
    };
    let x = client.x - window.x
        + match edge {
            Edge::Left => 0,
            Edge::Right => client.w - w,
            _ => (client.w - w) / 2,
        };
    let y = client.y - window.y
        + match edge {
            Edge::Top => 0,
            Edge::Bottom => client.h - h,
            _ => (client.h - h) / 2,
        };
    BoxPx { x, y, w, h }
}

fn geometry(hwnd: HWND) -> Option<(BoxPx, BoxPx, i32)> {
    unsafe {
        let mut outside = RECT::default();
        let mut inside = RECT::default();
        let mut origin = POINT::default();
        if GetWindowRect(hwnd, &mut outside) == 0
            || GetClientRect(hwnd, &mut inside) == 0
            || ClientToScreen(hwnd, &mut origin) == 0
        {
            return None;
        }
        let client = BoxPx {
            x: origin.x,
            y: origin.y,
            ..inside.into()
        };
        Some((outside.into(), client, GetDpiForWindow(hwnd).max(96) as i32))
    }
}

fn bounds(hwnd: HWND) -> Option<(BoxPx, BoxPx, BoxPx, i32)> {
    let (frame, client, dpi) = geometry(hwnd)?;
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        (GetMonitorInfoW(monitor, &mut info) != 0).then(|| (frame, client, info.rcWork.into(), dpi))
    }
}

pub(super) fn prepare(hwnd: HWND) -> Result<Option<Edge>, ()> {
    let mut point = POINT::default();
    unsafe {
        if IsIconic(hwnd) != 0
            || IsZoomed(hwnd) != 0
            || IsWindowVisible(hwnd) == 0
            || GetAsyncKeyState(i32::from(VK_LBUTTON)) < 0
            || GetCursorPos(&mut point) == 0
        {
            return Ok(None);
        }
    }
    let Some((frame, client, work, dpi)) = bounds(hwnd) else {
        return Ok(None);
    };
    let Some((_, snapped)) = snap(work, client, dpi) else {
        return Ok(None);
    };
    if client.inside(point) || snapped.inside(point) {
        return Ok(None);
    }
    if snapped != client
        && unsafe {
            SetWindowPos(
                hwnd,
                null_mut(),
                frame.x + snapped.x - client.x,
                frame.y + snapped.y - client.y,
                0,
                0,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE,
            )
        } == 0
    {
        return Err(());
    }
    // A monitor or DPI change during SetWindowPos invalidates the old client
    // offsets. Re-read the actual location before transferring the region.
    let (_, client, work, dpi) = bounds(hwnd).ok_or(())?;
    let Some((edge, target)) = snap(work, client, dpi) else {
        return Ok(None);
    };
    if target != client {
        return Ok(None);
    }
    Ok(Some(edge))
}

// Adjacent animation frames can round to the same physical pixels. Replacing
// that region would ask Windows to repaint the window and its frame again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Clip {
    window: usize,
    rect: BoxPx,
    diameter: i32,
}

impl Clip {
    fn apply(
        self,
        active: &mut Option<Self>,
        install: impl FnOnce() -> Result<(), ()>,
    ) -> Result<(), ()> {
        if *active != Some(self) {
            install()?;
            *active = Some(self);
        }
        Ok(())
    }
}

pub(super) fn clip(
    hwnd: HWND,
    edge: Edge,
    amount: f32,
    active: &mut Option<Clip>,
) -> Result<(), ()> {
    let (frame, client, dpi) = geometry(hwnd).ok_or(())?;
    if client.w <= 0 || client.h <= 0 {
        return Err(());
    }
    let r = region(client, frame, dpi, edge, amount);
    let diameter = scaled(GRIP, dpi).min(r.w.min(r.h));
    let next = Clip {
        window: hwnd as usize,
        rect: r,
        diameter,
    };
    next.apply(active, || unsafe {
        let handle = CreateRoundRectRgn(r.x, r.y, r.right(), r.bottom(), diameter, diameter);
        if handle.is_null() {
            return Err(());
        }
        if events::masking(|| SetWindowRgn(hwnd, handle, 1)) == 0 {
            DeleteObject(handle);
            return Err(());
        }
        Ok(())
    })
}

pub(super) fn unfold(hwnd: HWND) -> bool {
    events::masking(|| unsafe { SetWindowRgn(hwnd, null_mut(), 1) != 0 })
}

/// GPUI normally owns a premultiplied DirectComposition swap chain. Apply
/// background alpha in GPUI there; never add WS_EX_LAYERED to that path.
/// The non-composition swap chain ignores alpha, so use window alpha there.
pub(super) fn transparency(hwnd: HWND, w: &Window, value: u8) -> Result<bool, ()> {
    let flags = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    if flags & WS_EX_NOREDIRECTIONBITMAP != 0 {
        w.set_background_appearance(if value == 0 {
            gpui::WindowBackgroundAppearance::Opaque
        } else {
            gpui::WindowBackgroundAppearance::Transparent
        });
        return Ok(true);
    }
    unsafe {
        if value == 0 {
            if flags & WS_EX_LAYERED != 0 {
                SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
                SetWindowLongW(hwnd, GWL_EXSTYLE, (flags & !WS_EX_LAYERED) as i32);
                if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED != 0 {
                    return Err(());
                }
            }
        } else {
            if flags & WS_EX_LAYERED == 0 {
                SetWindowLongW(hwnd, GWL_EXSTYLE, (flags | WS_EX_LAYERED) as i32);
            }
            let alpha = ((100 - u32::from(value)) * 255 / 100) as u8;
            if SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) == 0 {
                SetWindowLongW(hwnd, GWL_EXSTYLE, flags as i32);
                return Err(());
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_new_physical_clips_repaint_and_failed_updates_are_retried() {
        let client = BoxPx {
            x: -370,
            y: 4,
            w: 360,
            h: 520,
        };
        let mask = |amount| Clip {
            window: 1,
            rect: region(client, client, 120, Edge::Left, amount),
            diameter: scaled(GRIP, 120),
        };
        let mut active = None;
        let mut updates = 0;
        for amount in [0., 0.0001, 0.5, 0.9999, 1., 0.5, 0.5001] {
            let frame = mask(amount);
            frame
                .apply(&mut active, || {
                    updates += 1;
                    Ok(())
                })
                .unwrap();
            assert_eq!(active, Some(frame));
        }
        assert_eq!(updates, 4);

        let changed = Clip {
            diameter: scaled(GRIP, 144),
            ..mask(0.5)
        };
        assert!(changed.apply(&mut active, || Err(())).is_err());
        assert_eq!(active, Some(mask(0.5)));
        changed.apply(&mut active, || Ok(())).unwrap();
        assert_eq!(active, Some(changed));
        let other = Clip {
            window: 2,
            ..changed
        };
        other.apply(&mut active, || Ok(())).unwrap();
        assert_eq!(active, Some(other));
    }

    #[test]
    fn edge_threshold_and_grip_follow_the_negative_monitor_work_area() {
        let work = BoxPx {
            x: -1920,
            y: -110,
            w: 1920,
            h: 1040,
        };
        for dpi in [96, 120, 144, 192] {
            let gap = scaled(14, dpi);
            let c = BoxPx {
                x: work.x + 130,
                y: 220,
                w: 410,
                h: 390,
            };
            assert!(snap(work, c, dpi).is_none());
            assert!(
                snap(
                    work,
                    BoxPx {
                        x: work.x + gap + 1,
                        ..c
                    },
                    dpi
                )
                .is_none()
            );
            for (edge, client) in [
                (
                    Edge::Left,
                    BoxPx {
                        x: work.x - gap,
                        ..c
                    },
                ),
                (
                    Edge::Right,
                    BoxPx {
                        x: work.right() - c.w - gap,
                        ..c
                    },
                ),
                (
                    Edge::Top,
                    BoxPx {
                        y: work.y + gap,
                        ..c
                    },
                ),
                (
                    Edge::Bottom,
                    BoxPx {
                        y: work.bottom() - c.h + gap,
                        ..c
                    },
                ),
            ] {
                let (chosen, out) = snap(work, client, dpi).unwrap();
                assert_eq!(chosen, edge);
                assert_eq!(snap(work, out, dpi), Some((edge, out)));
                let frame = BoxPx {
                    x: out.x - 10,
                    y: out.y - 7,
                    w: out.w + 20,
                    h: out.h + 17,
                };
                let mut previous = region(out, frame, dpi, edge, 0.);
                assert_eq!((previous.w, previous.h), (out.w, out.h));
                for step in 1..=20 {
                    let r = region(out, frame, dpi, edge, step as f32 / 20.);
                    assert!(r.x >= previous.x && r.y >= previous.y);
                    assert!(r.right() <= previous.right() && r.bottom() <= previous.bottom());
                    assert!(r.w > 0 && r.h > 0);
                    previous = r;
                }
                let grip = region(out, frame, dpi, edge, 1.);
                assert_eq!(grip.w.min(grip.h), scaled(GRIP, dpi));
                assert_eq!(grip.w.max(grip.h), scaled(LENGTH, dpi));
                assert!(
                    grip.x >= 10
                        && grip.y >= 7
                        && grip.right() <= out.w + 10
                        && grip.bottom() <= out.h + 7
                );
                match edge {
                    Edge::Left => assert_eq!(grip.x + frame.x, work.x),
                    Edge::Top => assert_eq!(grip.y + frame.y, work.y),
                    Edge::Right => assert_eq!(grip.right() + frame.x, work.right()),
                    Edge::Bottom => assert_eq!(grip.bottom() + frame.y, work.bottom()),
                }
            }
        }
    }
    #[test]
    fn oversized_and_fullscreen_windows_are_never_folded() {
        let w = BoxPx {
            x: 0,
            y: 0,
            w: 620,
            h: 480,
        };
        assert_eq!(snap(w, w, 96), None);
        assert_eq!(snap(w, BoxPx { h: 481, ..w }, 96), None);
    }
}
