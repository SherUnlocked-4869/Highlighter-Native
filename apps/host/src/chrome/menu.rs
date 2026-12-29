//! Keep the real menu tree, native placement, cancellation and nested
//! tracking. Only the application-owned rows are measured and drawn here.
use crate::surface::UiText;
use platform_win::{
    MemoryBitmap,
    appearance::{ToolbarTheme, colorref},
    wide,
};
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::*,
    UI::{
        Accessibility::{MSAA_MENU_SIG, MSAAMENUINFO},
        Controls::{
            DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_CHECKED, ODS_DISABLED, ODS_GRAYED, ODS_SELECTED,
            ODT_MENU,
        },
        HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::*,
    },
};

mod paint;
mod rows;
#[cfg(test)]
mod tests;

struct Menu {
    owner: HWND,
    theme: ToolbarTheme,
    dpi: i32,
    background: HBRUSH,
    rows: Box<[rows::Row]>,
    levels: Vec<(HMENU, MENUINFO)>,
    buffer: RefCell<Option<paint::Buffer>>,
}

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.background);
        }
    }
}

thread_local! {
    static ACTIVE: RefCell<Option<Rc<Menu>>> = const { RefCell::new(None) };
}

fn anchor_dpi(owner: HWND, at: POINT) -> i32 {
    let (mut x, mut y) = (0, 0);
    unsafe {
        let monitor = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() || GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) < 0 {
            x = GetDpiForWindow(owner);
        }
    }
    x.clamp(96, 480) as i32
}

fn px(n: i32, dpi: i32) -> i32 {
    (n * dpi + 48) / 96
}

impl Menu {
    fn prepare(owner: HWND, menu: HMENU, dpi: i32, theme: ToolbarTheme) -> Option<Self> {
        // Leave Windows' system contrast colors and built-in affordances intact.
        if theme.tones.high_contrast() {
            return None;
        }
        let (rows, levels) = rows::collect(menu, dpi, theme.side == 30)?;
        let background = unsafe { CreateSolidBrush(colorref(theme.tones.surface)) };
        if background.is_null() {
            return None;
        }
        Some(Self {
            owner,
            theme,
            dpi,
            background,
            rows,
            levels,
            buffer: RefCell::new(None),
        })
    }

    // The menus are private and newly constructed. If a native operation
    // fails, undo the changed prefix before tracking the stock menu.
    fn install(&self) -> bool {
        let mut installed = 0;
        for (handle, original) in &self.levels {
            let style = MENUINFO {
                hbrBack: self.background,
                dwStyle: original.dwStyle | MNS_NOCHECK,
                ..*original
            };
            if unsafe { SetMenuInfo(*handle, &style) } == 0 {
                break;
            }
            installed += 1;
        }
        if installed == self.levels.len() {
            let mut changed = 0;
            for row in &self.rows {
                if !row.apply(true) {
                    break;
                }
                changed += 1;
            }
            if changed == self.rows.len() {
                return true;
            }
            for row in &self.rows[..changed] {
                row.apply(false);
            }
        }
        for (handle, info) in &self.levels[..installed] {
            unsafe {
                SetMenuInfo(*handle, info);
            }
        }
        false
    }
}

/// Take ownership of a freshly built popup and its children. Keep the names,
/// drawing data and background brush alive until DestroyMenu has returned.
pub(crate) fn track(owner: HWND, menu: HMENU, at: POINT, extra: u32) -> i32 {
    let prepared = if ACTIVE.with_borrow(Option::is_none) {
        Menu::prepare(owner, menu, anchor_dpi(owner, at), ToolbarTheme::load()).map(Rc::new)
    } else {
        None
    };
    let installed = prepared.as_ref().is_some_and(|skin| {
        if !skin.install() {
            return false;
        }
        ACTIVE.set(Some(skin.clone()));
        true
    });
    let value = unsafe {
        let flags = TPM_RETURNCMD | TPM_WORKAREA | TPM_NOANIMATION | extra;
        let choice = TrackPopupMenu(menu, flags, at.x, at.y, 0, owner, null());
        DestroyMenu(menu);
        choice
    };
    if installed {
        ACTIVE.set(None);
    }
    value
}

// Only the two owning window procedures call this function. Never interpret
// arbitrary itemData as a pointer: it must identify one of our live rows.
pub(crate) unsafe fn message(owner: HWND, msg: u32, wp: usize, lp: isize) -> Option<isize> {
    if lp == 0 || !matches!(msg, WM_MEASUREITEM | WM_DRAWITEM | WM_MENUCHAR) {
        return None;
    }
    let skin =
        ACTIVE.with_borrow(|active| active.as_ref().filter(|s| s.owner == owner).cloned())?;
    match msg {
        WM_MEASUREITEM if wp == 0 => {
            let item = unsafe { &mut *(lp as *mut MEASUREITEMSTRUCT) };
            if item.CtlType != ODT_MENU {
                return None;
            }
            let row = skin.rows.iter().find(|v| v.data() == item.itemData)?;
            item.itemWidth = row.width as u32;
            item.itemHeight = row.height as u32;
            Some(1)
        }
        WM_DRAWITEM if wp == 0 => {
            let item = unsafe { &*(lp as *const DRAWITEMSTRUCT) };
            if item.CtlType != ODT_MENU || item.hDC.is_null() {
                return None;
            }
            let row = skin
                .rows
                .iter()
                .find(|v| v.data() == item.itemData && v.parent == item.hwndItem)?;
            skin.draw(row, item).then_some(1)
        }
        WM_MENUCHAR => skin.mnemonic(lp as HMENU, wp as u16),
        _ => None,
    }
}
