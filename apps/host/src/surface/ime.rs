//! Client-pixel placement hints only. Windows still handles composition.
use super::{CANVASES, GetFocus, HWND, POINT, RECT, session};
use std::cell::Cell;
use windows_sys::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, ImmGetContext, ImmReleaseContext,
    ImmSetCandidateWindow, ImmSetCompositionWindow,
};

thread_local! {
    static POSITIONING: Cell<bool> = const { Cell::new(false) };
}

fn active(hwnd: HWND) -> bool {
    if unsafe { GetFocus() } != hwnd || !session::foreground(hwnd) {
        return false;
    }
    CANVASES.with(|all| {
        all.try_borrow().is_ok_and(|all| {
            all.get(&hwnd).is_some_and(|c| {
                c.editing && !c.pinned && c.pass.interactive() && c.editor.composing
            })
        })
    })
}

pub(super) fn position(hwnd: HWND, caret: RECT) {
    if POSITIONING.get() || caret.right <= caret.left || caret.bottom <= caret.top || !active(hwnd)
    {
        return;
    }
    // IMM may synchronously send new window messages, including focus changes.
    // Hold no canvas borrow across calls and recheck before each request.
    POSITIONING.set(true);
    unsafe {
        let context = ImmGetContext(hwnd);
        if !context.is_null() {
            let point = POINT {
                x: caret.left,
                y: caret.top,
            };
            if active(hwnd) {
                ImmSetCompositionWindow(
                    context,
                    &COMPOSITIONFORM {
                        dwStyle: CFS_POINT,
                        ptCurrentPos: point,
                        rcArea: RECT::default(),
                    },
                );
            }
            if active(hwnd) {
                ImmSetCandidateWindow(
                    context,
                    &CANDIDATEFORM {
                        dwIndex: 0,
                        dwStyle: CFS_EXCLUDE,
                        ptCurrentPos: POINT {
                            y: caret.bottom,
                            ..point
                        },
                        rcArea: caret,
                    },
                );
            }
            ImmReleaseContext(hwnd, context);
        }
    }
    POSITIONING.set(false);
}
