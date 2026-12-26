//! Native entry points for the single tray owner and its transient task editors.
//! No title, text, URL, path or reminder payload belongs on the command line.
use super::Reference;
use crate::{STATE, UiChild, tools};
use platform_win::session;
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    fs::File,
    io::{self, Read, Write},
    ptr::null_mut,
    sync::Mutex,
};
use windows_sys::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
use zeroize::Zeroizing;

mod exchange;
pub(crate) mod reminders;
mod watch;
mod widget;
pub(crate) use exchange::{REQUEST, TAKE, claim, receive};
pub use exchange::{locate, panel_import, quick, restore_previous, take_reminders, widget};
pub use watch::{Watch, watch};
pub use widget::WidgetOptions;

/// Already chosen text only. Opening a preview never creates a task.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transfer {
    pub text: String,
    pub source: String,
    pub original: String,
    pub reference: Option<Reference>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Launch {
    Quick { previous: usize },
    Import(Transfer),
    Widget,
}

pub const PRESENT: u32 = WM_APP + 154;
pub(crate) const CHANGED: u32 = WM_APP + 155;
pub(crate) const FAILED: u32 = WM_APP + 156;

const BAD_TEXT: &str = "转为待办的文字为空或超过长度限制";
const UNAVAILABLE: &str = "无法打开待办窗口，请稍后重试";
const MAGIC: &[u8; 4] = b"HLT1";
// JSON can escape a single UTF-16 code unit as six ASCII characters.
const FRAME: usize = 512 * 1024;
const EDITOR_LIMIT: usize = 8;

impl Transfer {
    fn valid(&self) -> bool {
        let fits =
            |value: &str, limit| !value.contains('\0') && value.encode_utf16().count() <= limit;
        !self.text.trim().is_empty()
            && fits(&self.text, 32_768)
            && fits(&self.source, 32)
            && !self.source.chars().any(char::is_control)
            && fits(&self.original, 4096)
            && self.reference.as_ref().is_none_or(|r| {
                fits(&r.kind, 32)
                    && !r.kind.chars().any(char::is_control)
                    && fits(&r.target, 32_768)
            })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Quick,
    Import,
    Widget,
}

impl Launch {
    fn kind(&self) -> Kind {
        match self {
            Launch::Quick { .. } => Kind::Quick,
            Launch::Import(_) => Kind::Import,
            Launch::Widget => Kind::Widget,
        }
    }

    fn valid(&self) -> bool {
        !matches!(self, Self::Import(transfer) if !transfer.valid())
    }
}

fn decode(input: &mut impl Read) -> io::Result<Launch> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let mut header = [0; 4];
    input.read_exact(&mut header)?;
    if &header != MAGIC {
        return Err(invalid());
    }
    let mut data = Zeroizing::new(Vec::new());
    input.take((FRAME + 1) as u64).read_to_end(&mut data)?;
    if data.len() > FRAME {
        return Err(invalid());
    }
    let launch: Launch = serde_json::from_slice(&data).map_err(|_| invalid())?;
    launch.valid().then_some(launch).ok_or_else(invalid)
}

static RECEIPT: Mutex<Option<File>> = Mutex::new(None);

fn prepare<W>(
    mut input: impl Read,
    output: W,
    receipt: &Mutex<Option<W>>,
) -> Result<Launch, &'static str> {
    let launch = decode(&mut input).map_err(|_| UNAVAILABLE)?;
    let mut slot = receipt.lock().map_err(|_| UNAVAILABLE)?;
    if slot.is_some() {
        return Err(UNAVAILABLE);
    }
    *slot = Some(output);
    Ok(launch)
}

/// A command-line flag alone cannot launch an editor with arbitrary stdin.
pub fn read_launch() -> Result<Launch, &'static str> {
    let (input, output) = session::host_channel().map_err(|_| UNAVAILABLE)?;
    prepare(input, output, &RECEIPT)
}

fn acknowledge<W: Write>(receipt: &Mutex<Option<W>>) -> io::Result<()> {
    let mut output = receipt
        .lock()
        .map_err(|_| io::ErrorKind::BrokenPipe)?
        .take()
        .ok_or(io::ErrorKind::NotConnected)?;
    output.write_all(MAGIC)?;
    output.flush()
}

/// Call from the GPUI ready callback, once the editor window actually exists.
pub fn ready() -> io::Result<()> {
    acknowledge(&RECEIPT)
}

thread_local! {
    static EDITORS: RefCell<Vec<(Kind, UiChild)>> = const { RefCell::new(Vec::new()) };
}

fn current(kind: Kind) -> Result<Option<u32>, &'static str> {
    EDITORS.with_borrow_mut(|editors| {
        editors.retain(|(_, child)| !child.exited());
        if kind != Kind::Import
            && let Some((_, child)) = editors.iter().find(|(role, _)| *role == kind)
        {
            return Ok(Some(child.id()));
        }
        if editors.len() >= EDITOR_LIMIT {
            return Err("已打开多个待办窗口，请先关闭部分窗口");
        }
        Ok(None)
    })
}

fn present(pid: u32) {
    unsafe {
        AllowSetForegroundWindow(pid);
        // A second trigger during startup must not create a duplicate editor.
        if let Some(panel) = platform_win::draft::editor_window(pid) {
            if IsIconic(panel) != 0 {
                ShowWindowAsync(panel, SW_RESTORE);
            }
            PostMessageW(panel, PRESENT, 0, 0);
            SetForegroundWindow(panel);
        }
    }
}

fn launch(action: Launch) -> Result<(), &'static str> {
    let kind = action.kind();
    if !action.valid() {
        return Err(BAD_TEXT);
    }
    let host = STATE
        .with(|state| {
            let s = state.try_borrow().ok()?;
            (s.tools.is_some()
                && s.change.is_none()
                && s.setup_guard.is_none()
                && (!s.game_mode || kind != Kind::Quick))
                .then_some(s.icon.hWnd as usize)
        })
        .ok_or(UNAVAILABLE)?;
    if let Some(pid) = current(kind)? {
        exchange::remember(pid, &action);
        present(pid);
        return Ok(());
    }
    let data = Zeroizing::new(serde_json::to_vec(&action).map_err(|_| BAD_TEXT)?);
    if data.len() > FRAME {
        return Err(BAD_TEXT);
    }
    let program = std::env::current_exe()
        .map_err(|_| UNAVAILABLE)?
        .with_file_name("highlighter-native.exe");
    let mut child = UiChild::spawn(&program, &["--todo-ui"], true).map_err(|_| UNAVAILABLE)?;
    let mut input = child.stdin.take().ok_or(UNAVAILABLE)?;
    let mut output = child.stdout.take().ok_or(UNAVAILABLE)?;
    unsafe { AllowSetForegroundWindow(child.id()) };
    // Startup may still be loading GPUI. No write or receipt can block the host.
    std::thread::Builder::new()
        .name("todo-handoff".into())
        .spawn(move || {
            let sent = input.write_all(MAGIC).and_then(|_| input.write_all(&data));
            drop(data);
            drop(input);
            let mut ack = [0; 4];
            if sent.is_err() || output.read_exact(&mut ack).is_err() || &ack != MAGIC {
                unsafe { PostMessageW(host as HWND, FAILED, 0, 0) };
            }
        })
        .map_err(|_| UNAVAILABLE)?;
    exchange::remember(child.id(), &action);
    EDITORS.with_borrow_mut(|editors| editors.push((kind, child)));
    Ok(())
}

/// Only call from the host thread after validating the selection or OCR source.
pub fn request_import(transfer: Transfer) -> Result<(), &'static str> {
    launch(Launch::Import(transfer))
}

pub(crate) fn open_quick(previous: HWND) -> bool {
    if let Err(reason) = launch(Launch::Quick {
        previous: previous as usize,
    }) {
        tools::surface_notice(reason);
        return false;
    }
    true
}

pub(crate) fn editors() -> Option<Vec<u32>> {
    EDITORS.with(|editors| {
        Some(
            editors
                .try_borrow()
                .ok()?
                .iter()
                .filter_map(|(_, child)| (!child.exited()).then_some(child.id()))
                .collect(),
        )
    })
}

pub(crate) fn shutdown() {
    crate::close_children(EDITORS.take().into_iter().map(|(_, child)| child).collect());
}

/// A wake is a hint only. The host always reads its own store and clock.
pub fn changed() {
    #[cfg(not(test))]
    unsafe {
        // The receipt transaction already returns the next deadline.
        if reminders::acknowledging() {
            return;
        }
        let host = FindWindowW(platform_win::HOST, null_mut());
        if !host.is_null() {
            PostMessageW(host, CHANGED, 0, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_open_window_acknowledges_a_valid_handoff_once() {
        let slot = Mutex::new(None);
        let mut bytes = MAGIC.to_vec();
        bytes.extend(serde_json::to_vec(&Launch::Widget).unwrap());
        assert!(prepare(&bytes[..4], Vec::new(), &slot).is_err());
        assert!(acknowledge(&slot).is_err());
        assert!(prepare(&bytes[..], Vec::new(), &slot).unwrap() == Launch::Widget);
        assert!(slot.lock().unwrap().as_ref().unwrap().is_empty());
        assert!(prepare(&bytes[..], Vec::new(), &slot).is_err());
        acknowledge(&slot).unwrap();
        assert!(acknowledge(&slot).is_err());
        let (mut reader, writer) = io::pipe().unwrap();
        let slot = Mutex::new(Some(writer));
        acknowledge(&slot).unwrap();
        let mut output = Vec::new();
        reader.read_to_end(&mut output).unwrap();
        assert_eq!(output, MAGIC);
    }

    #[test]
    fn editor_handoff_needs_its_own_complete_bounded_frame() {
        let launch = Launch::Import(Transfer {
            text: "确认问题\n修复\n回归验证 📌".into(),
            source: "截图识字".into(),
            ..Default::default()
        });
        let mut bytes = MAGIC.to_vec();
        bytes.extend(serde_json::to_vec(&launch).unwrap());
        assert!(decode(&mut bytes.as_slice()).unwrap() == launch);
        assert!(decode(&mut &bytes[..bytes.len() - 1]).is_err());
        bytes[0] ^= 1;
        assert!(decode(&mut bytes.as_slice()).is_err());
        bytes[0] ^= 1;
        bytes.resize(FRAME + MAGIC.len() + 1, b' ');
        assert!(decode(&mut bytes.as_slice()).is_err());
    }

    #[test]
    fn imports_reject_empty_overlong_and_nul_containing_text() {
        for text in ["", " \t\n", "abc\0def"] {
            assert!(
                !Transfer {
                    text: text.into(),
                    ..Default::default()
                }
                .valid()
            );
        }
        let mut request = Transfer {
            text: "📝".repeat(16_384),
            ..Default::default()
        };
        assert!(request.valid());
        request.text.push('!');
        assert!(!request.valid());
        request.text = "正常".into();
        request.reference = Some(Reference {
            kind: "录屏标记".into(),
            target: "a\0b".into(),
            offset_ms: Some(0),
        });
        assert!(!request.valid());
    }
}
