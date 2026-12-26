//! Single-flight transfers on the two private handles inherited from UiChild.
//! A broken exchange invalidates the link. Never replay a possibly stored item.
pub mod document;
pub mod regions;
use crate::selection::Tool;
use std::{
    fs::File,
    io::{self, Read, Write},
    os::windows::{ffi::OsStringExt, io::BorrowedHandle},
    path::PathBuf,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
    System::{Console::*, Pipes::GetNamedPipeServerProcessId, Threading::*},
    UI::WindowsAndMessaging::AllowSetForegroundWindow,
};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Text = 1,
    Panel = 2,
    Answer = 3,
}

pub type ToolbarButton = (Tool, String, usize);
// Slots 0..12 remain available to custom actions. This wire ID is not a
// custom answer ID and never carries a user-defined label.
const IMAGE_BUTTON: u8 = 12;
const TODO_BUTTON: u8 = IMAGE_BUTTON + 1;
const MAX_BUTTONS: u8 = TODO_BUTTON + 1;
mod winc;
pub use winc::WincMask;

// Flags are delivered on the private host pipe. A window message can veto
// a pending request but cannot turn either fallback on. Old headers default
// to no OCR. Old readers reject a header with the new bit as an invalid count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelectionFallbacks {
    pub clipboard: bool,
    pub winc: bool,
}

impl SelectionFallbacks {
    fn header(self, count: u8) -> u8 {
        count | ((self.clipboard as u8) << 7) | ((self.winc as u8) << 6)
    }

    fn parse(header: u8) -> Option<(u8, Self)> {
        let count = header & 63;
        (count <= MAX_BUTTONS).then_some((
            count,
            Self {
                clipboard: header & 128 != 0,
                winc: header & 64 != 0,
            },
        ))
    }
}

#[test]
fn selection_fallback_flags_are_independent_and_counts_remain_bounded() {
    for header in 0..=u8::MAX {
        let Some((count, flags)) = SelectionFallbacks::parse(header) else {
            assert!(header & 63 > MAX_BUTTONS);
            continue;
        };
        assert!(count <= MAX_BUTTONS);
        assert_eq!(flags.header(count), header);
        assert_eq!(flags.clipboard, header & 128 != 0);
        assert_eq!(flags.winc, header & 64 != 0);
    }
    assert_eq!(SelectionFallbacks::default().header(0), 0);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Ack {
    Stored = 1,
    Busy = 2,
    Rejected = 3,
}

pub enum Offer {
    Text(String),
    Dib(Dib),
    // A transient, explicit query. Never insert it into clipboard history.
    Lookup(String),
    /// A manual request to review a selection. Never forwarded to clipboard history or AI.
    Todo(String),
    Search(String),
    OpenLink(String),
    Answer(Tool, String, [i32; 4]),
    ClipboardExplanation(String, [i32; 4], u32),
    ImageTranslation(Option<[i32; 4]>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageAction {
    Recognize,
    Collect,
}

/// One validated bottom-up 32-bit BI_RGB image. The fourth byte is reserved.
/// Transfer ownership of the wire allocation directly to the decoder.
pub struct Dib {
    action: ImageAction,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Dib {
    pub fn action(&self) -> ImageAction {
        self.action
    }

    pub fn into_parts(self) -> (u32, u32, Vec<u8>) {
        (self.width, self.height, self.pixels)
    }
}

const TEXT: u8 = 1;
const DIB: u8 = 2;
const LOOKUP: u8 = 3;
const COLLECT_DIB: u8 = 4;
const SEARCH: u8 = 5;
const OPEN_LINK: u8 = 6;
const TRANSLATE: u8 = 7;
const EXPLAIN: u8 = 8;
const CUSTOM: u8 = 9;
const CUSTOM_LAST: u8 = CUSTOM + 11;
const IMAGE_TRANSLATION: u8 = CUSTOM_LAST + 1;
const CLIPBOARD_EXPLAIN: u8 = IMAGE_TRANSLATION + 1;
const TODO: u8 = CLIPBOARD_EXPLAIN + 1;
const BOUNDS: usize = 4 * size_of::<i32>();
const QUERY_UNITS: usize = 256;
const UNITS: usize = 4096;
pub const EXPLAIN_UNITS: usize = 10_000;

// Only the host-to-answer leg can carry an explicit clipboard explanation.
// Selections from the toolbar and all panel transfers keep their own limits.
fn answer_limit(kind: Kind, tag: u8) -> usize {
    if kind == Kind::Answer && tag == EXPLAIN {
        EXPLAIN_UNITS
    } else {
        UNITS
    }
}
const HEADER: usize = 40;
const MAX_DIB: usize = HEADER + 9_000_000 * 4;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn valid_text(text: &str) -> bool {
    bounded_text(text, UNITS)
}

fn bounded_text(text: &str, limit: usize) -> bool {
    text.len() <= limit * 3
        && !text.trim().is_empty()
        && !text.contains('\0')
        && text.encode_utf16().count() <= limit
}

fn valid_bounds([left, top, right, bottom]: [i32; 4]) -> bool {
    right.checked_sub(left).is_some_and(|w| w > 0) && bottom.checked_sub(top).is_some_and(|h| h > 0)
}

fn encode_bounds(bounds: [i32; 4]) -> [u8; BOUNDS] {
    let mut bytes = [0; BOUNDS];
    for (chunk, coord) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(bounds) {
        *chunk = coord.to_le_bytes();
    }
    bytes
}

fn read_bounds(input: &mut impl Read) -> io::Result<[i32; 4]> {
    let mut bytes = [0; BOUNDS];
    input.read_exact(&mut bytes)?;
    let mut bounds = [0; 4];
    for (coord, &chunk) in bounds.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *coord = i32::from_le_bytes(chunk);
    }
    valid_bounds(bounds).then_some(bounds).ok_or_else(invalid)
}

fn valid_button(label: &str, gap: usize) -> bool {
    gap <= 8
        && label.len() <= 64
        && !label.trim().is_empty()
        && label.encode_utf16().count() <= 16
        && !label.chars().any(char::is_control)
}

/// Both peers require the complete single-line query. Normalizing only at
/// the caller avoids silently searching a prefix or dropping embedded lines.
pub fn valid_lookup(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= QUERY_UNITS * 3
        && text.trim() == text
        && !text.contains(['\u{2028}', '\u{2029}'])
        && !text.chars().any(char::is_control)
        && text.encode_utf16().count() <= QUERY_UNITS
}

fn dimensions(header: &[u8; HEADER], pixel_len: usize) -> io::Result<(u32, u32)> {
    if !(4..=MAX_DIB - HEADER).contains(&pixel_len) {
        return Err(invalid());
    }
    let field = |i| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
    let size = pixel_len as u32;
    (field(0) == HEADER as u32
        && field(4).checked_mul(field(8)) == Some(size / 4)
        && size.is_multiple_of(4)
        && field(12) == (32 << 16) | 1
        && field(16) == 0
        && field(20) == size
        && header[24..HEADER] == [0; 16])
        .then(|| (field(4), field(8)))
        .ok_or_else(invalid)
}

fn pipe_creator(pipe: &impl std::os::windows::io::AsRawHandle) -> io::Result<u32> {
    let mut pid = 0;
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    (pid != 0).then_some(pid).ok_or_else(invalid)
}

#[test]
fn selection_pipes_identify_their_creator_on_both_ends() {
    let (reader, writer) = io::pipe().unwrap();
    assert_eq!(pipe_creator(&reader).unwrap(), std::process::id());
    assert_eq!(pipe_creator(&writer).unwrap(), std::process::id());
}

#[test]
fn a_one_shot_editor_can_identify_and_read_the_closed_writer() {
    let (mut reader, mut writer) = io::pipe().unwrap();
    writer.write_all(b"sample").unwrap();
    drop(writer);
    assert_eq!(pipe_creator(&reader).unwrap(), std::process::id());
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"sample");
}

// A command-line switch alone must never route a selection to a terminal,
// file, or an unrelated process's redirection pipe.
fn inherited() -> io::Result<(File, File, u32)> {
    let (input, output) = unsafe {
        let from_std = |id| -> io::Result<File> {
            let h = GetStdHandle(id);
            if h.is_null() || h == INVALID_HANDLE_VALUE || GetFileType(h) != FILE_TYPE_PIPE {
                return Err(invalid());
            }
            Ok(File::from(
                BorrowedHandle::borrow_raw(h).try_clone_to_owned()?,
            ))
        };
        (from_std(STD_INPUT_HANDLE)?, from_std(STD_OUTPUT_HANDLE)?)
    };
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    let pid = pipe_creator(&output)?;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        let read = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if read == 0 {
            return Err(invalid());
        }
    }
    let host =
        PathBuf::from(std::ffi::OsString::from_wide(&path[..len as usize])).canonicalize()?;
    let here = std::env::current_exe()?.canonicalize()?;
    if !["highlighter-host.exe", "highlighter-native.exe"]
        .iter()
        .any(|name| {
            host.parent() == here.parent()
                && host
                    .file_name()
                    .is_some_and(|file| file.eq_ignore_ascii_case(std::ffi::OsStr::new(name)))
        })
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok((input, output, pid))
}

// An owned editor cannot outlive the host job. Remember the authenticated
// owner, since the one-shot launch pipes disconnect after acknowledgement.
static HOST_OWNER: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

fn remember_owner(
    owner: &std::sync::OnceLock<u32>,
    input: &impl std::os::windows::io::AsRawHandle,
    pid: u32,
) -> io::Result<()> {
    if pipe_creator(input)? != pid || *owner.get_or_init(|| pid) != pid {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

/// Imports and maintenance requests contain private text or paths. Accept
/// both handles only from the sibling host, never a redirection or mixed pair.
pub fn host_channel() -> io::Result<(File, File)> {
    let (input, output, pid) = inherited()?;
    remember_owner(&HOST_OWNER, &input, pid)?;
    Ok((input, output))
}

/// Cache-only. Querying the server PID on a duplicate of stdin waits for
/// any synchronous read on the same pipe, potentially until the next wake.
/// A panel must authenticate both pipes before starting its reader.
pub fn host_owner() -> Option<u32> {
    HOST_OWNER.get().copied()
}

#[test]
fn owner_is_authenticated_before_the_first_wake_without_consuming_it() {
    let (mut input, mut writer) = io::pipe().unwrap();
    let owner = std::sync::OnceLock::new();
    let pid = std::process::id();
    assert!(remember_owner(&owner, &input, pid + 1).is_err());
    assert!(owner.get().is_none());
    remember_owner(&owner, &input, pid).unwrap();
    let reader = std::thread::spawn(move || {
        let mut wake = [0; 2];
        input.read_exact(&mut wake).unwrap();
        wake
    });
    assert_eq!(owner.get(), Some(&pid));
    writer.write_all(b"A1").unwrap();
    assert_eq!(reader.join().unwrap(), *b"A1");
}

pub struct SelectionAnswer {
    pub action: Tool,
    pub text: String,
    pub bounds: [i32; 4],
    pub clipboard: Option<u32>,
    pub pipe: Pipe,
}

/// The receipt acknowledges private delivery, never permission to send.
pub fn selection_answer() -> io::Result<SelectionAnswer> {
    let mut pipe = Pipe::connect(Kind::Answer)?;
    let (action, text, bounds, clipboard) = match pipe.receive()? {
        Offer::Answer(action, text, bounds) => (action, text, bounds, None),
        Offer::ClipboardExplanation(text, bounds, sequence) => (Tool::Explain, text, bounds, Some(sequence)),
        _ => return Err(invalid()),
    };
    pipe.respond(Ack::Stored)?;
    Ok(SelectionAnswer { action, text, bounds, clipboard, pipe })
}

/// Version three adds the child-local image mapping and first-frame handoff.
/// Reject mismatched installs before accepting handles or hiding the pin.
pub const PARAGRAPH_PROTOCOL: &[u8; 4] = b"HLP4";
pub const PROOFREAD_PROTOCOL: &[u8; 4] = b"HLP6";

/// Reuse the authenticated, inherited host pipes for a transient
/// paragraph editor. No path, named endpoint or text appears in argv.
pub fn paragraph_editor() -> io::Result<(File, File)> {
    review_channel(PARAGRAPH_PROTOCOL)
}

/// The proofreader can authorize sending text. Reject a normal editor
/// stream and require both inherited pipes to belong to the same host.
pub fn proofread_editor() -> io::Result<(File, File)> {
    review_channel(PROOFREAD_PROTOCOL)
}

fn review_channel(protocol: &[u8; 4]) -> io::Result<(File, File)> {
    let (mut input, output, pid) = inherited()?;
    if protocol == PROOFREAD_PROTOCOL && pipe_creator(&input)? != pid {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut header = [0; 4];
    input.read_exact(&mut header)?;
    if &header != protocol {
        return Err(invalid());
    }
    Ok((input, output))
}

/// One-shot transfer from the tray, independent of clipboard listening.
pub fn split_source() -> io::Result<(u32, u32, Vec<u8>, File)> {
    one_image(b"HLS1")
}

// Keep ordinary document/split/QR frames out of the upload route even if
// child arguments are mixed up. Only accept both pipes from the same peer.
pub const IMAGE_TRANSLATION_PROTOCOL: &[u8; 4] = b"HLI1";

pub fn image_translation_source() -> io::Result<(u32, u32, Vec<u8>, File)> {
    one_image(IMAGE_TRANSLATION_PROTOCOL)
}

fn one_image(protocol: &[u8; 4]) -> io::Result<(u32, u32, Vec<u8>, File)> {
    let (mut input, output, pid) = inherited()?;
    if protocol == IMAGE_TRANSLATION_PROTOCOL && pipe_creator(&input)? != pid {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let (w, h) = image_size(&mut input, protocol)?;
    let mut pixels = vec![0u8; w as usize * h as usize * 4];
    input.read_exact(&mut pixels)?;
    Ok((w, h, pixels, output))
}

fn source_size(input: &mut File) -> io::Result<(u32, u32)> {
    image_size(input, b"HLS1")
}

fn image_size(input: &mut impl Read, protocol: &[u8; 4]) -> io::Result<(u32, u32)> {
    let mut header = [0u8; 12];
    input.read_exact(&mut header)?;
    if &header[..4] != protocol {
        return Err(invalid());
    }
    let w = u32::from_le_bytes(header[4..8].try_into().unwrap());
    let h = u32::from_le_bytes(header[8..].try_into().unwrap());
    if w == 0 || h == 0 || w.max(h) > 65535 || u64::from(w) * u64::from(h) > 33_554_432 {
        return Err(invalid());
    }
    Ok((w, h))
}

#[test]
fn image_translation_rejects_document_frames_and_invalid_sizes() {
    let image = |tag: &[u8; 4], w: u32, h: u32| {
        let bytes = [tag.as_slice(), &w.to_le_bytes(), &h.to_le_bytes()].concat();
        image_size(&mut bytes.as_slice(), IMAGE_TRANSLATION_PROTOCOL)
    };
    assert_eq!(image(b"HLI1", 15, 21).unwrap(), (15, 21));
    assert!(image(b"HLS1", 15, 21).is_err());
    assert!(image(b"HLI1", 0, 21).is_err());
    assert!(image(b"HLI1", 9000, 9000).is_err());
    assert!(image(b"HLI1", u32::MAX, u32::MAX).is_err());
}

pub const MAX_TRANSCRIPT: usize = 2 * 1024 * 1024;

pub struct Pipe {
    input: Box<dyn Read + Send>,
    output: Box<dyn Write + Send>,
    kind: Kind,
    sender: bool,
    toolbar_host: Option<u32>,
    serial: Option<u32>,
    awaiting: Option<u32>,
}

/// Holds the pipe, never the source bitmap. Abandoning a pending response
/// deliberately leaves the pipe unusable to avoid replay after a lost ack.
#[must_use]
pub struct Receipt<'a> {
    pipe: &'a mut Pipe,
    serial: u32,
}

impl Receipt<'_> {
    pub fn read(self) -> io::Result<Ack> {
        let mut response = [0; 5];
        self.pipe.input.read_exact(&mut response)?;
        if response[..4] != self.serial.to_le_bytes() {
            return Err(invalid());
        }
        let ack = match response[4] {
            1 => Ack::Stored,
            2 => Ack::Busy,
            3 => Ack::Rejected,
            _ => return Err(invalid()),
        };
        self.pipe.serial = self.serial.checked_add(1);
        Ok(ack)
    }
}

impl Pipe {
    // Let the panel start an opted-in listener after validating its parent,
    // without waiting for the first screenshot or selection transfer.
    pub fn panel(ready: impl FnOnce()) -> io::Result<Self> {
        let (input, output) = host_channel()?;
        ready();
        Self::open(input, output, Kind::Panel, false)
    }
    pub fn connect(kind: Kind) -> io::Result<Self> {
        let (input, output, pid) = inherited()?;
        // Settings and OCR replies arrive on stdin, while selection masks
        // and actions leave on stdout. Require the very same host for both.
        if kind == Kind::Text && pipe_creator(&input)? != pid {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut pipe = Self::open(input, output, kind, false)?;
        pipe.toolbar_host = (kind == Kind::Text).then_some(pid);
        Ok(pipe)
    }

    /// Address only the process that owns both inherited pipes. A different
    /// installation or a same-named window must not answer a liveness query.
    pub fn toolbar_window(&self) -> Option<usize> {
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowExW, GetWindowThreadProcessId,
        };
        let host = self.toolbar_host?;
        let mut window = null_mut();
        for _ in 0..8 {
            window = unsafe { FindWindowExW(null_mut(), window, crate::HOST, null()) };
            if window.is_null() {
                break;
            }
            let mut pid = 0;
            if unsafe { GetWindowThreadProcessId(window, &mut pid) } != 0 && pid == host {
                return Some(window as usize);
            }
        }
        None
    }

    pub fn host(
        input: impl Read + Send + 'static,
        output: impl Write + Send + 'static,
        kind: Kind,
    ) -> io::Result<Self> {
        Self::open(input, output, kind, true)
    }

    fn open(
        mut input: impl Read + Send + 'static,
        mut output: impl Write + Send + 'static,
        kind: Kind,
        host: bool,
    ) -> io::Result<Self> {
        let challenge = [b'H', b'L', 1, kind as u8];
        let ready = [b'O', b'K', 1, kind as u8];
        let mut got = [0; 4];
        if host {
            output.write_all(&challenge)?;
            output.flush()?;
            input.read_exact(&mut got)?;
            if got != ready {
                return Err(invalid());
            }
        } else {
            input.read_exact(&mut got)?;
            if got != challenge {
                return Err(invalid());
            }
            output.write_all(&ready)?;
            output.flush()?;
        }
        Ok(Self {
            input: Box::new(input),
            output: Box::new(output),
            kind,
            sender: host == (kind != Kind::Text),
            toolbar_host: None,
            serial: Some(1),
            awaiting: None,
        })
    }

    // Send labels and insertion points before the first offer, never prompts.
    // The two high bits configure independent opt-in selection fallbacks.
    pub fn send_buttons(
        &mut self,
        buttons: &[ToolbarButton],
        fallbacks: SelectionFallbacks,
    ) -> io::Result<()> {
        if self.kind != Kind::Text
            || self.sender
            || self.serial != Some(1)
            || buttons.len() > MAX_BUTTONS as usize
        {
            return Err(invalid());
        }
        let mut data = vec![fallbacks.header(buttons.len() as u8)];
        let mut seen = 0u16;
        for (tool, label, gap) in buttons {
            let slot = match tool {
                Tool::ImageTranslate if label == tool.label() => IMAGE_BUTTON,
                Tool::Todo if label == tool.label() => TODO_BUTTON,
                _ => tool.slot().ok_or_else(invalid)?,
            };
            if !valid_button(label, *gap) || seen & (1 << slot) != 0 {
                return Err(invalid());
            }
            seen |= 1 << slot;
            data.extend([slot, *gap as u8, label.len() as u8]);
            data.extend_from_slice(label.as_bytes());
        }
        self.output.write_all(&data)?;
        self.output.flush()
    }

    pub fn read_buttons(&mut self) -> io::Result<(Vec<ToolbarButton>, SelectionFallbacks)> {
        if self.kind != Kind::Text || !self.sender || self.serial != Some(1) {
            return Err(invalid());
        }
        let mut count = [0u8];
        self.input.read_exact(&mut count)?;
        let (count, fallbacks) = SelectionFallbacks::parse(count[0]).ok_or_else(invalid)?;
        let mut buttons = Vec::with_capacity(count as usize);
        let mut seen = 0u16;
        for _ in 0..count {
            let mut header = [0u8; 3];
            self.input.read_exact(&mut header)?;
            let [slot, gap, size] = header;
            let tool = match slot {
                IMAGE_BUTTON => Tool::ImageTranslate,
                TODO_BUTTON => Tool::Todo,
                _ => Tool::custom(slot).ok_or_else(invalid)?,
            };
            if size > 64 || seen & (1 << slot) != 0 {
                return Err(invalid());
            }
            let mut bytes = vec![0; size as usize];
            self.input.read_exact(&mut bytes)?;
            let label = String::from_utf8(bytes).map_err(|_| invalid())?;
            if !valid_button(&label, gap as usize)
                || (tool.slot().is_none() && label != tool.label())
            {
                return Err(invalid());
            }
            seen |= 1 << slot;
            buttons.push((tool, label, gap as usize));
        }
        Ok((buttons, fallbacks))
    }

    // This one-shot exchange precedes the ordinary click. The trusted host
    // checks the native selection again, owns restoration, and returns just
    // that selection and the resulting clipboard revision, never its backup.
    pub fn selection_source(
        &mut self,
        range: Option<[u32; 2]>,
    ) -> io::Result<Option<(u32, String)>> {
        if self.kind != Kind::Text || !self.sender || self.serial != Some(1) {
            return Err(invalid());
        }
        let [start, end] = range.unwrap_or_default();
        self.output.write_all(&start.to_le_bytes())?;
        self.output.write_all(&end.to_le_bytes())?;
        self.output.flush()?;
        if range.is_none() {
            return Ok(None);
        }
        let mut header = [0u8; 8];
        self.input.read_exact(&mut header)?;
        let sequence = u32::from_le_bytes(header[..4].try_into().unwrap());
        let length = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        if sequence == 0 || !(1..=UNITS * 3).contains(&length) {
            return Err(invalid());
        }
        let mut bytes = vec![0; length];
        self.input.read_exact(&mut bytes)?;
        let text = String::from_utf8(bytes).map_err(|_| invalid())?;
        if !valid_text(&text) {
            return Err(invalid());
        }
        Ok(Some((sequence, text)))
    }

    pub fn serve_selection_source(
        &mut self,
        copy: impl FnOnce([u32; 2]) -> Option<(u32, String)>,
    ) -> io::Result<()> {
        if self.kind != Kind::Text || self.sender || self.serial != Some(1) {
            return Err(invalid());
        }
        let mut request = [0u8; 8];
        self.input.read_exact(&mut request)?;
        if request == [0; 8] {
            return Ok(());
        }
        let start = u32::from_le_bytes(request[..4].try_into().unwrap());
        let end = u32::from_le_bytes(request[4..].try_into().unwrap());
        if start >= end || end - start > UNITS as u32 {
            return Err(invalid());
        }
        let (sequence, text) = copy([start, end]).ok_or_else(invalid)?;
        if sequence == 0 || !valid_text(&text) {
            return Err(invalid());
        }
        self.output.write_all(&sequence.to_le_bytes())?;
        self.output.write_all(&(text.len() as u32).to_le_bytes())?;
        self.output.write_all(text.as_bytes())?;
        self.output.flush()
    }

    pub fn offer_text(&mut self, text: &str) -> io::Result<Ack> {
        if self.kind == Kind::Answer || !valid_text(text) {
            return Err(invalid());
        }
        self.write_frame(TEXT, &[], text.as_bytes())?.read()
    }

    /// Stored means the panel applied this query, irrespective of match count.
    pub fn lookup(&mut self, text: &str) -> io::Result<Ack> {
        if self.kind == Kind::Answer || !valid_lookup(text) {
            return Err(invalid());
        }
        self.write_frame(LOOKUP, &[], text.as_bytes())?.read()
    }

    pub fn browse(&mut self, text: &str, open_link: bool) -> io::Result<Ack> {
        if self.kind != Kind::Text || !valid_text(text) {
            return Err(invalid());
        }
        self.write_frame(
            if open_link { OPEN_LINK } else { SEARCH },
            &[],
            text.as_bytes(),
        )?
        .read()
    }

    pub fn todo(&mut self, text: &str) -> io::Result<Ack> {
        if self.kind != Kind::Text || !valid_text(text) {
            return Err(invalid());
        }
        if let Some(pid) = self.toolbar_host {
            unsafe { AllowSetForegroundWindow(pid) };
        }
        self.write_frame(TODO, &[], text.as_bytes())?.read()
    }

    /// Request a reviewable crop. Do not forward selected text, approximate
    /// ranges, or image data from an accessibility provider.
    pub fn image_translation(&mut self, bounds: Option<[i32; 4]>) -> io::Result<Ack> {
        if self.kind != Kind::Text || bounds.is_some_and(|b| !valid_bounds(b)) {
            return Err(invalid());
        }
        if let Some(pid) = self.toolbar_host {
            unsafe { AllowSetForegroundWindow(pid) };
        }
        let region = bounds.map(encode_bounds);
        self.write_frame(IMAGE_TRANSLATION, &[], region.as_slice().as_flattened())?
            .read()
    }

    pub fn clipboard_explanation(&mut self, sequence: u32, text: &str, bounds: [i32; 4]) -> io::Result<Ack> {
        if self.kind != Kind::Answer || sequence == 0 || !valid_bounds(bounds)
            || !bounded_text(text, EXPLAIN_UNITS) {
            return Err(invalid());
        }
        let mut prefix = [0; BOUNDS + 4];
        prefix[..BOUNDS].copy_from_slice(&encode_bounds(bounds));
        prefix[BOUNDS..].copy_from_slice(&sequence.to_le_bytes());
        self.write_frame(CLIPBOARD_EXPLAIN, &prefix, text.as_bytes())?.read()
    }

    pub fn answer(&mut self, tool: Tool, text: &str, bounds: [i32; 4]) -> io::Result<Ack> {
        if self.kind == Kind::Panel || !valid_bounds(bounds) {
            return Err(invalid());
        }
        let tag = match tool {
            Tool::Translate => TRANSLATE,
            Tool::Explain => EXPLAIN,
            _ => CUSTOM + tool.slot().ok_or_else(invalid)?,
        };
        if !bounded_text(text, answer_limit(self.kind, tag)) {
            return Err(invalid());
        }
        let prefix = encode_bounds(bounds);
        // The non-activating toolbar received the click. Let its verified
        // pipe peer pass activation on to the result it is about to create.
        if let Some(pid) = self.toolbar_host {
            unsafe { AllowSetForegroundWindow(pid) };
        }
        self.write_frame(tag, &prefix, text.as_bytes())?.read()
    }

    // After startup only the answer process sends completed turns. An
    // explicit tray restore reverses the first transfer, on the same private
    // pair of handles. A zero length marks idle reclamation, never a close.
    fn transcript_header(&mut self, len: usize) -> io::Result<u32> {
        if self.kind != Kind::Answer || self.awaiting.is_some() || len > MAX_TRANSCRIPT {
            return Err(invalid());
        }
        let serial = self.serial.ok_or_else(invalid)?;
        self.output.write_all(&serial.to_le_bytes())?;
        self.output.write_all(&(len as u32).to_le_bytes())?;
        Ok(serial)
    }

    pub fn send_transcript(&mut self, bytes: &[u8]) -> io::Result<Ack> {
        if bytes.is_empty() {
            return Err(invalid());
        }
        let serial = self.transcript_header(bytes.len())?;
        self.output.write_all(bytes)?;
        self.output.flush()?;
        Receipt { pipe: self, serial }.read()
    }

    pub fn reclaim_answer(&mut self) -> io::Result<()> {
        if self.sender {
            return Err(invalid());
        }
        self.transcript_header(0)?;
        self.output.flush()
    }

    pub fn read_transcript(&mut self) -> io::Result<Vec<u8>> {
        if self.kind != Kind::Answer || self.awaiting.is_some() {
            return Err(invalid());
        }
        let serial = self.serial.ok_or_else(invalid)?;
        let mut header = [0; 8];
        self.input.read_exact(&mut header)?;
        let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        if header[..4] != serial.to_le_bytes() || len > MAX_TRANSCRIPT || (len == 0 && !self.sender)
        {
            return Err(invalid());
        }
        let mut data = vec![0; len];
        self.input.read_exact(&mut data)?;
        self.awaiting = Some(serial);
        Ok(data)
    }

    pub fn offer_dib(&mut self, bytes: &[u8]) -> io::Result<Ack> {
        let (header, pixels) = bytes.split_first_chunk::<HEADER>().ok_or_else(invalid)?;
        self.write_dib(ImageAction::Recognize, header, pixels)?
            .read()
    }

    pub fn begin_image(
        &mut self,
        action: ImageAction,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> io::Result<Receipt<'_>> {
        let mut header = [0u8; HEADER];
        header[..4].copy_from_slice(&(HEADER as u32).to_le_bytes());
        header[4..8].copy_from_slice(&width.to_le_bytes());
        header[8..12].copy_from_slice(&height.to_le_bytes());
        header[12..14].copy_from_slice(&1u16.to_le_bytes());
        header[14..16].copy_from_slice(&32u16.to_le_bytes());
        header[20..24].copy_from_slice(&(pixels.len() as u32).to_le_bytes());
        self.write_dib(action, &header, pixels)
    }

    fn write_dib(
        &mut self,
        action: ImageAction,
        header: &[u8; HEADER],
        pixels: &[u8],
    ) -> io::Result<Receipt<'_>> {
        if self.kind != Kind::Panel {
            return Err(invalid());
        }
        dimensions(header, pixels.len())?;
        let tag = match action {
            ImageAction::Recognize => DIB,
            ImageAction::Collect => COLLECT_DIB,
        };
        self.write_frame(tag, header, pixels)
    }

    fn write_frame(&mut self, tag: u8, prefix: &[u8], bytes: &[u8]) -> io::Result<Receipt<'_>> {
        if !self.sender {
            return Err(invalid());
        }
        let serial = self.serial.take().ok_or_else(invalid)?;
        self.output.write_all(&serial.to_le_bytes())?;
        self.output.write_all(&[tag])?;
        self.output
            .write_all(&((prefix.len() + bytes.len()) as u32).to_le_bytes())?;
        self.output.write_all(prefix)?;
        self.output.write_all(bytes)?;
        self.output.flush()?;
        Ok(Receipt { pipe: self, serial })
    }

    pub fn receive(&mut self) -> io::Result<Offer> {
        if self.sender {
            return Err(invalid());
        }
        let serial = self.serial.take().ok_or_else(invalid)?;
        let mut header = [0; 9];
        self.input.read_exact(&mut header)?;
        if header[..4] != serial.to_le_bytes() {
            return Err(invalid());
        }
        let len = u32::from_le_bytes(header[5..].try_into().unwrap()) as usize;
        let offer = match header[4] {
            IMAGE_TRANSLATION if self.kind == Kind::Text && matches!(len, 0 | BOUNDS) => {
                let region = (len == BOUNDS)
                    .then(|| read_bounds(&mut self.input))
                    .transpose()?;
                Offer::ImageTranslation(region)
            }
            CLIPBOARD_EXPLAIN if self.kind == Kind::Answer
                && (BOUNDS + 5..=BOUNDS + 4 + EXPLAIN_UNITS * 3).contains(&len) =>
            {
                let bounds = read_bounds(&mut self.input)?;
                let mut seq = [0; 4];
                self.input.read_exact(&mut seq)?;
                let sequence = u32::from_le_bytes(seq);
                let mut bytes = vec![0; len - BOUNDS - 4];
                self.input.read_exact(&mut bytes)?;
                let text = String::from_utf8(bytes).map_err(|_| invalid())?;
                if sequence == 0 || !bounded_text(&text, EXPLAIN_UNITS) {
                    return Err(invalid());
                }
                Offer::ClipboardExplanation(text, bounds, sequence)
            }
            tag @ (TRANSLATE | EXPLAIN | CUSTOM..=CUSTOM_LAST)
                if self.kind != Kind::Panel
                    && (BOUNDS + 1..=BOUNDS + answer_limit(self.kind, tag) * 3).contains(&len) =>
            {
                let bounds = read_bounds(&mut self.input)?;
                let mut bytes = vec![0; len - BOUNDS];
                self.input.read_exact(&mut bytes)?;
                let text = String::from_utf8(bytes).map_err(|_| invalid())?;
                if !bounded_text(&text, answer_limit(self.kind, tag)) {
                    return Err(invalid());
                }
                let tool = match tag {
                    TRANSLATE => Tool::Translate,
                    EXPLAIN => Tool::Explain,
                    _ => Tool::custom(tag - CUSTOM).ok_or_else(invalid)?,
                };
                Offer::Answer(tool, text, bounds)
            }
            tag @ (TEXT | LOOKUP | SEARCH | OPEN_LINK | TODO) if self.kind != Kind::Answer => {
                let units = if tag == LOOKUP { QUERY_UNITS } else { UNITS };
                if !(1..=units * 3).contains(&len) {
                    return Err(invalid());
                }
                let mut bytes = vec![0; len];
                self.input.read_exact(&mut bytes)?;
                let text = String::from_utf8(bytes).map_err(|_| invalid())?;
                match tag {
                    LOOKUP if valid_lookup(&text) => Offer::Lookup(text),
                    TODO if self.kind == Kind::Text && valid_text(&text) => Offer::Todo(text),
                    TEXT if valid_text(&text) => Offer::Text(text),
                    SEARCH if self.kind == Kind::Text && valid_text(&text) => Offer::Search(text),
                    OPEN_LINK if self.kind == Kind::Text && valid_text(&text) => {
                        Offer::OpenLink(text)
                    }
                    _ => return Err(invalid()),
                }
            }
            tag @ (DIB | COLLECT_DIB)
                if self.kind == Kind::Panel && (HEADER + 4..=MAX_DIB).contains(&len) =>
            {
                let mut info = [0; HEADER];
                self.input.read_exact(&mut info)?;
                let (width, height) = dimensions(&info, len - HEADER)?;
                let mut pixels = vec![0; len - HEADER];
                self.input.read_exact(&mut pixels)?;
                Offer::Dib(Dib {
                    action: if tag == DIB {
                        ImageAction::Recognize
                    } else {
                        ImageAction::Collect
                    },
                    width,
                    height,
                    pixels,
                })
            }
            _ => return Err(invalid()),
        };
        self.awaiting = Some(serial);
        Ok(offer)
    }

    pub fn respond(&mut self, ack: Ack) -> io::Result<()> {
        let serial = self.awaiting.take().ok_or_else(invalid)?;
        self.output.write_all(&serial.to_le_bytes())?;
        self.output.write_all(&[ack as u8])?;
        self.output.flush()?;
        self.serial = serial.checked_add(1);
        Ok(())
    }
}

#[test]
fn workflow_a_transient_lookup_and_collect_only_do_not_become_ocr_or_text() {
    let (to_host, reply) = io::pipe().unwrap();
    let (to_panel, frame) = io::pipe().unwrap();
    let receiver = std::thread::spawn(move || {
        let mut panel = Pipe::open(to_panel, reply, Kind::Panel, false).unwrap();
        assert!(matches!(panel.receive(), Ok(Offer::Lookup(s)) if s == "示例🙂"));
        panel.respond(Ack::Busy).unwrap();
        let Offer::Dib(image) = panel.receive().unwrap() else {
            panic!("expected image")
        };
        assert_eq!(image.action(), ImageAction::Collect);
        assert_eq!(image.into_parts(), (1, 1, vec![42, 17, 83, 0]));
        panel.respond(Ack::Stored).unwrap();
    });
    let mut host = Pipe::host(to_host, frame, Kind::Panel).unwrap();
    assert!(host.lookup("a\nb").is_err());
    assert_eq!(host.lookup("示例🙂").unwrap(), Ack::Busy);
    let transfer = host
        .begin_image(ImageAction::Collect, 1, 1, &[42, 17, 83, 0])
        .unwrap();
    assert_eq!(transfer.read().unwrap(), Ack::Stored);
    receiver.join().unwrap();
}

#[test]
fn session_pixels_split_frame_releases_source_before_panel_receipt() {
    use std::sync::mpsc::sync_channel;
    let (to_host, reply) = io::pipe().unwrap();
    let (to_panel, frame) = io::pipe().unwrap();
    let (released, wait_release) = sync_channel(1);
    let receiver = std::thread::spawn(move || {
        let mut panel = Pipe::open(to_panel, reply, Kind::Panel, false).unwrap();
        let Offer::Dib(dib) = panel.receive().unwrap() else {
            panic!("expected DIB")
        };
        let (width, height, pixels) = dib.into_parts();
        assert_eq!((width, height, pixels.len()), (257, 131, 257 * 131 * 4));
        assert!(
            pixels
                .iter()
                .enumerate()
                .all(|(i, b)| *b == (i % 241) as u8)
        );
        wait_release.recv().unwrap();
        panel.respond(Ack::Stored).unwrap();
    });
    let mut host = Pipe::host(to_host, frame, Kind::Panel).unwrap();
    let source = (0..257 * 131 * 4)
        .map(|i| (i % 241) as u8)
        .collect::<Vec<_>>();
    assert!(
        host.begin_image(ImageAction::Recognize, 258, 131, &source)
            .is_err()
    );
    let receipt = host
        .begin_image(ImageAction::Recognize, 257, 131, &source)
        .unwrap();
    drop(source);
    released.send(()).unwrap();
    assert_eq!(receipt.read().unwrap(), Ack::Stored);
    receiver.join().unwrap();

    // The length alone looks plausible, but the header is invalid. Reject
    // before requesting any of the claimed 36 MB from the stream.
    let mut data = b"HL\x01\x02\x01\0\0\0\x02".to_vec();
    data.extend_from_slice(&(MAX_DIB as u32).to_le_bytes());
    data.extend_from_slice(&[0; HEADER]);
    let mut bad = Pipe::open(io::Cursor::new(data), io::sink(), Kind::Panel, false).unwrap();
    assert!(matches!(bad.receive(), Err(e) if e.kind() == io::ErrorKind::InvalidData));
}

#[test]
fn session_pipe_rejects_crossed_roles_wrong_receipts_and_oversized_frames() {
    use io::Cursor;
    use io::ErrorKind::{InvalidData, UnexpectedEof};
    let host = |data: &[u8], kind| Pipe::host(Cursor::new(data.to_vec()), io::sink(), kind);
    assert!(host(b"OK\x01\x01", Kind::Panel).is_err());
    let mut panel = host(b"OK\x01\x02\x02\0\0\0\x01", Kind::Panel).unwrap();
    assert!(!valid_text(&"🖼".repeat(2049)));
    assert!(!valid_text("a\0b"));
    assert!(panel.offer_text("内容").is_err());
    assert!(panel.serial.is_none());
    for (frame, expected) in [
        ([DIB, 44, 0, 0, 0], InvalidData),
        ([TEXT, 255, 255, 255, 255], InvalidData),
        ([0xff, 1, 0, 0, 0], InvalidData),
        // A toolbar may request a lookup, but this frame omits the query.
        ([LOOKUP, 1, 0, 0, 0], UnexpectedEof),
    ] {
        let mut data = b"OK\x01\x01\x01\0\0\0".to_vec();
        data.extend_from_slice(&frame);
        let mut source = host(&data, Kind::Text).unwrap();
        assert!(matches!(source.receive(), Err(e) if e.kind() == expected));
        assert!(source.respond(Ack::Stored).is_err());
    }
    let (r1, w1) = io::pipe().unwrap();
    let (r2, w2) = io::pipe().unwrap();
    let receiver = std::thread::spawn(move || {
        let mut source = Pipe::host(r1, w2, Kind::Text).unwrap();
        assert!(matches!(source.receive(), Ok(Offer::Text(s)) if s == " 原文\n🙂"));
        source.respond(Ack::Busy).unwrap();
        assert!(source.respond(Ack::Stored).is_err());
    });
    let mut toolbar = Pipe::open(r2, w1, Kind::Text, false).unwrap();
    assert_eq!(toolbar.offer_text(" 原文\n🙂").unwrap(), Ack::Busy);
    receiver.join().unwrap();
}

#[test]
fn image_translation_pipe_transfers_only_review_bounds_and_keeps_all_custom_slots() {
    let (from_toolbar, write_offer) = io::pipe().unwrap();
    let (from_host, write_reply) = io::pipe().unwrap();
    let bounds = [-1840, 35, -500, 70];
    let flags = SelectionFallbacks {
        clipboard: true,
        winc: true,
    };
    let mut buttons: Vec<_> = (0..12)
        .map(|slot| (Tool::custom(slot).unwrap(), format!("extra {slot}"), 4))
        .collect();
    buttons.insert(3, (Tool::ImageTranslate, "图片翻译".into(), 3));
    buttons.insert(4, (Tool::Todo, "待办".into(), 3));
    let expected = buttons.clone();
    let host = std::thread::spawn(move || {
        let mut host = Pipe::host(from_toolbar, write_reply, Kind::Text).unwrap();
        assert!(
            host.send_buttons(&[(Tool::ImageTranslate, "other".into(), 3)], flags)
                .is_err()
        );
        assert!(host.send_buttons(&[(Tool::Todo, "other".into(), 3)], flags).is_err());
        host.send_buttons(&buttons, flags).unwrap();
        for region in [Some(bounds), None] {
            assert!(matches!(host.receive().unwrap(), Offer::ImageTranslation(b) if b == region));
            host.respond(Ack::Stored).unwrap();
        }
    });
    let mut toolbar = Pipe::open(from_host, write_offer, Kind::Text, false).unwrap();
    assert_eq!(toolbar.read_buttons().unwrap(), (expected, flags));
    assert!(
        toolbar
            .answer(Tool::ImageTranslate, "must not send", bounds)
            .is_err()
    );
    assert!(toolbar.image_translation(Some([0, 0, 0, 1])).is_err());
    for region in [Some(bounds), None] {
        assert_eq!(toolbar.image_translation(region).unwrap(), Ack::Stored);
    }
    host.join().unwrap();
}

#[test]
fn todo_pipe_only_carries_one_reviewable_selection_and_never_an_answer() {
    let (from_toolbar, write_offer) = io::pipe().unwrap();
    let (from_host, write_reply) = io::pipe().unwrap();
    let text = " 备忘 📝\r\n周五交稿 ";
    let host = std::thread::spawn(move || {
        let mut host = Pipe::host(from_toolbar, write_reply, Kind::Text).unwrap();
        assert!(matches!(host.receive().unwrap(), Offer::Todo(s) if s == text));
        host.respond(Ack::Stored).unwrap();
    });
    let mut bar = Pipe::open(from_host, write_offer, Kind::Text, false).unwrap();
    assert!(bar.answer(Tool::Todo, text, [1, 2, 3, 4]).is_err());
    assert!(bar.todo(" \n ").is_err());
    assert!(bar.todo("a\0b").is_err());
    assert!(bar.todo(&"📝".repeat(UNITS / 2 + 1)).is_err());
    assert_eq!(bar.todo(text).unwrap(), Ack::Stored);
    host.join().unwrap();
}

#[test]
fn explicit_clipboard_explanation_is_distinct_from_a_selected_text_turn() {
    let (input, offer) = io::pipe().unwrap();
    let (reply, output) = io::pipe().unwrap();
    let bounds = [-1500, 10, -1200, 70];
    let host = std::thread::spawn(move || {
        let mut p = Pipe::host(reply, offer, Kind::Answer).unwrap();
        assert!(p.clipboard_explanation(0, "synthetic", bounds).is_err());
        assert!(p.clipboard_explanation(5, &"x".repeat(EXPLAIN_UNITS + 1), bounds).is_err());
        assert_eq!(p.clipboard_explanation(42, "synthetic\n测试", bounds).unwrap(), Ack::Stored);
    });
    let mut view = Pipe::open(input, output, Kind::Answer, false).unwrap();
    assert!(matches!(view.receive().unwrap(), Offer::ClipboardExplanation(text, b, 42)
        if b == bounds && text == "synthetic\n测试"));
    view.respond(Ack::Stored).unwrap();
    host.join().unwrap();
}
