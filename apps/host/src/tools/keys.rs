use super::*;
use crate::home::{self, KEY_COMMANDS, SHORTCUT_GET, SHORTCUT_SET};
use crate::preferences;

const N: usize = KEY_COMMANDS.len();
const IDS: [i32; N] = [
    KEY,
    SELECTION_ID,
    CLIPBOARD_ID,
    61,
    62,
    63,
    64,
    65,
    66,
    67,
    68,
    69,
    70,
    71,
    72,
    75,
    78,
    79,
    80,
    81,
    82,
    83,
    84,
    85,
    86,
    87,
    88,
];
const LOCAL_SEARCH_CHORD: u32 = ((VK_F as u32) << 16) | MOD_ALT;
fn default_chord(i: usize) -> u32 {
    if home::KEY_COMMANDS[i] == home::LOCAL_SEARCH {
        return LOCAL_SEARCH_CHORD;
    }
    match i {
        0 => (VK_F1 as u32) << 16,
        1 => ((VK_F8 as u32) << 16) | MODS,
        2 => ((VK_F9 as u32) << 16) | MODS,
        _ => 0,
    }
}

#[derive(Default)]
pub(super) struct Keys {
    values: [u32; N],
    registered: [bool; N],
    failed_save: bool,
    recording: bool,
}
fn name(i: usize) -> String {
    format!("Shortcut.{}", KEY_COMMANDS[i])
}

impl Keys {
    fn answer(&self, index: usize, game_mode: bool) -> usize {
        let key = self.values[index];
        let conflict = key != 0 && !self.registered[index] && !game_mode;
        key as usize | ((conflict as usize) << 32) | (1 << 33) | ((self.failed_save as usize) << 34)
    }

    fn state(&self, i: usize) -> Option<bool> {
        (self.values[i] != 0).then_some(self.registered[i])
    }
    fn release(&mut self, hwnd: HWND, i: usize) -> bool {
        if self.registered[i] {
            unsafe {
                SetLastError(ERROR_SUCCESS);
                if UnregisterHotKey(hwnd, IDS[i]) == 0
                    && GetLastError() != ERROR_HOTKEY_NOT_REGISTERED
                {
                    return false;
                }
            }
            self.registered[i] = false;
        }
        true
    }
    fn register(&mut self, hwnd: HWND, i: usize) {
        let value = self.values[i];
        if value != 0 && !self.registered[i] {
            self.registered[i] = unsafe {
                RegisterHotKey(hwnd, IDS[i], (value & 15) | MOD_NOREPEAT, value >> 16) != 0
            };
        }
    }
    pub(super) fn pause(&mut self, hwnd: HWND) {
        for i in 0..N {
            self.release(hwnd, i);
        }
    }
    pub(super) fn resume(&mut self, hwnd: HWND) {
        self.recording = false;
        for i in 0..N {
            self.register(hwnd, i);
        }
    }
}

impl Tools {
    pub(crate) fn home_bindings(&self, game_mode: bool) -> (u32, [usize; N]) {
        (self.actions.encode(), std::array::from_fn(|i| self.keys.answer(i, game_mode)))
    }

    pub(super) fn sync(&mut self, hotkey: &mut Option<bool>) {
        *hotkey = self.keys.state(0);
        self.selection = self.keys.state(1);
        self.clipboard_key = self.keys.state(2);
    }
    pub(super) fn toggle_key(
        &mut self,
        hwnd: HWND,
        i: usize,
        hotkey: &mut Option<bool>,
    ) -> Option<&'static str> {
        let code = if self.keys.registered[i] {
            0
        } else if self.keys.values[i] == 0 {
            default_chord(i)
        } else {
            self.keys.values[i]
        };
        self.change_key(hwnd, i, code, hotkey)
    }
    fn change_key(
        &mut self,
        hwnd: HWND,
        i: usize,
        code: u32,
        hotkey: &mut Option<bool>,
    ) -> Option<&'static str> {
        if !self.keys.release(hwnd, i) {
            return Some("无法释放原快捷键");
        }
        self.keys.values[i] = code;
        self.keys.register(hwnd, i);
        self.sync(hotkey);
        if i == 1 && !self.selection_enabled() {
            self.dismiss(hwnd);
        }
        self.keys.failed_save = !preferences::set(&name(i), code);
        if self.keys.failed_save {
            Some("快捷键仅本次有效")
        } else if code != 0 && !self.keys.registered[i] {
            Some("快捷键冲突或不可用")
        } else {
            None
        }
    }
}

pub(crate) fn restore(hwnd: HWND, options: u32) {
    STATE.with_borrow_mut(|s| {
        let Some(t) = s.tools.as_mut() else { return };
        t.keys.values = std::array::from_fn(|i| {
            preferences::get(&name(i))
                .filter(|code| home::valid_chord(*code))
                .unwrap_or_else(|| {
                    if i == 0 && s.hotkey.is_some() {
                        default_chord(0)
                    } else if home::KEY_COMMANDS[i] == home::LOCAL_SEARCH {
                        LOCAL_SEARCH_CHORD
                    } else {
                        0
                    }
                })
        });
        if s.hotkey == Some(true) {
            unsafe {
                UnregisterHotKey(hwnd, KEY);
            }
        }
        t.keys.resume(hwnd);
        t.sync(&mut s.hotkey);
        t.actions = preferences::get("ToolbarLayout")
            .and_then(ToolbarSettings::decode)
            .unwrap_or_else(|| {
                ToolbarSettings::from_legacy(
                    options & 2048 != 0,
                    options & 4096 != 0,
                    ((options >> 9) & 3) as u8,
                )
            });
        t.custom = crate::ai::custom_buttons(t.actions);
        t.automatic.configure(hwnd, options & 256 != 0);
    });
}
pub(crate) fn request(hwnd: HWND, command: usize) -> isize {
    let index = command & 255;
    if index >= N {
        return 0;
    }
    STATE.with_borrow_mut(|s| {
        let Some(t) = s.tools.as_mut() else { return 0 };
        let op = command & (!0usize << 40);
        if op == SHORTCUT_SET && !s.game_mode {
            let code = (command >> 8) as u32;
            if !home::valid_chord(code) {
                return 0;
            }
            t.notice = t.change_key(hwnd, index, code, &mut s.hotkey);
        } else if op != SHORTCUT_GET {
            return 0;
        }
        t.keys.answer(index, s.game_mode) as isize
    })
}
pub(crate) fn recording(hwnd: HWND, enabled: bool) {
    STATE.with_borrow_mut(|s| {
        let Some(t) = s.tools.as_mut() else { return };
        if enabled == t.keys.recording || s.game_mode {
            return;
        }
        t.keys.recording = enabled;
        if enabled {
            t.keys.pause(hwnd);
        } else {
            t.keys.resume(hwnd);
            t.sync(&mut s.hotkey);
        }
    });
}

fn pressed(lp: isize) -> bool {
    let key = ((lp as u32) >> 16) as i32;
    unsafe { GetAsyncKeyState(key) < 0 }
}

pub(crate) fn handle(hwnd: HWND, id: usize, lp: isize) {
    let command = STATE.with_borrow(|state| {
        let keys = &state.tools.as_ref()?.keys;
        if keys.recording {
            return None;
        }
        let index = IDS.iter().position(|v| *v as usize == id)?;
        (keys.registered[index] && (lp as u32 & !MOD_NOREPEAT) == keys.values[index])
            .then_some(KEY_COMMANDS[index])
    });
    match command {
        Some(SELECTION_KEY) => show_selection(Target::current()),
        Some(CLIPBOARD) => open_clipboard(None),
        Some(home::OPEN_GALLERY) => home::open_route(hwnd, home::OPEN_GALLERY),
        Some(home::LOCAL_SEARCH) if !STATE.with_borrow(|s| s.game_mode) => {
            crate::local_search::open(hwnd);
        }
        Some(home::TOGGLE_PROXY) => {
            if pressed(lp) {
                crate::proxy::from_host(crate::proxy::Action::Toggle);
            }
        }
        Some(home::RECORD_TOGGLE) => {
            if pressed(lp) {
                crate::recording::toggle();
            }
        }
        Some(home::RECORD_TOGGLE_PAUSE) => {
            if pressed(lp) {
                crate::recording::toggle_pause();
            }
        }
        Some(
            command @ (home::PIN_LOCAL
                | home::OPEN_PICTURES
                | home::EXIT_THROUGH
                | home::TOGGLE_PINS),
        ) => home::picture_action(hwnd, command),
        Some(home::EXPLAIN_CLIPBOARD) => {
            // This action can send text to the configured provider. Ignore a
            // stale or posted shortcut when the trigger key is no longer down.
            let key = ((lp as u32) >> 16) as i32;
            if unsafe { GetAsyncKeyState(key) } >= 0 {
                return;
            }
            let sequence =
                unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() };
            relay::explain_clipboard(hwnd, sequence);
        }
        Some(home::REGION_IMAGE_TRANSLATE) if !pressed(lp) => {}
        Some(command) => surface::region(hwnd, command),
        None => {}
    }
}
