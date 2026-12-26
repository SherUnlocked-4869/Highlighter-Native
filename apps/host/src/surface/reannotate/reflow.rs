//! Only detached, source-pixel documents can outlive their display. Reflow
//! the viewport in place, so the DIB, layers, history head and undo survive.
use super::*;
use windows_sys::Win32::{System::SystemInformation::GetTickCount64, UI::HiDpi::GetDpiForWindow};

pub(in crate::surface) const APPLY: u32 = WM_APP + 153;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Ready,
    Queued,
    Applying,
    Failed,
}

pub(super) struct State {
    pub(super) epoch: u64,
    display: Area,
    suggested: Option<RECT>,
    phase: Phase,
    reveal: bool,
    cutoff: Option<u64>,
}

impl State {
    pub(super) fn new(display: Area) -> Self {
        Self {
            epoch: 0,
            display,
            suggested: None,
            phase: Phase::Ready,
            reveal: false,
            cutoff: None,
        }
    }

    // Windows gives posted messages priority over keyboard and mouse input.
    // A posted barrier alone cannot exclude an old queued Enter or click.
    fn stale(&self, time: u32, now: u64) -> bool {
        self.phase != Phase::Ready
            || self.cutoff.is_some_and(|at| {
                now.saturating_sub(at) < i32::MAX as u64
                    && (time.wrapping_sub(at as u32) as i32) <= 0
            })
    }
}

pub(in crate::surface) fn blocked(c: &Canvas) -> bool {
    c.editor
        .reedit
        .as_ref()
        .is_some_and(|s| s.layout.phase != Phase::Ready)
}

pub(in crate::surface) fn stale(hwnd: HWND) -> bool {
    CANVASES.with_borrow(|all| {
        all.get(&hwnd)
            .and_then(|c| c.editor.reedit.as_ref())
            .is_some_and(|s| unsafe { s.layout.stale(GetMessageTime() as u32, GetTickCount64()) })
    })
}

fn invalidate(c: &mut Canvas, suggested: Option<RECT>) -> Option<bool> {
    let s = c.editor.reedit.as_mut()?;
    if suggested.is_some() {
        s.layout.suggested = suggested;
    }
    if s.layout.phase == Phase::Queued {
        return Some(false);
    }
    s.layout.epoch = s.layout.epoch.wrapping_add(1);
    s.layout.phase = Phase::Queued;
    if let Some((_, close)) = &mut s.saving {
        *close = false;
    }
    c.editor.cancel();
    c.editor.privacy = None;
    c.editor.composing = false;
    c.editor.sampling = false;
    c.editor.sample = None;
    c.editor.hover_tool = None;
    c.editor.palette = None;
    c.output_panel = None;
    Some(true)
}

// This may run inside WM_WINDOWPOSCHANGING. Do not move/destroy the HWND
// or run a dialog until the system finishes applying that position.
pub(in crate::surface) fn request(hwnd: HWND, suggested: Option<RECT>) -> bool {
    let Some(post) = CANVASES.with_borrow_mut(|all| invalidate(all.get_mut(&hwnd)?, suggested))
    else {
        return false;
    };
    if post {
        session::changed(hwnd);
        convert::detach(hwnd);
        if unsafe { PostMessageW(hwnd, APPLY, 0, 0) } == 0 {
            update(hwnd, |c| {
                if let Some(s) = c.editor.reedit.as_mut() {
                    s.layout.phase = Phase::Failed;
                }
            });
        }
    }
    true
}

pub(in crate::surface) fn constrain(hwnd: HWND) -> bool {
    // If the requested position itself cannot be applied, let ready() report
    // the failure. Reposting from every failed position would spin forever.
    CANVASES.with_borrow(|all| {
        all.get(&hwnd)
            .and_then(|c| c.editor.reedit.as_ref())
            .is_some_and(|s| s.layout.phase == Phase::Applying)
    }) || request(hwnd, None)
}

fn arrange(c: &mut Canvas, work: RECT, dpi: i32) -> Option<Area> {
    let s = c.editor.reedit.as_mut()?;
    let (screen, view, header) = geometry(work, s.layout.display, s.target.is_some(), dpi)?;
    c.screen = screen;
    c.editor.strip_dpi = dpi;
    s.view = view;
    s.header = header;
    s.region = None;
    Some(screen)
}

fn position(hwnd: HWND, suggested: Option<RECT>, epoch: u64) -> Option<()> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        let monitor = match suggested {
            Some(r) => MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST),
            None => MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let dpi = GetDpiForWindow(hwnd).clamp(96, 480) as i32;
        let a = CANVASES.with_borrow_mut(|all| {
            let c = all.get_mut(&hwnd).filter(|c| super::epoch(c) == epoch)?;
            arrange(c, info.rcWork, dpi)
        })?;
        if SetWindowPos(
            hwnd,
            null_mut(),
            a.x,
            a.y,
            a.w,
            a.h,
            SWP_NOACTIVATE | SWP_NOZORDER,
        ) == 0
            || !placement::ready(hwnd, a)
            || !shape(hwnd)
        {
            return None;
        }
    }
    Some(())
}

pub(in crate::surface) fn apply(hwnd: HWND) {
    let Some((desired, generation, reveal)) = CANVASES.with_borrow_mut(|all| {
        let s = all.get_mut(&hwnd)?.editor.reedit.as_mut()?;
        if s.layout.phase != Phase::Queued {
            return None;
        }
        s.layout.phase = Phase::Applying;
        Some((s.layout.suggested.take(), s.layout.epoch, s.layout.reveal))
    }) else {
        return;
    };
    interrupt(hwnd, WM_CANCELMODE);
    let mut ok = position(hwnd, desired, generation).is_some();
    if ok && reveal {
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            ok = IsWindowVisible(hwnd) != 0;
            if ok {
                SetForegroundWindow(hwnd);
            }
        }
    }
    let Some(allow_prompt) = CANVASES.with_borrow_mut(|all| {
        let s = all.get_mut(&hwnd)?.editor.reedit.as_mut()?;
        if s.layout.epoch != generation {
            return None; // A newer DPI notification arrived during SetWindowPos.
        }
        s.layout.reveal = false;
        s.layout.cutoff = Some(unsafe { GetTickCount64() });
        s.layout.phase = if ok { Phase::Ready } else { Phase::Failed };
        Some(!s.prompting && s.saving.is_none())
    }) else {
        return;
    };
    if ok {
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    } else if allow_prompt && (reveal || session::foreground(hwnd)) {
        rescue(hwnd, generation);
    } else {
        crate::tools::surface_notice(pick(
            "编辑内容已保留，请再次使用截图快捷键恢复窗口",
            "Edits kept. Use the capture shortcut again to restore the window.",
            "編輯內容已保留，請再次使用截圖快捷鍵復原視窗",
        ));
    }
}

// Re-entering Capture is a recovery route even if the monitor disappeared
// while this document was suspended and the original HWND is now offscreen.
pub(in crate::surface) fn recover(hwnd: HWND) -> bool {
    CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(blocked)) && reveal(hwnd)
}

pub(in crate::surface) fn reveal(hwnd: HWND) -> bool {
    update(hwnd, |c| {
        if let Some(s) = c.editor.reedit.as_mut() {
            s.layout.reveal = true;
        }
    });
    request(hwnd, None)
}

fn rescue(hwnd: HWND, generation: u64) {
    let answer = unsafe {
        MessageBoxW(
            null_mut(),
            wide(pick(
                "显示区域不足，编辑内容已保留。选择“是”重试，“否”另存 PNG，“取消”稍后用截图快捷键恢复。",
                "The editor could not fit on screen. Yes retries, No saves a PNG, Cancel keeps edits for the next capture shortcut.",
                "顯示區域不足，編輯內容已保留。選擇「是」重試，「否」另存 PNG，「取消」稍後用截圖快捷鍵復原。",
            )).as_ptr(),
            wide(tr("截图")).as_ptr(),
            MB_YESNOCANCEL | MB_ICONWARNING | MB_DEFBUTTON3 | MB_TOPMOST,
        )
    };
    if !CANVASES.with_borrow(|all| {
        all.get(&hwnd)
            .is_some_and(|c| epoch(c) == generation && blocked(c))
    }) {
        return;
    }
    match answer {
        IDYES => {
            reveal(hwnd);
        }
        IDNO => export::rescue(hwnd),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: RECT = RECT {
        left: -1920,
        top: -480,
        right: 0,
        bottom: 560,
    };
    const SMALL: RECT = RECT {
        left: 128,
        top: -60,
        right: 768,
        bottom: 380,
    };

    #[test]
    fn viewport_fits_negative_origins_new_dpi_and_a_smaller_work_area() {
        let source = Area {
            x: -1824,
            y: 0,
            w: 2560,
            h: 1440,
        };
        for pin in [true, false] {
            for (work, dpi) in [(LEFT, 96), (LEFT, 180), (SMALL, 192)] {
                let (screen, view, header) = geometry(work, source, pin, dpi).unwrap();
                assert!(screen.x >= work.left && screen.x + screen.w <= work.right);
                assert!(screen.y >= work.top && screen.y + screen.h <= work.bottom);
                assert!(view.w > 0 && view.h > 0);
                assert!(view.x >= 0 && view.x + view.w <= screen.w);
                assert!(view.y >= 0 && view.y + view.h <= screen.h);
                assert_eq!(header.is_some(), !pin);
                if let Some(a) = header {
                    assert_eq!(a.h, 30 * dpi / 96);
                    assert!(a.y >= 0 && a.y + a.h <= view.y);
                }
            }
        }
        assert!(geometry(RECT::default(), source, false, 120).is_none());
        assert!(geometry(SMALL, source, false, 480).is_none());
    }

    fn sample(target: Option<Target>) -> Canvas {
        let area = Area {
            x: 0,
            y: 0,
            w: 384,
            h: 240,
        };
        let mut c = Canvas::allocate_dib(area, BitmapSource::Fill(255)).unwrap();
        c.selection = area;
        c.editing = true;
        c.editor.reedit = Some(Session {
            target,
            document: None,
            is_copy: false,
            clean: c.editor.content_key(),
            saving: None,
            prompting: false,
            layout: State::new(area),
            view: area,
            header: None,
            region: None,
        });
        c
    }

    #[test]
    fn reflow_keeps_original_pixels_marks_and_undo_but_invalidates_commands() {
        let target = Target {
            hwnd: 12usize as HWND,
            id: 3,
        };
        for pin in [None, Some(target)] {
            let mut c = sample(pin);
            let (bmp, crop, clean) = (c.bmp, c.selection, c.editor.content_key());
            assert_eq!(arrange(&mut c, LEFT, 144).unwrap(), c.screen);
            c.editor.tool = Tool::Arrow;
            c.editor.begin((14, 23));
            assert!(c.editor.extend((129, 78), true));
            let marked = c.editor.content_key();
            assert_ne!(clean, marked);
            let original = Snapshot::finished(&c).unwrap();
            let before = epoch(&c);
            c.editor.pressed = Some(Action::Copy);
            c.editor.copy_start = None;
            assert_eq!(invalidate(&mut c, None), Some(true));
            assert_eq!(invalidate(&mut c, None), Some(false));
            assert!(blocked(&c));
            assert_ne!(before, epoch(&c));
            assert!(!c.editor.busy() && c.editor.copy_start.is_none());
            assert!(arrange(&mut c, RECT::default(), 192).is_none());
            assert_eq!(arrange(&mut c, SMALL, 192).unwrap(), c.screen);
            let view = c.image_view();
            assert_eq!(c.source_point((view.x, view.y)), (0, 0));
            assert_eq!(
                c.source_point((view.x + view.w, view.y + view.h)),
                (crop.w, crop.h)
            );
            assert_eq!((c.bmp, c.selection), (bmp, crop));
            assert_eq!(original.frame(), Snapshot::finished(&c).unwrap().frame());
            assert_eq!(pending(&c, marked), (true, false));
            assert!(drafts::Output::submit(&mut c).is_none());
            c.editor.revise(false, &mut c.caption);
            assert_eq!(c.editor.content_key(), clean);
            c.editor.revise(true, &mut c.caption);
            assert_eq!(c.editor.content_key(), marked);
            track_save(&mut c, true);
            c.editor.reedit.as_mut().unwrap().layout.phase = Phase::Ready;
            invalidate(&mut c, None);
            assert_eq!(
                c.editor.reedit.as_ref().unwrap().saving,
                Some((marked, false))
            );
        }
    }

    #[test]
    fn a_missing_or_recycled_pin_cannot_be_overwritten() {
        let target = Target {
            hwnd: 72usize as HWND,
            id: 33,
        };
        assert!(!target.current());
        let mut c = sample(None);
        c.pinned = true;
        c.editor.reedit = None;
        c.editor.pin.id = target.id;
        CANVASES.with_borrow_mut(|all| all.insert(target.hwnd, c));
        assert!(target.current());
        update(target.hwnd, |c| c.editor.pin.id += 1);
        assert!(!target.current());
        CANVASES.with_borrow_mut(|all| all.remove(&target.hwnd));
        assert!(!target.current());
    }

    #[test]
    fn queued_input_on_both_sides_of_the_tick_wrap_is_discarded() {
        let mut state = State::new(Area::default());
        state.cutoff = Some(1 + u32::MAX as u64);
        assert!(state.stale(u32::MAX, u32::MAX as u64 + 20));
        assert!(state.stale(0, u32::MAX as u64 + 20));
        assert!(!state.stale(8, u32::MAX as u64 + 20));
        state.phase = Phase::Failed;
        assert!(state.stale(8, u32::MAX as u64 + 20));
    }
}
