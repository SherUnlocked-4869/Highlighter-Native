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
    89,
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
    failed_save: [bool; N],
    recording: bool,
}
fn name(i: usize) -> String {
    format!("Shortcut.{}", KEY_COMMANDS[i])
}

impl Keys {
    fn answer(&self, index: usize, game_mode: bool) -> usize {
        let key = self.values[index];
        let conflict = key != 0 && !self.registered[index] && !game_mode;
        key as usize
            | ((conflict as usize) << 32)
            | (1 << 33)
            | ((self.failed_save[index] as usize) << 34)
    }

    fn state(&self, i: usize) -> Option<bool> {
        (self.values[i] != 0).then_some(self.registered[i])
    }
    fn command(&self, id: usize, lp: isize) -> Option<usize> {
        if self.recording {
            return None;
        }
        let index = IDS.iter().position(|v| *v as usize == id)?;
        let chord = u32::try_from(lp).ok()? & !MOD_NOREPEAT;
        (self.registered[index] && chord == self.values[index]).then_some(KEY_COMMANDS[index])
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
    // Register first, persist last. Never write the failed chord. While a key
    // is being recorded the UI has temporarily suspended all registrations.
    fn replace(
        &mut self,
        i: usize,
        code: u32,
        mut release: impl FnMut(&mut Self) -> bool,
        mut register: impl FnMut(&mut Self),
        persist: impl FnOnce(u32) -> bool,
    ) -> Option<&'static str> {
        let old = self.values[i];
        // A conflicting action may itself be temporarily unregistered.
        // Do not give its saved chord to another action on the next restart.
        if code != 0 && code != old && self.values.contains(&code) {
            return Some("新快捷键不可用，已保留原设置");
        }
        if code != old && !release(self) {
            return Some("无法释放原快捷键");
        }
        self.values[i] = code;
        if code != 0 && !self.registered[i] {
            register(self);
            if !self.registered[i] {
                self.values[i] = old;
                if old != 0 && code != old {
                    register(self);
                }
                return Some(if old != 0 && !self.registered[i] {
                    "原快捷键无法恢复，请重新录入"
                } else {
                    "新快捷键不可用，已保留原设置"
                });
            }
        }
        self.failed_save[i] = !persist(code);
        self.failed_save[i].then_some("快捷键仅本次有效")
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
        (
            self.actions.encode(),
            std::array::from_fn(|i| self.keys.answer(i, game_mode)),
        )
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
        let result = self.keys.replace(
            i,
            code,
            |keys| keys.release(hwnd, i),
            |keys| keys.register(hwnd, i),
            |value| preferences::set(&name(i), value),
        );
        self.sync(hotkey);
        if i == 1 && !self.selection_enabled() {
            self.dismiss(hwnd);
        }
        result
    }
}

pub(crate) fn restore(hwnd: HWND, options: u32) {
    STATE.with_borrow_mut(|s| {
        let Some(t) = s.tools.as_mut() else { return };
        t.keys.values = std::array::from_fn(|i| {
            preferences::get(&name(i))
                .filter(|code| home::valid_shortcut(KEY_COMMANDS[i], *code))
                .unwrap_or_else(|| {
                    if i == 0 && s.hotkey.is_some() {
                        default_chord(0)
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
        t.selection_rules.replace(home::manual::List::load().ok());
        t.automatic.configure(hwnd, options & 256 != 0);
    });
}
pub(crate) fn request(hwnd: HWND, command: usize) -> isize {
    let index = command & 255;
    if index >= N {
        return 0;
    }
    let answer = STATE.with_borrow_mut(|s| {
        let Some(t) = s.tools.as_mut() else { return 0 };
        let op = command & (!0usize << 40);
        if op == SHORTCUT_SET && !s.game_mode && !t.keys.recording {
            let code = (command >> 8) as u32;
            if !home::valid_shortcut(KEY_COMMANDS[index], code) {
                return 0;
            }
            t.notice = t.change_key(hwnd, index, code, &mut s.hotkey);
            if t.keys.values[index] != code {
                return (t.keys.answer(index, false) | home::SHORTCUT_REJECTED) as isize;
            }
        } else if op != SHORTCUT_GET {
            return 0;
        }
        t.keys.answer(index, s.game_mode) as isize
    });
    if answer != 0 && command & (!0usize << 40) == SHORTCUT_SET {
        crate::refresh_tip();
    }
    answer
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
    if !enabled {
        crate::refresh_tip();
    }
}

fn pressed(lp: isize) -> bool {
    let key = ((lp as u32) >> 16) as i32;
    unsafe { GetAsyncKeyState(key) < 0 }
}

pub(crate) fn handle(hwnd: HWND, id: usize, lp: isize) {
    let command = STATE.with_borrow(|state| state.tools.as_ref()?.keys.command(id, lp));
    match command {
        Some(SELECTION_KEY) => show_selection(Target::current()),
        Some(CLIPBOARD) => open_clipboard(None),
        Some(home::OPEN_GALLERY) => home::open_route(hwnd, home::OPEN_GALLERY),
        Some(home::LOCAL_SEARCH) if !STATE.with_borrow(|s| s.game_mode) => {
            crate::local_search::open(hwnd);
        }
        Some(home::TODO_QUICK) => {
            if !STATE.with_borrow(|s| s.game_mode) {
                crate::todo::runtime::open_quick(unsafe { GetForegroundWindow() });
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_change_only_commits_effective_combinations() {
        let mut keys = Keys::default();
        let old = default_chord(0);
        let new = (VK_F2 as u32) << 16;
        let release = |k: &mut Keys| {
            k.registered[0] = false;
            true
        };
        for (previous, recovered) in [(old, true), (old, false), (0, false)] {
            keys.values[0] = previous;
            keys.registered[0] = previous != 0;
            let result = keys.replace(
                0,
                new,
                release,
                |k| {
                    k.registered[0] = k.values[0] == old && recovered;
                },
                |_| panic!("must not persist a conflict"),
            );
            assert!(result.is_some());
            assert_eq!(keys.values[0], previous);
            assert_eq!(keys.registered[0], recovered);
            assert_eq!(
                keys.answer(0, false) & (1 << 32) != 0,
                previous != 0 && !recovered
            );
        }
        assert_eq!(
            keys.replace(0, new, release, |k| k.registered[0] = true, |v| v == new),
            None
        );
        assert_eq!(keys.state(0), Some(true));
        assert!(
            keys.replace(0, old, |_| false, |_| panic!(), |_| panic!())
                .is_some()
        );
        assert_eq!(keys.values[0], new);
        assert!(
            keys.replace(0, 0, release, |_| panic!(), |_| false)
                .is_some()
        );
        assert_eq!(keys.state(0), None);
        assert_ne!(keys.answer(0, false) & (1 << 34), 0);
        assert_eq!(keys.answer(1, false) & (1 << 34), 0);
        assert_eq!(keys.replace(0, 0, release, |_| panic!(), |v| v == 0), None);
    }

    #[test]
    fn quick_todo_is_opt_in_and_keeps_the_home_search_chord_local() {
        let i = KEY_COMMANDS
            .iter()
            .position(|&c| c == home::TODO_QUICK)
            .unwrap();
        assert!(!KEY_COMMANDS.contains(&home::REGION_TODO));
        assert!(
            !home::REGION_ACTIONS
                .iter()
                .any(|&(c, _)| c == home::REGION_TODO)
        );
        assert_eq!(default_chord(i), 0);
        assert!(home::valid_shortcut(home::TODO_QUICK, 0));
        let search = ((VK_K as u32) << 16) | MOD_CONTROL;
        assert!(!home::valid_shortcut(home::TODO_QUICK, search));
        assert!(home::valid_shortcut(home::TODO_QUICK, search | MOD_ALT));
        for (pos, &id) in IDS.iter().enumerate() {
            assert!(!IDS[..pos].contains(&id));
            assert!(!KEY_COMMANDS[..pos].contains(&KEY_COMMANDS[pos]));
        }
    }

    #[test]
    fn quick_todo_rejects_a_suspended_binding_and_stale_hotkey_events() {
        let i = KEY_COMMANDS
            .iter()
            .position(|&c| c == home::TODO_QUICK)
            .unwrap();
        let id = IDS[i] as usize;
        let old = ((VK_K as u32) << 16) | MOD_CONTROL | MOD_ALT;
        let mut keys = Keys::default();
        keys.values[0] = default_chord(0);
        keys.values[i] = old;
        keys.registered[i] = true;
        let conflict = keys.replace(
            i,
            default_chord(0),
            |_| panic!("must not release a good key"),
            |_| panic!("must not claim another action's chord"),
            |_| panic!("must not persist a duplicate"),
        );
        assert!(conflict.is_some());
        assert_eq!(
            keys.command(id, (old | MOD_NOREPEAT) as isize),
            Some(home::TODO_QUICK)
        );
        assert_eq!(keys.command(id, default_chord(0) as isize), None);
        assert_eq!(keys.command(id, old as isize | (1 << 40)), None);
        keys.recording = true;
        assert_eq!(keys.command(id, old as isize), None);
        keys.recording = false;
        keys.registered[i] = false;
        assert_eq!(keys.command(id, old as isize), None);
        assert_eq!(keys.answer(i, true) & (1 << 32), 0);
        assert_ne!(keys.answer(i, false) & (1 << 32), 0);
    }

    #[test]
    fn legacy_search_binding_is_migrated_by_setup_only() {
        let setup = include_str!("../../../../tools/setup/HighlighterNative.nsi");
        assert!(setup.contains(&format!(
            r#""Shortcut.{}" 0x{LOCAL_SEARCH_CHORD:08X}"#,
            home::LOCAL_SEARCH
        )));
        assert!(setup.contains("$OldVersion == \"0.9.3\""));
        assert!(home::valid_chord(LOCAL_SEARCH_CHORD));
    }
}
