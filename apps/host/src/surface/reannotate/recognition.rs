//! Recognition omits annotations other than privacy masks. Keep an undelivered
//! editor separate from its result, including the hidden original of a pin.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(in crate::surface) struct Origin {
    hwnd: HWND,
    bitmap: HBITMAP,
    epoch: u64,
    version: drafts::Version,
    view: Area,
    keep: bool,
    capture: Option<gallery::Source>,
    skip: bool,
}

impl Origin {
    fn for_editor(hwnd: HWND, c: &Canvas) -> Option<Self> {
        if c.pinned || !c.editing {
            return None;
        }
        let version = drafts::Version::of(c);
        let keep = version.pending(c).0;
        // A clean, ordinary capture can still use its fast in-place path.
        let capture = if c.editor.reedit.is_some() {
            None
        } else if !keep {
            return None;
        } else if c.editor.whiteboard {
            Some(gallery::Source::Canvas)
        } else {
            Some(gallery::Source::Region)
        };
        let v = c.image_view();
        Some(Self {
            hwnd,
            bitmap: c.bmp,
            epoch: epoch(c),
            version,
            view: Area {
                x: c.screen.x + v.x,
                y: c.screen.y + v.y,
                ..v
            },
            keep,
            capture,
            skip: c.editor.skip_history,
        })
    }

    fn matches(self, c: &Canvas) -> bool {
        c.bmp == self.bitmap
            && !c.editor.busy()
            && !c.editor.composing
            && !saving(c)
            && !reflow::blocked(c)
            && Self::for_editor(self.hwnd, c) == Some(self)
    }

    fn current(self) -> bool {
        CANVASES.with_borrow(|all| all.get(&self.hwnd).is_some_and(|c| self.matches(c)))
            && !session::hidden(self.hwnd)
            && unsafe { IsWindowVisible(self.hwnd) != 0 }
    }

    fn result(self, c: &Canvas) -> Option<Canvas> {
        let mut pin = Snapshot::recognition(c)?.into_pin(c)?;
        pin.screen = self.view;
        pin.editor.skip_history = self.skip;
        Some(pin)
    }

    fn notice(self, message: &'static str) {
        if self.current() {
            ocr::notice(self.hwnd, message);
        }
        crate::tools::surface_notice(message);
    }

    fn temporary(self, c: &Canvas, id: u64) -> bool {
        c.pinned
            && c.pass.interactive()
            && c.editor.pin.id == id
            && c.screen == self.view
            && !c.editor.busy()
            && !c.editor.recognition.occupies_pin()
            && !c.editor.recognition.ready()
            && !c.editor.pin.batch_hidden
    }

    // An OCR error is permission to dismiss only the untouched temporary
    // result. A moved, hidden, re-edited or background pin stays with its user.
    pub(in crate::surface) fn failed(self, pin: HWND, id: u64, reason: &'static str) -> bool {
        let unchanged = || {
            CANVASES.with_borrow(|all| all.get(&pin).is_some_and(|c| self.temporary(c, id)))
                && !session::hidden(pin)
                && !session::waiting()
                && !export::needs_feedback(pin)
        };
        if !self.keep || !session::foreground(pin) || !unchanged() || !self.current() {
            return false;
        }
        unsafe {
            SetForegroundWindow(self.hwnd);
            if !session::foreground(self.hwnd) || !self.current() || !unchanged() {
                return false;
            }
            if DestroyWindow(pin) == 0 {
                return false;
            }
        }
        self.notice(reason);
        true
    }
}

pub(in crate::surface) fn recognize(hwnd: HWND, action: Action, private_copy: bool) -> bool {
    let Some(origin) = CANVASES.with_borrow(|all| Origin::for_editor(hwnd, all.get(&hwnd)?)) else {
        return false;
    };
    if !session::foreground(hwnd) {
        return true;
    }
    if origin.keep {
        if let Err(reason) = ocr::prepare_detached(action == Action::Translate) {
            origin.notice(reason);
            return true;
        }
        if !origin.current() || !session::foreground(hwnd) {
            return true;
        }
    }
    session::changed(hwnd);
    let prior = (action == Action::Ocr && origin.capture.is_some())
        .then(|| unsafe { (GetClipboardSequenceNumber(), GetClipboardOwner()) });
    let result = CANVASES.with_borrow(|all| origin.result(all.get(&hwnd)?));
    let Some(result) = result else {
        origin.notice("无法生成识字图片");
        return true;
    };
    let window = unsafe { show(GetWindow(hwnd, GW_OWNER), false, result) };
    if !window.is_null() {
        pin::change(window, pin::Request::Place(origin.view));
    }
    let Some(id) = pin::interactive_id(window) else {
        origin.notice("无法生成识字图片");
        return true;
    };
    // Creation and activation both dispatch messages. Never redirect a stale
    // action after a layout change or a switch to another foreground window.
    unsafe {
        if !origin.current() || !session::foreground(hwnd) || IsWindowVisible(window) == 0 {
            DestroyWindow(window);
            return true;
        }
        if !origin.keep {
            DestroyWindow(hwnd);
        }
        SetForegroundWindow(window);
        if pin::interactive_id(window) != Some(id) {
            return true;
        }
        if origin.keep && (!session::foreground(window) || !origin.current()) {
            DestroyWindow(window);
            origin.notice("无法生成识字图片");
            return true;
        }
    }
    // A re-edit never creates a new history entry or auto-copies OCR text.
    // A regular capture keeps the same archive and post-OCR preferences.
    let first = origin
        .capture
        .filter(|_| !origin.skip)
        .and_then(|source| archive_pin(window, action, source, None));
    if let Some(prior) = prior {
        ocr::run_capture(window, prior, private_copy, first);
    } else if action == Action::Todo && origin.capture.is_some() {
        ocr::capture_todo(window);
    } else {
        ocr::run(window, action);
    }
    if origin.keep {
        ocr::track_editor(window, id, origin);
    }
    true
}

#[cfg(test)]
mod tests;
