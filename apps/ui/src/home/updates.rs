//! Coalesce host change hints for an existing view. Neither the message
//! nor its arguments can authorize an action or supply application data.
use super::*;
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::atomic::{AtomicUsize, Ordering},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::WM_NCDESTROY,
    },
};

thread_local! {
    static LISTENERS: RefCell<HashMap<usize, async_channel::Sender<()>>> = RefCell::default();
}

unsafe extern "system" fn on_change(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    watched: usize,
) -> LRESULT {
    if msg as usize == watched {
        LISTENERS.with_borrow(|all| {
            if let Some(tx) = all.get(&id) {
                let _ = tx.try_send(());
            }
        });
        return 0;
    }
    if msg == WM_NCDESTROY {
        detach(hwnd, id);
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

fn detach(hwnd: HWND, id: usize) {
    if LISTENERS.with_borrow_mut(|all| all.remove(&id)).is_some() {
        unsafe {
            RemoveWindowSubclass(hwnd, Some(on_change), id);
        }
    }
}

pub(super) fn listen<T: 'static>(
    window: &Window,
    message: u32,
    cx: &mut Context<T>,
    mut refresh: impl FnMut(&mut T, &mut Context<T>) + 'static,
) {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let Some(hwnd) = handle(window) else { return };
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    if unsafe { SetWindowSubclass(hwnd, Some(on_change), id, message as usize) } == 0 {
        return;
    }
    let (tx, rx) = async_channel::bounded(1);
    LISTENERS.with_borrow_mut(|all| all.insert(id, tx));
    cx.on_release(move |_, _| detach(hwnd, id)).detach();
    cx.spawn(async move |this, cx| {
        while rx.recv().await.is_ok() {
            if this.update(cx, |this, cx| refresh(this, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
}
