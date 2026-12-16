//! The chord can be registered only once. Owned pins share their stable
//! tray window, so destroying the first pin cannot strand the others.
use super::*;
use std::collections::HashSet;

#[derive(Default)]
struct Group {
    receiver: Option<HWND>,
    members: HashSet<HWND>,
    release_pending: bool,
}

impl Group {
    fn acquire(&mut self, receiver: HWND, pin: HWND, register: impl FnOnce() -> bool) -> bool {
        if let Some(active) = self.receiver {
            if active != receiver || self.release_pending {
                return false;
            }
        } else if register() {
            self.receiver = Some(receiver);
        } else {
            return false;
        }
        self.members.insert(pin);
        true
    }

    fn release(
        &mut self,
        pin: HWND,
        destroying: bool,
        unregister: impl FnOnce(HWND) -> bool,
    ) -> bool {
        if !self.members.remove(&pin) || !self.members.is_empty() {
            return true;
        }
        if let Some(receiver) = self.receiver {
            if unregister(receiver) || (destroying && receiver == pin) {
                self.receiver = None;
                self.release_pending = false;
            } else {
                self.release_pending = true;
                // A destroyed HWND must not be reused as a member. Keep only
                // the host registration for a later cleanup attempt.
                if !destroying {
                    self.members.insert(pin);
                }
                return false;
            }
        }
        true
    }

    fn cleanup(&mut self, unregister: impl FnOnce(HWND) -> bool) {
        if self.members.is_empty()
            && let Some(receiver) = self.receiver
            && unregister(receiver)
        {
            self.receiver = None;
            self.release_pending = false;
        }
    }
}

thread_local! {
    static GROUP: RefCell<Group> = RefCell::default();
}

#[cfg(feature = "session-probe")]
pub(in crate::surface) fn idle() -> bool {
    GROUP.with_borrow(|g| g.receiver.is_none() && g.members.is_empty() && !g.release_pending)
}

fn unregister(receiver: HWND) -> bool {
    #[cfg(feature = "session-probe")]
    if let Some(result) = overlap::simulated(|key| key.unregister(receiver)) {
        return result;
    }
    unsafe {
        SetLastError(ERROR_SUCCESS);
        UnregisterHotKey(receiver, RECOVER as i32) != 0
            || GetLastError() == ERROR_HOTKEY_NOT_REGISTERED
    }
}

pub(super) fn acquire(pin: HWND) -> bool {
    let owner = unsafe { GetWindow(pin, GW_OWNER) };
    // Standalone surface labs run without a tray. Their hotkey stays local.
    let receiver = if owner.is_null() { pin } else { owner };
    GROUP.with_borrow_mut(|group| {
        #[cfg(feature = "session-probe")]
        if let Some(result) = overlap::simulated(|key| {
            key.allows(receiver, pin) && group.acquire(receiver, pin, || key.register())
        }) {
            return result;
        }
        group.cleanup(unregister);
        group.acquire(receiver, pin, || unsafe {
            RegisterHotKey(
                receiver,
                RECOVER as i32,
                MODIFIERS | MOD_NOREPEAT,
                VK_F10.into(),
            ) != 0
        })
    })
}

pub(in crate::surface) fn release(pin: HWND, destroying: bool) -> bool {
    GROUP.with_borrow_mut(|group| group.release(pin, destroying, unregister))
}

pub(crate) fn active(receiver: HWND) -> bool {
    GROUP.with_borrow(|group| group.receiver == Some(receiver))
}

pub(crate) fn through_pins(receiver: HWND) -> Vec<(u64, HWND, i32, i32)> {
    let mut pins = GROUP.with_borrow(|group| {
        if group.receiver != Some(receiver) {
            return Vec::new();
        }
        CANVASES.with_borrow(|all| {
            group
                .members
                .iter()
                .filter_map(|&hwnd| {
                    let c = all.get(&hwnd)?;
                    (c.pinned && c.pass == Mode::Through).then_some((
                        c.editor.pin.id,
                        hwnd,
                        c.selection.w,
                        c.selection.h,
                    ))
                })
                .collect::<Vec<_>>()
        })
    });
    pins.sort_unstable_by_key(|entry| entry.0);
    pins
}

pub(crate) fn recover_one(receiver: HWND, pin: HWND, id: u64) {
    if GROUP.with_borrow(|group| group.receiver == Some(receiver) && group.members.contains(&pin))
        && CANVASES.with_borrow(|all| {
            all.get(&pin)
                .is_some_and(|c| c.pinned && c.pass == Mode::Through && c.editor.pin.id == id)
        })
    {
        session::changed(pin);
        interrupt(pin, WM_HOTKEY);
        change(pin, Request::Recover);
    }
}

pub(crate) fn recover_all(receiver: HWND) {
    let members = GROUP.with_borrow_mut(|group| {
        if group.receiver != Some(receiver) {
            return Vec::new();
        }
        group.cleanup(unregister);
        group.members.iter().copied().collect::<Vec<_>>()
    });
    // Style changes and capture release may synchronously destroy a pin.
    // Don't retain a borrow across them, or act on a stale membership.
    for pin in members {
        if GROUP
            .with_borrow(|group| group.receiver == Some(receiver) && group.members.contains(&pin))
        {
            session::changed(pin);
            interrupt(pin, WM_HOTKEY);
            change(pin, Request::Recover);
        }
    }
}

#[test]
fn pin_group_releases_only_after_last_pin_or_late_cleanup() {
    let [host, first, second, other] = [1usize, 2, 3, 4].map(|id| id as HWND);
    let mut group = Group::default();
    assert!(!group.acquire(host, first, || false));
    assert_eq!(group.receiver, None);
    assert!(group.acquire(host, first, || true));
    assert!(group.acquire(host, second, || panic!("duplicate registration")));
    assert!(!group.acquire(other, second, || panic!("wrong receiver")));
    assert!(group.release(first, true, |_| panic!("early release")));
    assert!(!group.release(second, false, |_| false));
    assert!(group.members.contains(&second));
    assert!(!group.acquire(host, first, || panic!("unconfirmed release")));
    assert_eq!(group.receiver, Some(host));
    assert!(!group.release(second, true, |_| false));
    assert!(group.members.is_empty());
    assert!(!group.acquire(host, first, || panic!("unconfirmed key")));
    group.cleanup(|receiver| receiver == host);
    assert_eq!(group.receiver, None);
    assert!(group.acquire(host, first, || true));
    assert!(group.acquire(host, second, || panic!("second registration")));
    assert!(group.release(first, false, |_| panic!("early release")));
    assert!(group.release(second, false, |receiver| receiver == host));
    assert!(group.release(second, true, |_| panic!("duplicate release")));
    assert_eq!(group.receiver, None);
}
