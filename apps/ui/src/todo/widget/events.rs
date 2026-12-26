//! Defer work out of the native dispatcher. The hook observes a single
//! widget window and never inspects other processes or polls the cursor.
use std::cell::{Cell, RefCell};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Controls::WM_MOUSELEAVE,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const ID: usize = 0x544f444f;

#[derive(Default)]
pub(super) struct Signals {
    pub idle: bool,
    pub reveal: bool,
    pub recover: bool,
}

struct Bridge {
    hwnd: HWND,
    folded: bool,
    enabled: bool,
    pending: Signals,
    tx: async_channel::Sender<()>,
}

// A desktop widget owns its standalone GPUI process.
thread_local! {
    static BRIDGE:RefCell<Option<Bridge>>=const{RefCell::new(None)};
    static MASKING: Cell<bool> = const { Cell::new(false) };
}

// SetWindowRgn can synchronously deliver window-position notifications.
// Our own clipping must not be mistaken for the user moving the widget.
pub(super) fn masking<T>(apply: impl FnOnce() -> T) -> T {
    let prior = MASKING.replace(true);
    let result = apply();
    MASKING.set(prior);
    result
}

pub(super) fn state(enabled: bool, folded: bool) {
    BRIDGE.with_borrow_mut(|b| {
        if let Some(b) = b {
            b.enabled = enabled;
            b.folded = folded;
        }
    });
}

pub(super) fn install(hwnd: HWND) -> Option<async_channel::Receiver<()>> {
    if unsafe { SetWindowSubclass(hwnd, Some(events), ID, 0) } == 0 {
        return None;
    }
    let (tx, rx) = async_channel::bounded(1);
    BRIDGE.with_borrow_mut(|v| {
        *v = Some(Bridge {
            hwnd,
            folded: false,
            enabled: false,
            pending: Signals::default(),
            tx,
        })
    });
    Some(rx)
}

pub(super) fn take() -> Signals {
    BRIDGE.with_borrow_mut(|v| {
        v.as_mut()
            .map(|b| std::mem::take(&mut b.pending))
            .unwrap_or_default()
    })
}

unsafe extern "system" fn events(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        BRIDGE.with_borrow_mut(|b| *b = None);
        unsafe {
            RemoveWindowSubclass(hwnd, Some(events), ID);
        }
    }
    let handled = BRIDGE.with_borrow_mut(|v| {
        let b = v.as_mut().filter(|v| v.hwnd == hwnd && v.enabled)?;
        match msg {
            WM_MOVE | WM_SIZE if MASKING.get() => return None,
            WM_NCHITTEST if b.folded => return Some(HTCLIENT as isize),
            WM_LBUTTONDOWN | WM_NCLBUTTONDOWN if b.folded => {
                b.pending.reveal = true;
                let _ = b.tx.try_send(());
                return Some(0);
            }
            WM_MOUSEMOVE | WM_NCMOUSEMOVE | WM_SETFOCUS | WM_ENTERSIZEMOVE | WM_MOVE | WM_SIZE
                if b.folded =>
            {
                b.pending.reveal = true
            }
            WM_MOUSELEAVE | WM_NCMOUSELEAVE | WM_KILLFOCUS | WM_EXITSIZEMOVE if !b.folded => {
                b.pending.idle = true
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => b.pending.recover = true,
            _ => return None,
        }
        let _ = b.tx.try_send(());
        None
    });
    handled.unwrap_or_else(|| unsafe { DefSubclassProc(hwnd, msg, wp, lp) })
}
