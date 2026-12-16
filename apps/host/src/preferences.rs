//! Native settings are per-user and independent of the original application.
//! Never store selected text, queries, screenshots or clipboard payloads here.
use super::*;
use windows_sys::Win32::System::Registry::*;

const ROOT: *const u16 = w!("Software\\Highlighter-Native\\Preferences");
pub(crate) fn get(key: &str) -> Option<u32> {
    let mut value = 0u32;
    let mut bytes = 4u32;
    unsafe {
        (RegGetValueW(
            HKEY_CURRENT_USER,
            ROOT,
            wide(key).as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut bytes,
        ) == ERROR_SUCCESS
            && bytes == 4)
            .then_some(value)
    }
}
pub(crate) fn set(key: &str, value: u32) -> bool {
    let mut handle = null_mut();
    unsafe {
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            ROOT,
            0,
            std::ptr::null(),
            0,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut handle,
            null_mut(),
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let result = RegSetValueExW(
            handle,
            wide(key).as_ptr(),
            0,
            REG_DWORD,
            value.to_le_bytes().as_ptr(),
            4,
        );
        RegCloseKey(handle);
        result == ERROR_SUCCESS
    }
}
pub(crate) fn restore(hwnd: HWND) {
    let options = get("Tools").unwrap_or(0);
    STATE.with_borrow_mut(|s| {
        s.include_home = options & 1 != 0;
        s.hide_picker = options & 2 != 0;
        s.fast_save = options & 4 != 0;
    });
    tools::restore(hwnd, options);
    tools::sync_clipboard();
}
pub(crate) fn save() {
    let value = STATE.with_borrow(|s| {
        let options = s.tools.as_ref()?.bindings(s.hotkey) as u32;
        let options = if s.game_mode {
            options | (get("Tools").unwrap_or_default() & 256)
        } else {
            options
        };
        Some(
            (s.include_home as u32)
                | ((s.hide_picker as u32) << 1)
                | ((s.fast_save as u32) << 2)
                | (options & 0x1f00),
        )
    });
    if let Some(value) = value
        && !set("Tools", value)
    {
        tools::surface_notice("偏好未能保存，当前仅本次有效");
    }
}
pub(crate) fn capture_option(command: usize) {
    STATE.with_borrow_mut(|s| match command {
        home::INCLUDE_HOME => s.include_home = !s.include_home,
        home::SHOW_PICKER => s.hide_picker = !s.hide_picker,
        home::FAST_SAVE => s.fast_save = !s.fast_save,
        _ => {}
    });
    save();
}
