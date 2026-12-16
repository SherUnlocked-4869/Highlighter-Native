//! Session-only tray tools. The benchmark and layout instances have no Tools.
use super::*;
use ui_process::TimedChild;

const CLIPBOARD: usize = 5;
const SCREENSHOT_KEY: usize = 6;
const SELECTION_KEY: usize = 7;
const CLIPBOARD_KEY: usize = 8;
pub(super) const SELECTION_ID: i32 = 2;
pub(super) const CLIPBOARD_ID: i32 = 3;
const MODS: u32 = MOD_CONTROL | MOD_SHIFT;
const TOOLBAR_LIMIT: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(super) struct Tools {
    clipboard: Option<UiChild>,
    clipboard_key: Option<bool>,
    selection: Option<bool>,
    toolbar: Option<TimedChild>,
    notice: Option<&'static str>,
}

fn label(name: &str, chord: &str, state: Option<bool>) -> Vec<u16> {
    let status = match state {
        None => "启用",
        Some(true) => "停用",
        Some(false) => "注册失败，重试",
    };
    wide(&format!("{status}{name}\t{chord}"))
}

impl Tools {
    pub fn append(&self, menu: HMENU, screenshot: Option<bool>) -> bool {
        let f1 = label("截图快捷键", "F1", screenshot);
        let selection = label("划词快捷键", "Ctrl+Shift+F8", self.selection);
        let clipboard = label("剪贴板快捷键", "Ctrl+Shift+F9", self.clipboard_key);
        unsafe {
            AppendMenuW(menu, MF_STRING, CLIPBOARD, w!("文字剪贴板")) != 0
                && AppendMenuW(menu, MF_SEPARATOR, 0, null_mut()) != 0
                && AppendMenuW(menu, MF_STRING, SCREENSHOT_KEY, f1.as_ptr()) != 0
                && AppendMenuW(menu, MF_STRING, SELECTION_KEY, selection.as_ptr()) != 0
                && AppendMenuW(menu, MF_STRING, CLIPBOARD_KEY, clipboard.as_ptr()) != 0
                && self.notice.is_none_or(|message| {
                    AppendMenuW(menu, MF_GRAYED, 0, wide(message).as_ptr()) != 0
                })
                && AppendMenuW(menu, MF_SEPARATOR, 0, null_mut()) != 0
        }
    }

    pub fn stop(&mut self, hwnd: HWND) {
        for (id, state) in [
            (SELECTION_ID, self.selection),
            (CLIPBOARD_ID, self.clipboard_key),
        ] {
            if state == Some(true) {
                unsafe {
                    UnregisterHotKey(hwnd, id);
                }
            }
        }
        self.toolbar.take();
    }

    pub fn close(self) {
        if let Some(child) = self.clipboard {
            close_child(child);
        }
    }
}

fn next_binding(previous: Option<bool>, success: bool) -> Option<bool> {
    if previous == Some(true) {
        (!success).then_some(true)
    } else {
        Some(success)
    }
}

fn toggle(
    hwnd: HWND,
    key: i32,
    mods: u32,
    vk: u16,
    state: &mut Option<bool>,
) -> Option<&'static str> {
    let disabling = *state == Some(true);
    let success = unsafe {
        if disabling {
            SetLastError(ERROR_SUCCESS);
            UnregisterHotKey(hwnd, key) != 0 || GetLastError() == ERROR_HOTKEY_NOT_REGISTERED
        } else {
            RegisterHotKey(hwnd, key, mods | MOD_NOREPEAT, vk.into()) != 0
        }
    };
    *state = next_binding(*state, success);
    match (disabling, success) {
        (false, false) => Some("快捷键冲突或不可用，未启用"),
        (true, false) => Some("停用失败，快捷键仍保留"),
        _ => None,
    }
}

pub(super) fn action(hwnd: HWND, action: usize) {
    if action == CLIPBOARD {
        open_clipboard();
        return;
    }
    let icon = STATE.with_borrow_mut(|s| {
        let tools = s.tools.as_mut()?;
        tools.notice = match action {
            SCREENSHOT_KEY => toggle(hwnd, KEY, 0, VK_F1, &mut s.hotkey),
            SELECTION_KEY => {
                tools.toolbar.take();
                toggle(hwnd, SELECTION_ID, MODS, VK_F8, &mut tools.selection)
            }
            CLIPBOARD_KEY => toggle(hwnd, CLIPBOARD_ID, MODS, VK_F9, &mut tools.clipboard_key),
            _ => return None,
        };
        let status = |binding| match binding {
            Some(true) => "开",
            Some(false) => "注册失败",
            None => "关",
        };
        let tip = wide(&format!(
            "Highlighter · F1 {} · 划词 {} · 剪贴板 {}",
            status(s.hotkey),
            status(tools.selection),
            status(tools.clipboard_key)
        ));
        s.icon.szTip.fill(0);
        s.icon.szTip[..tip.len()].copy_from_slice(&tip);
        Some(s.icon)
    });
    if let Some(icon) = icon {
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &icon);
        }
    }
}

fn child_path(name: &str) -> std::io::Result<std::path::PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(name))
}

pub(super) fn show_clipboard(lp: isize) {
    if matches(lp, MODS, VK_F9)
        && STATE.with_borrow(|s| {
            s.tools
                .as_ref()
                .is_some_and(|t| t.clipboard_key == Some(true))
        })
    {
        open_clipboard();
    }
}

fn open_clipboard() {
    let result = clipboard();
    STATE.with_borrow_mut(|s| {
        if let Some(tools) = s.tools.as_mut() {
            tools.notice = result.err();
        }
    });
}

fn clipboard() -> Result<(), &'static str> {
    secondary().ok_or("没有可用副屏")?;
    let existing = STATE.with_borrow_mut(|s| -> Result<Option<u32>, &'static str> {
        let tools = s.tools.as_mut().ok_or("当前模式不可用")?;
        if let Some(child) = tools.clipboard.as_ref().filter(|child| !child.exited()) {
            return Ok(Some(child.id()));
        }
        tools.clipboard = Some(
            child_path("highlighter-native.exe")
                .and_then(|exe| UiChild::spawn(&exe, &["--secondary", "--clipboard"], false))
                .map_err(|_| "无法启动文字剪贴板")?,
        );
        Ok(None)
    })?;
    let Some(pid) = existing else { return Ok(()) };
    // Never activate an identically titled window belonging to another PID.
    // Keep the state borrow out of focus/restore operations.
    let mut window = null_mut();
    unsafe {
        loop {
            window = FindWindowExW(null_mut(), window, null_mut(), w!("Highlighter · 剪贴板"));
            if window.is_null() {
                return Err("剪贴板窗口正在准备中");
            }
            let owned = || {
                let mut actual = 0;
                GetWindowThreadProcessId(window, &mut actual) != 0
                    && actual == pid
                    && STATE.with_borrow(|s| {
                        s.tools
                            .as_ref()
                            .and_then(|t| t.clipboard.as_ref())
                            .is_some_and(|child| child.id() == pid && !child.exited())
                    })
            };
            if !owned() || IsWindowVisible(window) == 0 {
                continue;
            }
            if IsIconic(window) != 0 {
                ShowWindowAsync(window, SW_RESTORE);
            }
            if !owned() || SetForegroundWindow(window) == 0 {
                return Err("剪贴板已打开，未能切换到前台");
            }
            return Ok(());
        }
    }
}

pub(super) fn matches(lp: isize, modifiers: u32, key: u16) -> bool {
    (lp & !(MOD_NOREPEAT as isize)) == (((key as isize) << 16) | modifiers as isize)
}

fn target_args(hwnd: usize, pid: u32, host: u32) -> Option<[String; 2]> {
    (hwnd != 0 && pid != 0 && pid != host).then(|| [hwnd.to_string(), pid.to_string()])
}

pub(super) fn select(lp: isize) {
    if !matches(lp, MODS, VK_F8)
        || !STATE.with_borrow(|s| s.tools.as_ref().is_some_and(|t| t.selection == Some(true)))
    {
        return;
    }
    let until = Instant::now() + TOOLBAR_LIMIT;
    let target = unsafe { GetForegroundWindow() };
    let mut pid = 0;
    if target.is_null() || unsafe { GetWindowThreadProcessId(target, &mut pid) } == 0 {
        return;
    }
    let Some([handle, process]) = target_args(target as usize, pid, std::process::id()) else {
        return;
    };
    // Selection always starts from the hotkey, never the popup menu. The
    // child rechecks this snapshot before reading the selection.
    STATE.with_borrow_mut(|s| {
        let Some(tools) = s.tools.as_mut() else {
            return;
        };
        if tools.selection != Some(true) || tools.toolbar.as_ref().is_some_and(TimedChild::running)
        {
            return;
        }
        if secondary().is_none() || unsafe { GetForegroundWindow() } != target {
            tools.notice = Some("副屏不可用或前台已切换");
            return;
        }
        let args: [&str; 5] = [
            "--secondary",
            "--target-hwnd",
            &handle,
            "--target-pid",
            &process,
        ];
        let launched = child_path("selection-toolbar.exe")
            .and_then(|exe| UiChild::spawn(&exe, &args, false))
            .and_then(|child| child.expire_at(until));
        tools.notice = launched.is_err().then_some("无法启动划词工具栏");
        tools.toolbar = launched.ok();
    });
}

#[test]
fn editor_tray_tools() {
    assert_eq!(next_binding(None, false), Some(false));
    assert_eq!(next_binding(Some(false), true), Some(true));
    assert_eq!(next_binding(Some(true), false), Some(true));
    assert_eq!(next_binding(Some(true), true), None);
    let key = ((VK_F8 as isize) << 16) | MODS as isize;
    assert!(matches(key, MODS, VK_F8));
    assert!(!matches(key, 0, VK_F1));
    assert!(!matches(key ^ MOD_SHIFT as isize, MODS, VK_F8));
    assert_eq!(target_args(0, 5, 3), None);
    assert_eq!(target_args(8, 0, 3), None);
    assert_eq!(target_args(8, 3, 3), None);
    assert_eq!(target_args(0x20, 5, 3), Some(["32".into(), "5".into()]));
}
