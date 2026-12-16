//! Keep the recovery shortcut until the window accepts pointer input again.
use super::*;
pub(super) mod recovery;

pub(crate) const RECOVER: usize = 4;
const MODIFIERS: u32 = MOD_CONTROL | MOD_SHIFT;
pub(super) const RECOVER_KEYS: isize = ((VK_F10 as isize) << 16) | MODIFIERS as isize;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Gesture {
    Move,
    Pass,
}

pub(super) fn focused(hwnd: HWND) -> bool {
    session::foreground(hwnd) && unsafe { GetFocus() == hwnd }
}

fn accepts(c: &Canvas, p: Pt) -> bool {
    c.pinned
        && c.pass.interactive()
        && !c.editor.composing
        && (0..c.screen.w).contains(&p.0)
        && (0..c.screen.h).contains(&p.1)
}

pub(super) fn begin(hwnd: HWND, p: Pt, gesture: Gesture) -> bool {
    if !focused(hwnd) || !unsafe { GetCapture() }.is_null() {
        return false;
    }
    CANVASES.with_borrow_mut(|all| {
        let Some(c) = all.get_mut(&hwnd) else {
            return false;
        };
        if !accepts(c, p) || c.editor.busy() {
            return false;
        }
        c.editor.pin_gesture = Some(gesture);
        true
    })
}

pub(super) fn release_pass(hwnd: HWND, p: Pt) -> bool {
    focused(hwnd)
        && unsafe { GetCapture() == hwnd }
        && CANVASES.with_borrow(|all| {
            all.get(&hwnd)
                .is_some_and(|c| c.editor.pin_gesture == Some(Gesture::Pass) && accepts(c, p))
        })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Mode {
    #[default]
    Interactive,
    Changing,
    Through,
    // Pointer input works, but unregistering the hotkey failed. Retry on
    // the next request or destruction, never assume the key is ours to use.
    ReleasePending,
}
impl Mode {
    pub fn interactive(self) -> bool {
        matches!(self, Self::Interactive | Self::ReleasePending)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Request {
    Place(Area),
    Enable,
    Recover,
}
pub(super) fn request(msg: u32, wp: usize, lp: isize) -> Option<Request> {
    match msg {
        WM_RBUTTONUP => Some(Request::Enable),
        WM_HOTKEY if wp == RECOVER && (lp & !(MOD_NOREPEAT as isize)) == RECOVER_KEYS => {
            Some(Request::Recover)
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Position(Area),
    Register,
    Transparent,
    Alpha,
    Opaque,
    Unregister,
}

// None means the cropped bitmap cannot safely be shown at the requested
// position. On a failed style rollback the recovery key remains registered.
fn transition(mode: Mode, request: Request, mut apply: impl FnMut(Step) -> bool) -> Option<Mode> {
    use Step::*;
    if let Request::Place(area) = request {
        return apply(Position(area)).then_some(Mode::Interactive);
    }
    if mode == Mode::ReleasePending {
        if !apply(Unregister) {
            return Some(mode);
        }
        if request == Request::Recover {
            return Some(Mode::Interactive);
        }
    }
    if request == Request::Enable {
        if mode == Mode::Through {
            return Some(mode);
        }
        if !apply(Register) {
            return Some(Mode::Interactive);
        }
        if apply(Transparent) && apply(Alpha) {
            return Some(Mode::Through);
        }
    } else if mode != Mode::Through {
        return Some(mode);
    }
    if !apply(Opaque) {
        Some(Mode::Through)
    } else if !apply(Unregister) {
        Some(Mode::ReleasePending)
    } else {
        Some(Mode::Interactive)
    }
}

fn style(hwnd: HWND, transparent: bool) -> bool {
    const MASK: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT;
    let read = || unsafe {
        SetLastError(ERROR_SUCCESS);
        let flags = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        (flags != 0 || GetLastError() == ERROR_SUCCESS).then_some(flags)
    };
    let Some(flags) = read() else { return false };
    let target = if transparent {
        flags | MASK
    } else {
        flags & !MASK
    };
    if target == flags {
        return true;
    }
    unsafe {
        SetLastError(ERROR_SUCCESS);
        if SetWindowLongW(hwnd, GWL_EXSTYLE, target as i32) == 0 && GetLastError() != ERROR_SUCCESS
        {
            return false;
        }
    }
    read().is_some_and(|actual| actual & MASK == target & MASK)
}

pub(super) fn change(hwnd: HWND, request: Request) {
    let before = CANVASES.with_borrow_mut(|all| {
        let pin = all.get_mut(&hwnd)?;
        (pin.pinned && pin.pass != Mode::Changing)
            .then(|| std::mem::replace(&mut pin.pass, Mode::Changing))
    });
    let Some(before) = before else { return };
    // Position/style setters can synchronously send more window messages.
    // Do not hold the canvas borrow across any call into User32.
    let mut conflict = false;
    let result = transition(before, request, |step| unsafe {
        match step {
            Step::Position(a) => {
                SetWindowPos(hwnd, HWND_TOPMOST, a.x, a.y, a.w, a.h, SWP_NOACTIVATE) != 0
                    && placement::ready(hwnd, a)
            }
            Step::Register => {
                conflict = !recovery::acquire(hwnd);
                !conflict
            }
            Step::Transparent => style(hwnd, true),
            Step::Alpha => SetLayeredWindowAttributes(hwnd, 0, 205, LWA_ALPHA) != 0,
            Step::Opaque => style(hwnd, false),
            Step::Unregister => recovery::release(hwnd, false),
        }
    });
    unsafe {
        if let Some(mode) = result {
            update(hwnd, |c| c.pass = mode);
            let message = match (request, mode) {
                (Request::Enable, Mode::Interactive) if conflict => Some("恢复键不可用，未穿透"),
                (Request::Enable, Mode::Interactive) => Some("未能开启穿透"),
                (Request::Recover, Mode::Through) => Some("未能恢复，请从托盘重试"),
                (_, Mode::ReleasePending) => Some("可交互，恢复键尚未释放"),
                _ => None,
            };
            if let Some(message) = message {
                update(hwnd, |c| c.editor.status = Some(message));
                SetTimer(hwnd, FEEDBACK, 2800, None);
            }
            InvalidateRect(hwnd, null_mut(), 0);
        } else if CANVASES.with_borrow(|all| all.contains_key(&hwnd)) && DestroyWindow(hwnd) == 0 {
            // Full-screen pixels have already been released. Never leave a
            // full-screen input target backed by just the small cropped DIB.
            CANVASES.with_borrow_mut(|all| all.remove(&hwnd));
            ShowWindow(hwnd, SW_HIDE);
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}

#[test]
fn pin_pass_failures() {
    use Mode::*;
    use Request::*;
    use Step::*;
    let run = |mode, request, failures: &[Step], expected: &[Step]| {
        let mut steps = vec![];
        let result = transition(mode, request, |step| {
            steps.push(step);
            !failures.contains(&step)
        });
        assert_eq!(steps, expected);
        result
    };
    assert_eq!(request(WM_RBUTTONUP, 0, 0), Some(Enable));
    assert_eq!(request(WM_HOTKEY, RECOVER, RECOVER_KEYS), Some(Recover));
    assert_eq!(request(WM_HOTKEY, RECOVER + 1, RECOVER_KEYS), None);
    assert_eq!(
        request(WM_HOTKEY, RECOVER, RECOVER_KEYS ^ MOD_SHIFT as isize),
        None
    );
    assert_eq!(request(WM_HOTKEY, RECOVER, RECOVER_KEYS ^ (1 << 16)), None);

    let area = Area {
        x: -40,
        y: 30,
        w: 90,
        h: 24,
    };
    let pos = [Position(area)];
    assert_eq!(run(Interactive, Place(area), &pos, &pos), None);
    assert_eq!(run(Interactive, Place(area), &[], &pos), Some(Interactive));
    assert_eq!(
        run(Interactive, Enable, &[Register], &[Register]),
        Some(Interactive)
    );
    assert_eq!(
        run(
            Interactive,
            Enable,
            &[Transparent],
            &[Register, Transparent, Opaque, Unregister]
        ),
        Some(Interactive)
    );
    let rollback = [Register, Transparent, Alpha, Opaque, Unregister];
    assert_eq!(
        run(Interactive, Enable, &[Alpha], &rollback),
        Some(Interactive)
    );
    assert_eq!(
        run(Interactive, Enable, &[Alpha, Opaque], &rollback[..4]),
        Some(Through)
    );
    assert_eq!(run(Interactive, Enable, &[], &rollback[..3]), Some(Through));
    assert_eq!(run(Through, Enable, &[], &[]), Some(Through));
    assert_eq!(run(Through, Recover, &[Opaque], &[Opaque]), Some(Through));
    assert_eq!(
        run(Through, Recover, &[Unregister], &[Opaque, Unregister]),
        Some(ReleasePending)
    );
    assert_eq!(
        run(ReleasePending, Recover, &[], &[Unregister]),
        Some(Interactive)
    );
    assert_eq!(
        run(Through, Recover, &[], &[Opaque, Unregister]),
        Some(Interactive)
    );
    assert_eq!(run(Interactive, Recover, &[], &[]), Some(Interactive));
    assert!(Interactive.interactive() && ReleasePending.interactive());
    assert!(!Through.interactive() && !Changing.interactive());
}
