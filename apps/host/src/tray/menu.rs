//! The highlighted window and chosen command refer to the same snapshot.
//! When pins are grouped, WM_MENUSELECT reports the *child* HMENU.
use super::*;

fn grouped(n: usize) -> bool {
    n > 3
}

pub(crate) fn append_pins(root: HMENU, pins: &[(u64, HWND, i32, i32)]) -> Option<HMENU> {
    let fill = |menu| {
        pins.iter().enumerate().all(|(index, (id, _, w, h))| {
            let label = wide(&platform_win::tr_format!(
                "贴图 #{id}  ·  {w} × {h}    退出穿透",
                "Pin #{id}  ·  {w} × {h}    Exit click-through",
                "貼圖 #{id}  ·  {w} × {h}    結束穿透"
            ));
            unsafe {
                AppendMenuW(
                    menu,
                    MF_STRING,
                    surface::locate::FIRST + index,
                    label.as_ptr(),
                ) != 0
            }
        })
    };
    let n = pins.len();
    if grouped(n) {
        let child = unsafe { CreatePopupMenu() };
        if !child.is_null() {
            let label = wide(&platform_win::tr_format!(
                "退出单张穿透（{n}）",
                "Exit click-through for one pin ({n})",
                "結束單張穿透（{n}）"
            ));
            if fill(child)
                && unsafe { AppendMenuW(root, MF_POPUP, child as usize, label.as_ptr()) != 0 }
            {
                // The parent now owns the child until DestroyMenu(root).
                return Some(child);
            }
            unsafe {
                DestroyMenu(child);
            }
        }
    }
    // Also preserves the old direct commands if a child could not be attached.
    fill(root).then_some(root)
}

pub(crate) fn keyboard_invocation(message: u32, version4: bool, packed: usize) -> bool {
    message == KEY_SELECT
        || (version4 && message == WM_CONTEXTMENU && coordinates(packed).is_none())
}

fn cancelled_here(keyboard: bool, action: i32, host: HWND, foreground: HWND) -> bool {
    keyboard && action == 0 && !host.is_null() && host == foreground
}

pub(crate) fn return_focus(hwnd: HWND, keyboard: bool, action: i32) {
    if !cancelled_here(keyboard, action, hwnd, unsafe { GetForegroundWindow() }) {
        return;
    }
    let icon = STATE.with_borrow(|s| s.show_tray.then_some(s.icon));
    if let Some(icon) = icon {
        unsafe {
            Shell_NotifyIconW(NIM_SETFOCUS, &icon);
        }
    }
}

#[test]
fn only_keyboard_cancellation_with_the_host_still_in_front_returns_focus() {
    let host = 11usize as HWND;
    assert!(keyboard_invocation(KEY_SELECT, true, 0));
    assert!(keyboard_invocation(WM_CONTEXTMENU, true, 0xffff_ffff));
    assert!(!keyboard_invocation(WM_CONTEXTMENU, true, 0xfffe_ffff));
    assert!(!keyboard_invocation(WM_RBUTTONUP, false, 1));
    assert!(cancelled_here(true, 0, host, host));
    assert!(!cancelled_here(true, 1, host, host));
    assert!(!cancelled_here(true, 0, host, 12usize as HWND));
    assert!(!cancelled_here(false, 0, host, host));
}

#[test]
fn keep_frequent_pin_counts_flat_and_the_rest_in_one_row() {
    // Allocate menu objects only. No window, shell icon or visible popup.
    for (n, expected) in [(0usize, 0), (1, 1), (3, 3), (4, 1), (8, 1)] {
        let pins: Vec<_> = (0..n)
            .map(|i| (i as u64 + 1, null_mut(), 320, 240))
            .collect();
        unsafe {
            let root = CreatePopupMenu();
            assert!(!root.is_null());
            let owner = append_pins(root, &pins).unwrap();
            assert_eq!(GetMenuItemCount(root), expected);
            if n > 3 {
                assert_eq!(GetSubMenu(root, 0), owner);
                assert_ne!(root, owner);
            } else {
                assert_eq!(root, owner);
            }
            for i in 0..n {
                assert_eq!(
                    GetMenuItemID(owner, i as i32) as usize,
                    surface::locate::FIRST + i
                );
            }
            assert_ne!(DestroyMenu(root), 0);
        }
    }
}

#[test]
fn game_mode_always_explains_the_available_double_click() {
    for instant in [false, true] {
        let game = tip_label(true, false, instant);
        assert!(game.contains("双击打开主界面") && !game.contains("单击"));
        assert_eq!(tip_label(false, false, instant).contains("立即"), instant);
        assert!(tip_label(false, true, instant).contains("长测"));
    }
    let mut icon = NOTIFYICONDATAW::default();
    let max = icon.szTip.len();
    set_tip(&mut icon, &format!("{}🖱", "x".repeat(max - 2)));
    assert_eq!(icon.szTip[max - 2..], [0, 0]);
    assert!(String::from_utf16(&icon.szTip).is_ok());
    set_tip(&mut icon, "x");
    assert!(icon.szTip[1..].iter().all(|v| *v == 0));
}
