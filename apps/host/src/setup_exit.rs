//! Independent Setup only requests a normal exit. It cannot supply a path,
//! start an installer, or authorize a data change over a window message.
use super::*;
use std::os::windows::io::OwnedHandle;

// Wire values shared with tools/setup/HostExit.nsh. Zero is reserved for
// old hosts that pass this message to DefWindowProcW.
pub(super) const REQUEST: u32 = WM_APP + 142;
const ACCEPTED: isize = 1;
pub(super) const RECORDING: isize = 2;
const DATA_BUSY: isize = 3;
const UNAVAILABLE: isize = 4;

pub(super) fn exiting() -> bool {
    STATE.with(|state| state.try_borrow().is_ok_and(|s| s.setup_guard.is_some()))
}

// Both the signed in-app updater and standalone Setup need a quiet host.
pub(super) fn reserve(host: &Host) -> Result<OwnedHandle, isize> {
    if recording::status().active() || recording::recovery_status() == recording::RECOVERY_BUSY {
        return Err(RECORDING);
    }
    if host.change.is_some()
        || host.installer.is_some()
        || host.setup_guard.is_some()
        || settings::data::pending()
    {
        return Err(DATA_BUSY);
    }
    settings::data::try_operation().map_err(|_| DATA_BUSY)
}

pub(super) fn request(pid: usize, version: isize) -> isize {
    if pid != std::process::id() as usize || version != 1 {
        return UNAVAILABLE;
    }
    STATE.with(|state| {
        // SendMessage can re-enter the window procedure during another command.
        let Ok(mut host) = state.try_borrow_mut() else {
            return UNAVAILABLE;
        };
        if host.tools.is_none() || host.embedded.is_some() {
            return UNAVAILABLE;
        }
        if host.setup_guard.is_some() && host.installer.is_none() {
            return ACCEPTED;
        }
        // Retain through normal shutdown, including closing the home child.
        host.setup_guard = match reserve(&host) {
            Ok(guard) => Some(guard),
            Err(reason) => return reason,
        };
        unsafe { PostQuitMessage(0) };
        ACCEPTED
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_exit_fails_closed_on_stale_or_nested_requests() {
        let pid = std::process::id() as usize;
        assert_eq!(request(pid + 1, 1), UNAVAILABLE);
        assert_eq!(request(pid, 2), UNAVAILABLE);
        assert_eq!(request(pid, 1), UNAVAILABLE);
        STATE.with_borrow_mut(|_| assert_eq!(request(pid, 1), UNAVAILABLE));
        assert!(!exiting());
    }

    #[test]
    fn setup_cannot_interrupt_a_pending_restart() {
        let pid = std::process::id() as usize;
        STATE.with_borrow_mut(|s| {
            s.tools = Some(tools::Tools::default());
            s.change = Some(settings::data::Change::Reset);
        });
        assert_eq!(request(pid, 1), DATA_BUSY);
        STATE.take();
    }

    #[test]
    fn setup_respects_backup_and_keeps_the_guard_until_shutdown() {
        let pid = std::process::id() as usize;
        STATE.with_borrow_mut(|s| s.tools = Some(tools::Tools::default()));
        let backup = settings::data::try_operation().unwrap();
        assert_eq!(request(pid, 1), DATA_BUSY);
        drop(backup);
        assert_eq!(request(pid, 1), ACCEPTED);
        assert!(exiting());
        assert!(settings::data::try_operation().is_err());
        assert!(!recording::begin_recovery());
        assert_eq!(request(pid, 1), ACCEPTED);
        let mut message = MSG::default();
        assert_ne!(
            unsafe { PeekMessageW(&mut message, null_mut(), WM_QUIT, WM_QUIT, PM_REMOVE) },
            0
        );
        assert_eq!(message.message, WM_QUIT);
        STATE.take();
        assert!(settings::data::try_operation().is_ok());
    }
}
