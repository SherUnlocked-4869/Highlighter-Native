//! The home window and tray share the host's session and shortcut registrations.
use super::*;
mod capture;
pub mod manual;
pub mod snapshot;
pub use capture::install_capture;
pub(super) use capture::{HiddenHome, hide_for_capture};

pub const COMMAND: u32 = WM_APP + 28;
pub const STATUS: usize = 0;
pub const CLIP_SETTINGS: usize = 1 << 24;
pub const CLIP_UPDATE: u32 = WM_APP + 53;
pub const CLIP_CONTROL: *const u16 = w!("Highlighter.Native.ClipboardPreferences");
pub const ENABLED: u32 = 1;
pub const PAUSED: u32 = 2;
pub const TEXT: u32 = 4;
pub const IMAGES: u32 = 8;
pub const FILES: u32 = 16;
pub const FORMATS: u32 = TEXT | IMAGES | FILES;
pub const CLIP_SAVE: usize = 1 << 33;
pub const CLIP_COUNTS: usize = 22;
pub const CLIP_MANAGER: usize = 23;
pub const CLIP_OWNER: usize = 24;
pub const OPEN_MODELS: usize = 25;
pub const RELOAD_CUSTOM: usize = 27;
pub const SUSPEND_SELECTION_RULES: usize = 79;
pub const RELOAD_SELECTION_RULES: usize = 80;
pub const TODO_QUICK: usize = 81;
pub const OPEN_TODO: usize = 82;
pub const OPEN_TODO_ITEM: usize = 83;
// Explicit task-page capture only. Never add to global keys or the tray menu.
pub const REGION_TODO: usize = 84;
pub const PERSIST_ON: usize = 28;
pub const PERSIST_OFF: usize = 29;
pub const CLIP_FALLBACK: usize = 30;
pub const WINC_OCR: usize = 74;
// Capturing a visible selection is a local opt-in, never enabled by importing a backup.
const WINC_KEY: &str = "SelectionWincOcr";
pub(crate) fn winc_ocr() -> bool {
    preferences::get(WINC_KEY) == Some(1)
}
pub(crate) fn winc_ocr_allowed() -> bool {
    winc_ocr() && settings::enabled(settings::OCR)
}
pub(crate) fn clipboard_fallback() -> bool {
    preferences::get("SelectionClipboardFallback") == Some(1)
}
pub const CLIP_STATS: u32 = WM_APP + 54;

// One value keeps the two logical client dimensions in sync. This is a
// presentation preference, independent of history or listener settings.
const CLIP_PANEL_SIZE: &str = "ClipboardPanelSize";
const HOME_SIZE: &str = "HomeWindowSize";
pub fn home_window_size() -> Option<(u16, u16)> {
    let value = preferences::get(HOME_SIZE)?;
    Some((value as u16, (value >> 16) as u16))
}
pub fn save_home_window_size(width: u16, height: u16) -> bool {
    preferences::set(HOME_SIZE, u32::from(width) | (u32::from(height) << 16))
}

pub fn clipboard_panel_size() -> Option<(u16, u16)> {
    let value = preferences::get(CLIP_PANEL_SIZE)?;
    Some((value as u16, (value >> 16) as u16))
}
pub fn save_clipboard_panel_size(width: u16, height: u16) -> bool {
    preferences::set(
        CLIP_PANEL_SIZE,
        u32::from(width) | (u32::from(height) << 16),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipboardLimits {
    pub ordinary: usize,
    pub days: u64,
}
impl Default for ClipboardLimits {
    fn default() -> Self {
        Self {
            ordinary: 500,
            days: 30,
        }
    }
}
impl ClipboardLimits {
    pub fn pack(self, options: u32) -> u32 {
        (options & 31) | ((self.ordinary as u32) << 5) | ((self.days as u32) << 18)
    }
    fn unpack(value: u32) -> Option<Self> {
        let ordinary = (value >> 5 & 8191) as usize;
        let days = (value >> 18) as u64;
        ((100..=5000).contains(&ordinary) && (1..=365).contains(&days))
            .then_some(Self { ordinary, days })
    }
    pub fn load() -> Self {
        ClipboardPolicy::load()
            .map(|p| p.limits)
            .unwrap_or_default()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ClipboardPolicy {
    pub options: u32,
    pub limits: ClipboardLimits,
    pub storage: ClipboardStorage,
    pub excluded: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipboardStorage {
    pub payload_mib: usize,
    pub disk_mib: usize,
    pub thumbnails_mib: usize,
    pub release_ms: u32,
}

impl Default for ClipboardStorage {
    fn default() -> Self {
        Self {
            payload_mib: 256,
            disk_mib: 384,
            thumbnails_mib: 64,
            release_ms: 60_000,
        }
    }
}

impl ClipboardStorage {
    pub const DELAYS: [u32; 3] = [0, 60_000, 300_000];
    pub fn validate(self) -> Result<Self, &'static str> {
        if !(64..=1024).contains(&self.payload_mib)
            || !(128..=2048).contains(&self.disk_mib)
            || !(16..=256).contains(&self.thumbnails_mib)
            || !Self::DELAYS.contains(&self.release_ms)
        {
            return Err("剪贴板容量或面板释放时间无效");
        }
        if self.disk_mib < self.payload_mib + self.thumbnails_mib + 64 {
            return Err("磁盘软上限至少为原件上限加缩略图上限再加 64 MiB");
        }
        Ok(self)
    }
}

impl ClipboardPolicy {
    const KEY: &'static str = "ClipboardPolicyV1";
    // Keep permissions, limits and exclusions in the same atomic value. Older
    // readers reject the high bit instead of mistaking a new header for names.
    const STORAGE: u32 = 1 << 31;
    pub fn exclusions(text: &str) -> Result<Vec<String>, &'static str> {
        let mut names = Vec::new();
        for name in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
            if names.len() == 100 {
                return Err("排除应用最多 100 个");
            }
            if name.encode_utf16().count() > 128
                || name.contains(['/', '\\', ':'])
                || name.chars().any(char::is_control)
                || name.len() <= 4
                || !name.ends_with(".exe")
                || name.to_lowercase() != name
            {
                return Err("排除应用每行填写一个小写 .exe 文件名，最多 128 个字符");
            }
            if names.iter().any(|entry: &String| entry == name) {
                return Err("排除应用中有重复的文件名");
            }
            names.push(name.to_owned());
        }
        Ok(names)
    }
    pub fn load() -> Result<Self, &'static str> {
        const FAILED: &str = "无法读取剪贴板设置，记录已停止";
        let Some(data) = preferences::binary(Self::KEY, 40_000).map_err(|_| FAILED)? else {
            let old = preferences::get("Clipboard").unwrap_or(FORMATS);
            return Ok(Self {
                options: old & 31,
                limits: ClipboardLimits::unpack(old).unwrap_or_default(),
                storage: ClipboardStorage::default(),
                excluded: Vec::new(),
            });
        };
        let (head, list) = data.split_at_checked(4).ok_or(FAILED)?;
        let flags = u32::from_le_bytes(head.try_into().map_err(|_| FAILED)?);
        let (storage, list) = if flags & Self::STORAGE != 0 {
            let (bytes, list) = list.split_at_checked(7).ok_or(FAILED)?;
            let get = |pos: usize| u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
            let storage = ClipboardStorage {
                payload_mib: get(0),
                disk_mib: get(2),
                thumbnails_mib: get(4),
                release_ms: *ClipboardStorage::DELAYS
                    .get(bytes[6] as usize)
                    .ok_or(FAILED)?,
            }
            .validate()
            .map_err(|_| FAILED)?;
            (storage, list)
        } else {
            (
                ClipboardStorage {
                    release_ms: 0,
                    ..Default::default()
                },
                list,
            )
        };
        let excluded = Self::exclusions(std::str::from_utf8(list).map_err(|_| FAILED)?)?;
        Ok(Self {
            options: flags & 31,
            limits: ClipboardLimits::unpack(flags & !Self::STORAGE).ok_or(FAILED)?,
            storage,
            excluded,
        })
    }
    // Save capture permissions, retention and source exclusions as one value.
    pub fn save(&self) -> bool {
        let bits = self.limits.pack(self.options);
        let list = self.excluded.join("\n");
        if ClipboardLimits::unpack(bits) != Some(self.limits)
            || self.storage.validate().is_err()
            || Self::exclusions(&list).as_ref().ok() != Some(&self.excluded)
        {
            return false;
        }
        let mut data = (bits | Self::STORAGE).to_le_bytes().to_vec();
        for n in [
            self.storage.payload_mib,
            self.storage.disk_mib,
            self.storage.thumbnails_mib,
        ] {
            data.extend_from_slice(&(n as u16).to_le_bytes());
        }
        let Some(delay) = ClipboardStorage::DELAYS
            .iter()
            .position(|&ms| ms == self.storage.release_ms)
        else {
            return false;
        };
        data.push(delay as u8);
        data.extend_from_slice(list.as_bytes());
        preferences::set_binary(Self::KEY, &data)
    }
}
pub fn clipboard_options() -> u32 {
    ClipboardPolicy::load().map(|p| p.options).unwrap_or(0)
}
pub fn set_clipboard_options(options: u32) -> bool {
    let Ok(mut policy) = ClipboardPolicy::load() else {
        return false;
    };
    policy.options = options;
    policy.save()
}
pub fn listening(options: u32) -> bool {
    options & (ENABLED | PAUSED) == ENABLED && options & FORMATS != 0
}

pub const RECORD_KEY: usize = 1;
pub const END_RECORD: usize = 2;
pub const CAPTURE: usize = 4;
pub const CLIPBOARD: usize = 5;
pub const SCREENSHOT_KEY: usize = 6;
pub const SELECTION_KEY: usize = 7;
pub const CLIPBOARD_KEY: usize = 8;
pub const REGION_PIN: usize = 9;
pub const REGION_OCR: usize = 10;
pub const REGION_COPY: usize = 11;
pub const REGION_FAST: usize = 12;
pub const REGION_SAVE_AS: usize = 13;
pub const AUTO_SELECTION: usize = 14;
pub const TOOLBAR_GET: usize = 1 << 34;
pub const TOOLBAR_SET: usize = 2 << 34;
pub const REGION_TABLE: usize = 18;
pub const REGION_TRANSLATE: usize = 26;
pub const REGION_IMAGE_TRANSLATE: usize = 75;
pub const REGION_QR: usize = 31;
pub const REGION_LONG: usize = 32;
pub const REGION_FULL: usize = 33;
pub const REGION_FOCUS: usize = 34;
pub const REGION_DELAY: usize = 35;
pub const LONG_DIRECTION: usize = 36;
pub const EXPLAIN_CLIPBOARD: usize = 39;
pub const OPEN_GALLERY: usize = 42;
pub const PIN_LOCAL: usize = 43;
pub const OPEN_PICTURES: usize = 44;
pub const EXIT_THROUGH: usize = 45;
pub const TAKE_ROUTE: usize = 46;
pub const TRAY_ON: usize = 47;
pub const TRAY_OFF: usize = 48;
pub const GAME_ON: usize = 49;
pub const GAME_OFF: usize = 50;
pub const TRAY_INSTANT_ON: usize = 76;
pub const TRAY_INSTANT_OFF: usize = 77;
pub const TRAY_INSTANT_STATE: usize = 1 << 25;
pub const TRAY_RETRY: usize = 78;
pub const TRAY_UNAVAILABLE: usize = 1 << 26;
pub const TRAY_PENDING: usize = 1 << 27;
pub const TRAY_STATE_CHANGED: u32 = WM_APP + 146;
pub const TOGGLE_PINS: usize = 51;
pub const FULL_SCREEN_DRAW: usize = 52;
pub const TOGGLE_PROXY: usize = 53;
pub const LOCAL_SEARCH: usize = 58;
pub const RECORD_START: usize = 59;
pub const RECORD_STOP: usize = 60;
pub const RECORD_STATUS: usize = 61;
pub const OPEN_RECORDING: usize = 62;
pub const RECORD_TOGGLE_PAUSE: usize = 63;
/// Window and full-screen workbench commands carry a short-lived request
/// token in the upper 56 bits, including for silent or mic-only recordings.
pub const RECORD_START_WINDOW: usize = 64;
/// Global recording shortcut: start when idle, stop or cancel while active.
pub const RECORD_TOGGLE: usize = 65;
/// Reopen the floating recording bar for the active session.
pub const RECORD_SHOW_BAR: usize = 66;
/// Recover interrupted session material in its original container.
pub const RECORD_RECOVER: usize = 67;
pub const RECORD_RECOVERY_STATUS: usize = 70;
// A delayed click from a labelled button must never reverse a tray action.
pub const RECORD_PAUSE: usize = 72;
pub const RECORD_RESUME: usize = 73;
/// A finished take opens the workbench at that exact output.
pub const OPEN_RECORDED: usize = 68;
/// Open the screenshot selection overlay to start a region recording.
pub const RECORD_REGION: usize = 69;
pub const HIDE_HOME_ON: usize = 54;
pub const HIDE_HOME_OFF: usize = 55;
pub const OCR_CHANGED: usize = 56;
pub const OCR_STATUS: usize = 57;
pub const OCR_STATE_CHANGED: u32 = WM_APP + 135;
pub const RECORD_STATE_CHANGED: u32 = WM_APP + 140;
pub const OCR_IDLE: usize = 1;
pub const OCR_LOADING: usize = 2;
pub const OCR_WARM: usize = 3;
pub const OCR_FALLBACK: usize = 4;
pub const EXPLAIN_SIGNAL: u64 = 0xffff_ffff_0000_0000;
pub const INCLUDE_HOME: usize = 19;
pub const SHOW_PICKER: usize = 20;
pub const FAST_SAVE: usize = 21;
pub const SHORTCUT_GET: usize = 1 << 40;
pub const SHORTCUT_SET: usize = 2 << 40;
// Transient SET result only. Lower bits carry the effective previous binding.
pub const SHORTCUT_REJECTED: usize = 1 << 35;
pub const KEY_COMMANDS: [usize; 28] = [
    CAPTURE,
    SELECTION_KEY,
    CLIPBOARD,
    REGION_PIN,
    REGION_OCR,
    REGION_TABLE,
    REGION_COPY,
    REGION_FAST,
    REGION_SAVE_AS,
    REGION_TRANSLATE,
    REGION_QR,
    REGION_LONG,
    REGION_FULL,
    REGION_FOCUS,
    REGION_DELAY,
    EXPLAIN_CLIPBOARD,
    OPEN_GALLERY,
    PIN_LOCAL,
    OPEN_PICTURES,
    EXIT_THROUGH,
    TOGGLE_PINS,
    FULL_SCREEN_DRAW,
    TOGGLE_PROXY,
    LOCAL_SEARCH,
    RECORD_TOGGLE,
    RECORD_TOGGLE_PAUSE,
    REGION_IMAGE_TRANSLATE,
    TODO_QUICK,
];

pub fn valid_shortcut(command: usize, code: u32) -> bool {
    // Ctrl+K is the main window's command/search field.
    valid_chord(code)
        && !(command == TODO_QUICK && code == ((VK_K as u32) << 16 | MOD_CONTROL))
}
pub fn valid_chord(code: u32) -> bool {
    if code == 0 {
        return true;
    }
    if code & 0xfff0 != 0 || code >> 16 > 255 {
        return false;
    }
    let vk = (code >> 16) as u16;
    let standalone = matches!(vk,VK_F1..=VK_F24|VK_SNAPSHOT|VK_VOLUME_MUTE..=VK_MEDIA_PLAY_PAUSE);
    (standalone
        || (code & 15 != 0
            && matches!(vk,0x30..=0x39|0x41..=0x5a|VK_NUMPAD0..=VK_DIVIDE|
        VK_TAB|VK_RETURN|VK_SPACE|VK_BACK|VK_DELETE|VK_INSERT|VK_LEFT|VK_UP|VK_RIGHT|VK_DOWN|VK_HOME|VK_END|VK_PRIOR|VK_NEXT|
        VK_OEM_1..=VK_OEM_3|VK_OEM_4..=VK_OEM_7)))
        && !(vk == VK_F10 && code & 15 == (MOD_CONTROL | MOD_SHIFT))
}
pub fn chord(code: u32) -> String {
    if code == 0 {
        return "未设置".into();
    }
    let mut label = String::new();
    for (flag, name) in [
        (MOD_CONTROL, "Ctrl+"),
        (MOD_ALT, "Alt+"),
        (MOD_SHIFT, "Shift+"),
        (MOD_WIN, "Win+"),
    ] {
        if code & flag != 0 {
            label.push_str(name);
        }
    }
    let vk = (code >> 16) as u16;
    match vk {
        VK_F1..=VK_F24 => label.push_str(&format!("F{}", vk - VK_F1 + 1)),
        0x30..=0x39 | 0x41..=0x5a => label.push(vk as u8 as char),
        VK_SNAPSHOT => label.push_str("PrintScreen"),
        _ => {
            let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC_EX) };
            let mut name = [0u16; 48];
            let len = unsafe {
                GetKeyNameTextW(
                    (((scan & 255) << 16) | if scan > 255 { 1 << 24 } else { 0 }) as i32,
                    name.as_mut_ptr(),
                    48,
                )
            };
            if len > 0 {
                label.push_str(&String::from_utf16_lossy(&name[..len as usize]));
            } else {
                label.push_str(&format!("VK{vk}"))
            }
        }
    }
    label
}
pub const REGION_ACTIONS: [(usize, &str); 13] = [
    (REGION_PIN, "截图贴图"),
    (REGION_OCR, "截图识字"),
    (REGION_TRANSLATE, "截图翻译"),
    (REGION_IMAGE_TRANSLATE, "图片翻译"),
    (REGION_TABLE, "截图表格识别"),
    (REGION_QR, "二维码识别"),
    (REGION_LONG, "长截图"),
    (REGION_FULL, "截取全屏"),
    (REGION_FOCUS, "当前焦点窗口"),
    (REGION_DELAY, "延迟截图"),
    (REGION_COPY, "截图复制"),
    (REGION_FAST, "快速保存"),
    (REGION_SAVE_AS, "另存为"),
];

pub(super) fn owns(pid: u32) -> bool {
    pid != 0
        && STATE.with_borrow(|s| {
            s.tools.is_some()
                && s.child
                    .as_ref()
                    .is_some_and(|c| c.id() == pid && !c.exited())
        })
}

pub(crate) fn open_route(host: HWND, command: usize) {
    STATE.with_borrow_mut(|s| s.home_route = command);
    open_ui(host);
}

pub(crate) fn picture_action(host: HWND, command: usize) {
    match command {
        PIN_LOCAL => image_pin::file::open(host),
        TOGGLE_PINS => surface::toggle_pins(host),
        EXIT_THROUGH => surface::recover_all(host),
        OPEN_PICTURES => {
            use std::os::windows::ffi::OsStrExt;
            let path = match surface::export::directory() {
                Ok(path) => path,
                Err(message) => return tools::surface_notice(message),
            };
            let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            let opened = unsafe {
                ShellExecuteW(
                    host,
                    w!("open"),
                    path.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                )
            };
            if opened as isize <= 32 {
                tools::surface_notice("无法打开截图目录");
            }
        }
        _ => {}
    }
}

pub(super) fn set_game(host: HWND, on: bool) -> bool {
    if !settings::set(settings::GAME, on) {
        tools::surface_notice("无法保存游戏模式");
        return false;
    }
    tools::game_mode(host, on);
    crate::todo::runtime::reminders::refresh(host);
    settings::log(if on { "game-mode-on" } else { "game-mode-off" });
    true
}

fn set_tray(host: HWND, on: bool) -> bool {
    let (current, busy) = STATE.with_borrow(|s| (s.show_tray, s.registration.busy()));
    if current == on {
        return true;
    }
    if busy || !settings::set(settings::TRAY, on) {
        return false;
    }
    tray::changed(host, on);
    settings::log(if on { "tray-on" } else { "tray-off" });
    true
}

pub(super) fn dispatch(host: HWND, command: usize, window: HWND) -> isize {
    let mut pid = 0;
    if unsafe { GetWindowThreadProcessId(window, &mut pid) } == 0 || !owns(pid) {
        return 0;
    }
    // The home UI supplies its actual GPUI HWND on every request, including
    // the initial STATUS. Its custom title bar need not have a native caption.
    HOME_WINDOW.set(window);
    crate::gallery::register_home(window, pid);
    match command {
        STATUS | snapshot::COMMAND_ID => {}
        OCR_CHANGED => {
            crate::local_ocr::refresh(host);
            return 1;
        }
        OCR_STATUS => return crate::local_ocr::status() as isize,
        TRAY_ON | TRAY_OFF | TRAY_RETRY | TRAY_INSTANT_ON | TRAY_INSTANT_OFF | GAME_ON | GAME_OFF => {
            if unsafe { GetForegroundWindow() } != window {
                return 0;
            }
            let ok = match command {
                TRAY_ON | TRAY_OFF => set_tray(host, command == TRAY_ON),
                TRAY_RETRY => {
                    tray::retry(host);
                    true
                }
                TRAY_INSTANT_ON | TRAY_INSTANT_OFF => {
                    tray::set_instant(host, command == TRAY_INSTANT_ON)
                }
                _ => set_game(host, command == GAME_ON),
            };
            if !ok {
                return 0;
            }
        }
        TAKE_ROUTE => {
            let route = STATE.with_borrow_mut(|s| std::mem::take(&mut s.home_route));
            crate::todo::runtime::claim(route);
            return route as isize;
        }
        c if c & 0xff == RECORD_START_WINDOW && c >> 8 != 0 => {
            return crate::recording::start_window((c >> 8) as isize).is_ok() as isize;
        }
        PIN_LOCAL | OPEN_PICTURES | EXIT_THROUGH | TOGGLE_PINS
            if command == EXIT_THROUGH || !STATE.with_borrow(|s| s.game_mode) =>
        {
            picture_action(host, command);
        }
        RECORD_KEY | END_RECORD => tools::recording(host, command == RECORD_KEY),
        CLIP_COUNTS => return tools::clipboard_counts(),
        CLIP_MANAGER => return tools::clipboard_manager().map_or(0, |w| w as isize),
        CLIP_OWNER => return (unsafe { GetForegroundWindow() } == window) as isize,
        CLIP_SAVE => tools::sync_clipboard(),
        RELOAD_CUSTOM => return tools::reload_custom(host) as isize,
        SUSPEND_SELECTION_RULES | RELOAD_SELECTION_RULES => {
            return tools::selection_rules(host, command == RELOAD_SELECTION_RULES) as isize;
        }
        PERSIST_ON | PERSIST_OFF => return crate::ai::transcript::toggle(command == PERSIST_ON),
        CLIP_FALLBACK | WINC_OCR => {
            let (key, enabled) = if command == WINC_OCR {
                if unsafe { GetForegroundWindow() } != window {
                    return 0;
                }
                (WINC_KEY, winc_ocr())
            } else {
                ("SelectionClipboardFallback", clipboard_fallback())
            };
            if !preferences::set(key, (!enabled) as u32) {
                return 0;
            }
            STATE.with_borrow_mut(|s| {
                if let Some(tools) = s.tools.as_mut() {
                    tools.dismiss(host);
                }
            });
        }
        LONG_DIRECTION => {
            let horizontal = preferences::get("LongCaptureHorizontal") == Some(1);
            if !preferences::set("LongCaptureHorizontal", (!horizontal) as u32) {
                return 0;
            }
        }
        cmd if cmd & 255 == REGION_DELAY
            && cmd >> 8 <= 65535
            && !STATE.with_borrow(|s| s.game_mode) =>
        {
            surface::region(host, cmd);
        }
        TOOLBAR_GET => return tools::toolbar_settings(host, None),
        c if c & !0xffff_ffff == TOOLBAR_SET => {
            return tools::toolbar_settings(host, Some(c as u32));
        }
        c if c >= SHORTCUT_GET => return tools::shortcut_request(host, c),
        HIDE_HOME_ON | HIDE_HOME_OFF => {
            // The tray can change this preference between page refreshes.
            // Apply the state the user requested, even if the page was stale.
            if STATE.with_borrow(|s| s.include_home) != (command == HIDE_HOME_OFF) {
                preferences::capture_option(INCLUDE_HOME);
            }
        }
        INCLUDE_HOME..=FAST_SAVE => preferences::capture_option(command),
        REGION_FOCUS if !STATE.with_borrow(|s| s.game_mode) => {
            surface::modes::focus_from_home(host, window);
        }
        REGION_TODO => {
            if unsafe { GetForegroundWindow() } != window
                || STATE.with_borrow(|s| s.game_mode || s.setup_guard.is_some() || s.change.is_some())
            {
                return 0;
            }
            surface::region(host, command);
        }
        CAPTURE
        | FULL_SCREEN_DRAW
        | REGION_PIN..=REGION_SAVE_AS
        | REGION_TABLE
        | REGION_TRANSLATE
        | REGION_IMAGE_TRANSLATE
        | REGION_QR
        | REGION_LONG
        | REGION_FULL
            if !STATE.with_borrow(|s| s.game_mode) =>
        {
            surface::region(host, command);
        }
        CLIPBOARD | SCREENSHOT_KEY | SELECTION_KEY | CLIPBOARD_KEY | AUTO_SELECTION => {
            tools::action(host, command, None)
        }
        LOCAL_SEARCH if !STATE.with_borrow(|s| s.game_mode) => {
            crate::local_search::open(host);
        }
        TODO_QUICK if !STATE.with_borrow(|s| s.game_mode) => {
            if unsafe { GetForegroundWindow() } != window || !crate::todo::runtime::open_quick(window) {
                return 0;
            }
        }
        c if c & 0xff == RECORD_START && c >> 8 != 0 => {
            return crate::recording::start_display((c >> 8) as isize).is_ok() as isize;
        }
        RECORD_TOGGLE => {
            crate::recording::toggle();
            return 1;
        }
        RECORD_SHOW_BAR => {
            return crate::recording::show_bar() as isize;
        }
        RECORD_RECOVER => return crate::recording::begin_recovery() as isize,
        RECORD_RECOVERY_STATUS => return crate::recording::recovery_status() as isize,
        RECORD_STOP => {
            crate::recording::stop();
            return 1;
        }
        RECORD_REGION if !STATE.with_borrow(|s| s.game_mode) => {
            if crate::recording::status().active() {
                return 0;
            }
            crate::surface::region(host, CAPTURE);
            return 1;
        }
        RECORD_TOGGLE_PAUSE | RECORD_PAUSE | RECORD_RESUME => {
            match command {
                RECORD_PAUSE => crate::recording::pause(),
                RECORD_RESUME => crate::recording::resume(),
                _ => crate::recording::toggle_pause(),
            }
            return crate::recording::packed_status() as isize;
        }
        RECORD_STATUS => {
            return crate::recording::packed_status() as isize;
        }
        _ => return 0,
    }
    STATE.with_borrow(|s| {
        s.tools.as_ref().map_or(0, |t| {
            let states = t.bindings(s.hotkey)
                | ((s.game_mode as isize) << 7)
                | ((s.include_home as isize) << 13)
                | ((!s.hide_picker as isize) << 14)
                | ((s.fast_save as isize) << 15)
                | ((clipboard_options() as isize) << 16)
                | ((clipboard_fallback() as isize) << 21)
                | ((winc_ocr() as isize) << 24)
                | ((s.instant_capture as isize) * TRAY_INSTANT_STATE as isize)
                | s.registration.status(s.show_tray) as isize
                | (((preferences::get("LongCaptureHorizontal") == Some(1)) as isize) << 22);
            if command == snapshot::COMMAND_ID {
                snapshot::publish(t, s.game_mode, states as usize)
            } else {
                states
            }
        })
    })
}

thread_local! {
    static HOME_WINDOW: std::cell::Cell<HWND> = const { std::cell::Cell::new(null_mut()) };
}

fn owns_window(window: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) != 0 && owns(pid) }
}

pub(super) fn excluded_from_capture(pid: u32) -> bool {
    owns(pid) && !STATE.with_borrow(|s| s.include_home)
}

fn home_window() -> Option<HWND> {
    let cached = HOME_WINDOW.get();
    if !cached.is_null() && owns_window(cached) && capture::registered(cached) {
        return Some(cached);
    }
    // A hotkey may arrive while the root view is still being constructed.
    // Only consider GPUI windows in our own live child, never title matches.
    unsafe {
        let mut window = null_mut();
        let mut opening = None;
        loop {
            window = FindWindowExW(null_mut(), window, w!("Zed::Window"), null_mut());
            if window.is_null() {
                return opening;
            }
            if owns_window(window) {
                if capture::registered(window) {
                    HOME_WINDOW.set(window);
                    return Some(window);
                }
                if IsWindowVisible(window) != 0 && IsIconic(window) == 0 {
                    opening = Some(window);
                }
            }
        }
    }
}

pub(super) fn notify_ocr() {
    if let Some(hwnd) = home_window() {
        unsafe { PostMessageW(hwnd, OCR_STATE_CHANGED, 0, 0); }
    }
}

pub(super) fn notify_recording() {
    // A hint to an existing home window only. Do not launch a UI or find
    // other windows while the host is presenting its recording controls.
    let hwnd = HOME_WINDOW.get();
    if !hwnd.is_null() && owns_window(hwnd) {
        unsafe { PostMessageW(hwnd, RECORD_STATE_CHANGED, 0, 0); }
    }
}

pub(super) fn notify_tray() {
    let hwnd = HOME_WINDOW.get();
    if !hwnd.is_null() && owns_window(hwnd) {
        unsafe { PostMessageW(hwnd, TRAY_STATE_CHANGED, 0, 0); }
    }
}

pub(super) fn notify_proxy() {
    if let Some(hwnd) = home_window() {
        unsafe { PostMessageW(hwnd, crate::proxy::CHANGED, 0, 0); }
    }
}
