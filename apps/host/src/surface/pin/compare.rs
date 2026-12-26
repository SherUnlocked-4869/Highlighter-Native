//! Compare a flattened pin with a single, explicitly confirmed screen crop.
//! The pin and the capture editor never own the comparison window's pixels.
use super::*;
pub(in crate::surface) mod identity;
mod picker;
use identity::{Display, Watch, Window};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;

#[derive(Clone)]
pub(in crate::surface) struct Origin {
    crop: Area,
    screen: Area,
    layout: Vec<Display>,
    source: Option<Window>,
}

impl Origin {
    fn usable(&self, layout: &[Display], windows: &[Window]) -> bool {
        self.layout == layout
            && layout.iter().any(|d| d.screen == self.screen)
            && identity::contains(self.screen, self.crop)
            && self
                .source
                .is_some_and(|source| source.covers(self.crop) && windows == [source])
    }
}

// WM_DISPLAYCHANGE and WM_DPICHANGED retire an active mask. Defer monitor
// enumeration until committing an ordinary pin, off the mask's first frame.
pub(in crate::surface) fn remember(hwnd: HWND, crop: Area) -> Option<Box<Origin>> {
    let (screen, source) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        if c.pinned || c.editor.whiteboard || c.editor.output.enabled || c.editor.reedit.is_some() {
            return None;
        }
        Some((c.screen, c.smart.as_ref()?.covering_window(c.selection)))
    })?;
    if !identity::contains(screen, crop) || !placement::full_display(screen) {
        return None;
    }
    let source = source.and_then(|(handle, pid, frame)| {
        let mut actual = 0;
        let thread = unsafe { GetWindowThreadProcessId(handle as HWND, &mut actual) };
        (thread != 0 && actual == pid).then_some(Window {
            handle,
            pid,
            thread,
            frame,
            // Only allow automatic preselection if a new Z-order walk
            // verifies this was a single ordinary window.
            overlay: false,
        })
    });
    Some(Box::new(Origin {
        screen,
        crop,
        layout: identity::layout()?,
        source,
    }))
}

fn allowed(a: Area) -> bool {
    crate::surface::gallery::comparison_size(a.w as u32, a.h as u32)
}

fn current(hwnd: HWND, id: u64) -> bool {
    CANVASES.with_borrow(|all| {
        all.get(&hwnd).is_some_and(|c| {
            c.pinned
                && c.editor.pin.id == id
                && c.pass != Mode::Changing
                && !c.editor.pin.batch_hidden
                && c.editor.recognition.review_window().is_none()
        })
    }) && !session::hidden(hwnd)
}

// The guard owns visibility only for the windows it successfully hid. It
// doesn't change batch visibility, opacity, geometry, recovery keys or mode.
struct Hidden(Vec<(HWND, u64)>);

impl Hidden {
    fn begin(screen: Area) -> Option<Self> {
        locate::end();
        let pins = CANVASES.with_borrow(|all| {
            all.iter()
                .filter_map(|(&h, c)| {
                    (c.pinned && identity::overlaps(c.screen, screen))
                        .then_some((h, c.editor.pin.id))
                })
                .collect::<Vec<_>>()
        });
        let mut guard = Self(Vec::new());
        for (h, id) in pins {
            if unsafe { IsWindowVisible(h) } == 0 {
                continue;
            }
            if id == 0 || !current(h, id) {
                return None;
            }
            badge::hide(h);
            if !current(h, id) || unsafe { IsWindowVisible(h) } == 0 {
                continue;
            }
            guard.0.push((h, id));
            unsafe {
                ShowWindow(h, SW_HIDE);
            }
            if unsafe { IsWindowVisible(h) } != 0 {
                return None;
            }
        }
        Some(guard)
    }

    fn concealed(&self) -> bool {
        self.0
            .iter()
            .all(|&(h, id)| current(h, id) && unsafe { IsWindowVisible(h) } == 0)
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        for &(hwnd, id) in self.0.iter().rev() {
            if !current(hwnd, id) {
                continue;
            }
            unsafe {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                if IsWindowVisible(hwnd) == 0 && current(hwnd, id) {
                    ShowWindow(hwnd, SW_SHOWNA);
                }
            }
            if current(hwnd, id) && CANVASES.with_borrow(|all| all[&hwnd].pass == Mode::Through) {
                badge::show(hwnd);
            }
        }
    }
}

struct Session {
    source: HWND,
    id: u64,
    owner: HWND,
    layout: Vec<Display>,
    screen: Area,
    hidden: Hidden,
}

impl Session {
    fn frame(&self, crop: Area, expected: &Watch) -> Option<(Snapshot, Canvas)> {
        // The picker has already been destroyed. Reject a change between
        // preview, composition and BitBlt; never silently move the crop.
        let valid = || {
            allowed(crop)
                && identity::contains(self.screen, crop)
                && interactive_id(self.source) == Some(self.id)
                && self.hidden.concealed()
                && identity::layout().as_ref() == Some(&self.layout)
                && identity::watch(crop, null_mut()).as_ref() == Some(expected)
        };
        if unsafe { DwmFlush() } < 0 || !valid() {
            return None;
        }
        let latest = Canvas::allocate(crop, None)?;
        if !valid() {
            return None;
        }
        let before = CANVASES.with_borrow(|all| {
            let c = all.get(&self.source)?;
            if !allowed(c.selection) || c.editor.busy() || c.editor.pin.id != self.id {
                return None;
            }
            Snapshot::region(
                c,
                Area {
                    x: 0,
                    y: 0,
                    ..c.selection
                },
            )
        })?;
        Some((before, latest))
    }

    fn finish(self, crop: Area, expected: Watch) {
        let pair = self.frame(crop, &expected);
        let (screen, owner) = (self.screen, self.owner);
        drop(self);
        if let Some((before, latest)) = pair
            && viewer::compare(owner, screen, before, latest)
        {
            return;
        }
        failed();
    }
}

fn failed() {
    crate::tools::surface_notice(pick(
        "无法对比，屏幕或窗口可能已变化，请重新框选",
        "Could not compare. The screen or window may have changed. Select again.",
        "無法對比，螢幕或視窗可能已變化，請重新框選",
    ));
}

pub(super) fn start(source: HWND, id: u64) {
    if let Err(reason) = prepare(source, id) {
        crate::tools::surface_notice(reason);
    }
}

fn prepare(source: HWND, id: u64) -> Result<(), &'static str> {
    let unavailable = pick(
        "暂时无法重截，请关闭预览后重试",
        "Close the preview before recapturing.",
        "暫時無法重截，請關閉預覽後重試",
    );
    if viewer::active()
        || picker::active()
        || live::pointer_zoom(source)
        || long_view::active(source)
        || interactive_id(source) != Some(id)
        || session::waiting()
    {
        return Err(unavailable);
    }
    let (size, original) = CANVASES
        .with_borrow(|all| {
            let c = all.get(&source)?;
            (!c.editor.busy() && !all.values().any(|v| !v.pinned))
                .then(|| (c.selection, c.editor.pin.origin.clone()))
        })
        .ok_or(unavailable)?;
    if !allowed(size) {
        return Err(pick(
            "图片过大，请先拆图再对比",
            "Image too large. Split it before comparing.",
            "圖片過大，請先拆圖再對比",
        ));
    }
    let owner = unsafe { GetWindow(source, GW_OWNER) };
    let layout = identity::layout().ok_or(unavailable)?;
    let screen = original
        .as_ref()
        .filter(|o| o.layout == layout)
        .map(|o| o.screen)
        .or_else(|| placement::monitor(None).map(identity::bounds))
        .ok_or(unavailable)?;
    if !placement::full_display(screen) || owner.is_null() {
        return Err(unavailable);
    }
    let hidden = Hidden::begin(screen).ok_or(unavailable)?;
    let suggested = original.and_then(|o| {
        let windows = identity::watch(o.crop, null_mut())?;
        o.usable(&layout, &windows).then_some((o.crop, windows))
    });
    let session = Session {
        source,
        id,
        owner,
        layout,
        screen,
        hidden,
    };
    if !picker::open(session, suggested) {
        return Err(unavailable);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_pin_keeps_physical_source_and_rejects_replaced_or_covered_window() {
        let layout = identity::sample_layout();
        let screen = layout[0].screen;
        let source = Window {
            handle: 10,
            pid: 20,
            thread: 30,
            frame: screen,
            overlay: false,
        };
        let crop = Area {
            x: -1777,
            y: 9,
            w: 530,
            h: 260,
        };
        let origin = Origin {
            crop,
            screen,
            layout: layout.clone(),
            source: Some(source),
        };
        let moved = Area {
            x: 232,
            y: 18,
            w: 265,
            h: 130,
        };
        assert_ne!(moved, origin.crop);
        assert!(origin.usable(&layout, &[source]));
        assert!(!origin.usable(&layout[1..], &[source]));
        assert!(!origin.usable(&layout, &[]));
        assert!(
            !Origin {
                source: None,
                ..origin.clone()
            }
            .usable(&layout, &[source])
        );
        for other in [
            Window {
                overlay: true,
                ..source
            },
            Window {
                handle: 11,
                ..source
            },
            Window { pid: 21, ..source },
            Window {
                thread: 31,
                ..source
            },
            Window {
                frame: moved,
                ..source
            },
        ] {
            assert!(!origin.usable(&layout, &[other]));
            assert!(!origin.usable(&layout, &[other, source]));
        }
    }

    #[test]
    fn cap_is_per_frame_and_rejects_out_of_display_rectangles() {
        let a = Area {
            x: -4096,
            y: -30,
            w: 4096,
            h: 4096,
        };
        assert!(allowed(a));
        assert!(!allowed(Area { h: 4097, ..a }));
        assert!(!allowed(Area { h: 0, ..a }));
        assert!(!allowed(Area {
            w: i32::MAX,
            h: i32::MAX,
            ..a
        }));
        assert!(identity::contains(a, a));
        assert!(!identity::contains(a, Area { x: -4095, ..a }));
        assert!(!identity::contains(a, Area { x: i32::MAX, ..a }));
        assert!(!identity::overlaps(a, Area { x: 0, ..a }));
    }
}
