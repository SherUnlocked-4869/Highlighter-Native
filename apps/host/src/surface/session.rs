//! One explicitly submitted image at a time. The UI thread owns all window
//! state; only the detached selection bitmap moves to the panel transport.
use super::*;

pub(super) const RETAINED: &str = "已收录到剪贴板面板，当前窗口保留";

#[cfg(feature = "session-probe")]
pub(super) fn begin_probe(hwnd: HWND) -> Result<usize, &'static str> {
    if !overlap::synthetic_source(hwnd) {
        return Err("invalid probe source");
    }
    let area = CANVASES
        .with_borrow(|all| all.get(&hwnd).map(|c| c.selection))
        .ok_or("missing probe pin")?;
    SESSION.with_borrow_mut(|s| s.begin(hwnd, area))
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Waiting {
        window: HWND,
        token: usize,
        edited: bool,
    },
    Suspended(HWND),
}

#[derive(Default)]
struct Session {
    serial: usize,
    phase: Phase,
}

impl Session {
    fn begin(&mut self, window: HWND, a: Area) -> Result<usize, &'static str> {
        match self.phase {
            Phase::Waiting { .. } => return Err("已有选区正在收录"),
            Phase::Suspended(_) => return Err("请先从托盘恢复上次收录的窗口"),
            Phase::Idle => {}
        }
        if a.w <= 0 || a.h <= 0 || i64::from(a.w) * i64::from(a.h) > 9_000_000 {
            return Err("收录识字限 900 万像素，请缩小选区");
        }
        let token = self.serial.checked_add(1).ok_or("收录次数已达上限")?;
        self.serial = token;
        self.phase = Phase::Waiting {
            window,
            token,
            edited: false,
        };
        Ok(token)
    }

    fn changed(&mut self, hwnd: HWND) {
        if let Phase::Waiting { window, edited, .. } = &mut self.phase
            && *window == hwnd
        {
            *edited = true;
        }
    }

    fn finish(&mut self, hwnd: HWND, id: usize) -> Option<bool> {
        let Phase::Waiting {
            window,
            token,
            edited,
        } = self.phase
        else {
            return None;
        };
        if hwnd != window || id != token {
            return None;
        }
        self.phase = Phase::Idle;
        Some(!edited)
    }

    fn detach(&mut self, hwnd: HWND) {
        if let Phase::Waiting { window, .. } | Phase::Suspended(window) = self.phase
            && window == hwnd
        {
            self.phase = Phase::Idle;
        }
    }
}

thread_local! {
    static SESSION: RefCell<Session> = RefCell::new(Session::default());
}

pub(super) fn changed(hwnd: HWND) {
    SESSION.with_borrow_mut(|s| s.changed(hwnd));
}

pub(super) fn detach(hwnd: HWND) {
    SESSION.with_borrow_mut(|s| s.detach(hwnd));
}

pub(super) fn waiting() -> bool {
    SESSION.with_borrow(|s| matches!(s.phase, Phase::Waiting { .. }))
}

pub(super) fn hidden(hwnd: HWND) -> bool {
    SESSION.with_borrow(|s| matches!(s.phase, Phase::Suspended(window) if window == hwnd))
}

pub(super) fn foreground(hwnd: HWND) -> bool {
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        style != 0
            && style & (WS_EX_NOACTIVATE | WS_EX_TRANSPARENT) == 0
            && IsWindowVisible(hwnd) != 0
            && GetForegroundWindow() == hwnd
    }
}

fn feedback(hwnd: HWND, text: &'static str) {
    update(hwnd, |c| c.editor.status = Some(text));
    unsafe {
        SetTimer(hwnd, FEEDBACK, 3200, None);
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn start(hwnd: HWND) {
    if !foreground(hwnd) {
        return;
    }
    let Some(area) = CANVASES.with_borrow(|all| all.get(&hwnd).map(|c| c.selection)) else {
        return;
    };
    let token = match SESSION.with_borrow_mut(|s| s.begin(hwnd, area)) {
        Err(reason) => return feedback(hwnd, reason),
        Ok(token) => token,
    };
    let image = CANVASES.with_borrow(|all| all.get(&hwnd).and_then(Snapshot::render));
    let queued = match image {
        None => Err("无法生成选区图片，未收录"),
        Some(_) if !foreground(hwnd) => Err("前台已切换，未收录"),
        Some(image) => crate::tools::recognize(hwnd, token, image),
    };
    if let Err(reason) = queued {
        complete(hwnd, token, Err(reason));
    } else {
        feedback(hwnd, "正在收录识字，成功后可从托盘恢复此窗口");
    }
}

// Returning true permits the host to bring the panel forward. Never steal
// focus after the user has started another edit or closed the source window.
pub(super) fn complete(hwnd: HWND, token: usize, result: Result<(), &'static str>) -> bool {
    let Some(unchanged) = SESSION.with_borrow_mut(|s| s.finish(hwnd, token)) else {
        return false;
    };
    let Some(ready) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        Some(c.editing && !c.editor.busy() && !c.editor.composing && c.pass.interactive())
    }) else {
        return false;
    };
    if let Err(reason) = result {
        feedback(hwnd, reason);
        return false;
    }
    if !unchanged || !ready || !foreground(hwnd) {
        feedback(hwnd, RETAINED);
        return false;
    }
    // Preserve the original DIB, edit history and pin placement, not a
    // flattened replacement. ShowWindow can synchronously dispatch messages.
    SESSION.with_borrow_mut(|s| s.phase = Phase::Suspended(hwnd));
    update(hwnd, |c| c.editor.status = None);
    unsafe {
        KillTimer(hwnd, FEEDBACK);
        ShowWindow(hwnd, SW_HIDE);
        if suspended() != Some(hwnd) {
            return false;
        }
        if IsWindowVisible(hwnd) == 0 {
            return true;
        }
    }
    detach(hwnd);
    feedback(hwnd, "已收录，无法隐藏当前窗口");
    false
}

pub(super) fn suspended() -> Option<HWND> {
    let hwnd = SESSION.with_borrow(|s| match s.phase {
        Phase::Suspended(hwnd) => Some(hwnd),
        _ => None,
    })?;
    // Placement can discard a stale surface before its posted close arrives.
    if placement::current(hwnd).is_none() {
        detach(hwnd);
        return None;
    }
    Some(hwnd)
}

pub(super) fn resume() -> bool {
    let Some(hwnd) = suspended() else {
        return false;
    };
    let Some((area, pinned)) = placement::current(hwnd) else {
        return false;
    };
    if secondary().is_none() {
        return true;
    }
    detach(hwnd);
    unsafe {
        if !pinned && !placement::ready(hwnd, area) {
            // Match the editor's existing invalidation rule after a display change.
            DestroyWindow(hwnd);
            return true;
        }
        ShowWindow(hwnd, SW_SHOW);
        if placement::current(hwnd).is_some() && IsWindowVisible(hwnd) == 0 {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
        if placement::current(hwnd).is_some() {
            if IsWindowVisible(hwnd) != 0 {
                SetForegroundWindow(hwnd);
                InvalidateRect(hwnd, null_mut(), 0);
            } else {
                // A hidden editor must never permanently block the screenshot entry.
                DestroyWindow(hwnd);
            }
        }
    }
    true
}

#[test]
fn session_pipe_capture_acknowledgment() {
    let mut owner = 0_u8;
    let mut other = 0_u8;
    let hwnd = (&raw mut owner).cast();
    let different = (&raw mut other).cast();
    let mut s = Session::default();
    let a = Area {
        x: 0,
        y: 0,
        w: 3000,
        h: 3000,
    };
    assert!(s.begin(hwnd, Area { w: 3001, ..a }).is_err());
    let old = s.begin(hwnd, a).unwrap();
    assert!(s.begin(different, a).is_err());
    assert_eq!(s.finish(different, old), None);
    s.detach(hwnd);
    let next = s.begin(hwnd, a).unwrap();
    assert_ne!(old, next);
    assert_eq!(s.finish(hwnd, old), None);
    s.changed(hwnd);
    assert_eq!(s.finish(hwnd, next), Some(false));
    assert_eq!(s.finish(hwnd, next), None);
    let current = s.begin(hwnd, a).unwrap();
    s.changed(different);
    assert_eq!(s.finish(hwnd, current), Some(true));
    s.phase = Phase::Suspended(hwnd);
    assert!(s.begin(different, a).is_err());
    s.detach(hwnd);
    assert!(s.begin(different, a).is_ok());
}
