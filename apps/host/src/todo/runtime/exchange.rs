//! A foreground child publishes one anonymous section and then revokes it.
//! Neither the sender nor the tray reads the clipboard or writes a temporary
//! file. The only response containing any data is a list of numeric task IDs.
use super::*;
use crate::home;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::System::{Memory::*, Threading::*},
    core::w,
};

pub(crate) const REQUEST: u32 = WM_APP + 157;
pub(crate) const TAKE: u32 = WM_APP + 158;
const PROPERTY: *const u16 = w!("Highlighter.Native.Todo.Section.v1");
const ROUTE_PROPERTY: *const u16 = w!("Highlighter.Native.Todo.Route.v1");

// A reminder can arrive on the home window while a widget request is
// awaiting the tray on a worker. Keep the two anonymous sections independent.
fn property(reply: bool) -> *const u16 {
    if reply { ROUTE_PROPERTY } else { PROPERTY }
}
const COMMAND: [u8; 8] = *b"HLTASK01";
const EMPTY: [u8; 8] = *b"HLTASK02";
const ANSWER: [u8; 8] = *b"HLTASK03";
const HEADER: usize = 16;
const ID_LIMIT: usize = super::super::validate::MAX_TASKS;
const REPLY_LEN: usize = HEADER + ID_LIMIT * 8;
const NO_TRAY: &str = "托盘暂时无响应，请稍后重试";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Request {
    Quick,
    Widget,
    Import(Transfer),
    Locate(u64),
    Restore,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Origin {
    hwnd: usize,
    pid: u32,
    thread: u32,
}

impl Origin {
    fn read(hwnd: usize) -> Option<Self> {
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd as HWND, &mut pid) };
        (thread != 0 && pid != 0).then_some(Self { hwnd, pid, thread })
    }
}

thread_local! {
    static PREVIOUS: std::cell::Cell<Option<(u32, Origin)>> = const { std::cell::Cell::new(None) };
}

pub(super) fn remember(editor: u32, launch: &Launch) {
    let Launch::Quick { previous } = *launch else {
        return;
    };
    let origin = Origin::read(previous);
    // A shortcut pressed inside the draft keeps the original return target.
    if origin.is_none_or(|v| v.pid != editor) {
        PREVIOUS.set(origin.map(|o| (editor, o)));
    }
}

fn previous(editor: u32) -> Option<usize> {
    let (pid, origin) = PREVIOUS.get()?;
    (pid == editor && Origin::read(origin.hwnd) == Some(origin)).then_some(origin.hwnd)
}

/// Each command is encoded by its actual sender. The message carries the
/// total length but cannot change the requested action or target.
fn packet(tag: [u8; 8], data: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(HEADER + data.len()));
    bytes.extend_from_slice(&tag);
    bytes.extend_from_slice(&(data.len() as u64).to_le_bytes());
    bytes.extend_from_slice(data);
    bytes
}

fn payload(tag: [u8; 8], bytes: &[u8]) -> Option<&[u8]> {
    let (header, body) = bytes.split_at_checked(HEADER)?;
    let len = usize::from_le_bytes(header[8..].try_into().ok()?);
    (header[..8] == tag && len == body.len() && len <= FRAME).then_some(body)
}

struct View {
    address: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
    writable: bool,
}

impl View {
    fn new(handle: &OwnedHandle, len: usize, access: u32) -> Option<Self> {
        let address = unsafe { MapViewOfFile(handle.as_raw_handle(), access, 0, 0, len) };
        (!address.Value.is_null()).then(|| Self {
            address,
            len,
            writable: access & FILE_MAP_WRITE != 0,
        })
    }

    fn write(&self, bytes: &[u8]) -> bool {
        if !self.writable || bytes.len() > self.len {
            return false;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.address.Value.cast(), bytes.len())
        };
        true
    }

    // Parse an owned snapshot. Never retain references to another process's
    // mutable storage or assume it stays unchanged across validation steps.
    fn read(&self, len: usize) -> Option<Zeroizing<Vec<u8>>> {
        if len > self.len {
            return None;
        }
        let mut bytes = Zeroizing::new(vec![0; len]);
        unsafe {
            std::ptr::copy_nonoverlapping(self.address.Value.cast(), bytes.as_mut_ptr(), len)
        };
        Some(bytes)
    }
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe { UnmapViewOfFile(self.address) };
    }
}

fn mapping(len: usize) -> Option<OwnedHandle> {
    unsafe {
        let raw = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            std::ptr::null(),
            PAGE_READWRITE,
            0,
            len.try_into().ok()?,
            std::ptr::null(),
        );
        (!raw.is_null()).then(|| OwnedHandle::from_raw_handle(raw))
    }
}

fn send(panel: HWND, msg: u32, bytes: &[u8], timeout_ms: u32) -> Option<(View, usize)> {
    static REQUESTING: Mutex<()> = Mutex::new(());
    let _request = if msg == REQUEST {
        Some(REQUESTING.try_lock().ok()?)
    } else {
        None
    };
    let key = property(msg == TAKE);
    let len = if msg == TAKE { REPLY_LEN } else { bytes.len() };
    let mapping = mapping(len)?;
    let view = View::new(&mapping, len, FILE_MAP_WRITE)?;
    if !view.write(bytes) {
        return None;
    }
    unsafe {
        let host = FindWindowW(platform_win::HOST, std::ptr::null());
        let mut owner = 0;
        let mut host_id = 0;
        if host.is_null()
            || panel.is_null()
            || GetWindowThreadProcessId(host, &mut host_id) == 0
            || session::host_owner() != Some(host_id)
            || GetWindowThreadProcessId(panel, &mut owner) == 0
            || owner != std::process::id()
            || (msg == REQUEST && GetForegroundWindow() != panel)
            || !GetPropW(panel, key).is_null()
            || SetPropW(panel, key, mapping.as_raw_handle()) == 0
        {
            return None;
        }
        if msg == REQUEST {
            AllowSetForegroundWindow(host_id);
        }
        let mut reply = 0;
        let sent = SendMessageTimeoutW(
            host,
            msg,
            panel as usize,
            len as isize,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            timeout_ms,
            &mut reply,
        );
        RemovePropW(panel, key);
        (sent != 0 && reply != 0).then_some((view, reply))
    }
}

fn invoke(panel: HWND, request: Request) -> Result<usize, &'static str> {
    let timeout = if matches!(request, Request::Restore) {
        150
    } else {
        2_000
    };
    let data = Zeroizing::new(serde_json::to_vec(&request).map_err(|_| BAD_TEXT)?);
    if data.len() > FRAME {
        return Err(BAD_TEXT);
    }
    let (_, response) = send(panel, REQUEST, &packet(COMMAND, &data), timeout).ok_or(NO_TRAY)?;
    Ok(response)
}

fn action(panel: HWND, request: Request) -> Result<(), &'static str> {
    let response = invoke(panel, request)?;
    if response == 1 {
        Ok(())
    } else {
        Err(UNAVAILABLE)
    }
}

/// Only the focused quick editor may return to its latest invoking window.
/// Move focus after the host replies so neither UI waits for the other.
pub fn restore_previous(panel: HWND) {
    if let Ok(target) = invoke(panel, Request::Restore) {
        let target = target as HWND;
        unsafe {
            if GetForegroundWindow() == panel
                && IsWindowVisible(target) != 0
                && IsIconic(target) == 0
            {
                SetForegroundWindow(target);
            }
        }
    }
}

pub fn quick(panel: HWND) -> Result<(), &'static str> {
    action(panel, Request::Quick)
}

pub fn widget(panel: HWND) -> Result<(), &'static str> {
    action(panel, Request::Widget)
}

pub fn locate(panel: HWND, id: u64) -> Result<(), &'static str> {
    if id == 0 {
        return Err("找不到这项待办");
    }
    action(panel, Request::Locate(id))
}

pub fn panel_import(panel: HWND, transfer: Transfer) -> Result<(), &'static str> {
    if !transfer.valid() {
        return Err(BAD_TEXT);
    }
    action(panel, Request::Import(transfer))
}

fn id_packet(ids: &[u64]) -> Option<Zeroizing<Vec<u8>>> {
    if ids.is_empty() || ids.len() > ID_LIMIT {
        return None;
    }
    let data = ids.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>();
    Some(packet(ANSWER, &data))
}

fn ids(bytes: &[u8]) -> Option<Vec<u64>> {
    let body = payload(ANSWER, bytes)?;
    let (words, rest) = body.as_chunks::<8>();
    if words.is_empty() || !rest.is_empty() || words.len() > ID_LIMIT {
        return None;
    }
    words
        .iter()
        .map(|&n| {
            let id = u64::from_le_bytes(n);
            (id != 0).then_some(id)
        })
        .collect()
}

pub fn take_reminders(home: HWND) -> Vec<u64> {
    let Some((view, len)) = send(home, TAKE, &packet(EMPTY, &[]), 2_000) else {
        return Vec::new();
    };
    view.read(len)
        .and_then(|bytes| ids(&bytes))
        .unwrap_or_default()
}

/// A later click may replace an unclaimed request, but may not retarget an
/// already dispatched one between TAKE_ROUTE and the page's first render.
#[derive(Default)]
struct Routes {
    next: Option<(usize, Vec<u64>)>,
    active: Option<(Instant, Vec<u64>)>,
}

impl Routes {
    fn claim(&mut self, command: usize) {
        self.active = self
            .next
            .take()
            .filter(|(next, _)| *next == command)
            .map(|(_, ids)| (Instant::now(), ids));
    }

    fn take(&mut self) -> Option<Vec<u64>> {
        let (sent, ids) = self.active.take()?;
        (sent.elapsed() < Duration::from_secs(60)).then_some(ids)
    }
}

thread_local! {
    static ROUTES: RefCell<Routes> = RefCell::new(Routes::default());
}

pub(super) fn open(host: HWND, command: usize, ids: Vec<u64>) {
    ROUTES.with_borrow_mut(|r| r.next = Some((command, ids)));
    home::open_route(host, command);
}

pub(crate) fn claim(command: usize) {
    ROUTES.with_borrow_mut(|r| r.claim(command));
}

fn copy_section(panel: HWND, pid: u32, len: usize, writing: bool) -> Option<View> {
    unsafe {
        let handle = RemovePropW(panel, property(writing));
        if handle.is_null() {
            return None;
        }
        let process = OpenProcess(PROCESS_DUP_HANDLE, 0, pid);
        if process.is_null() {
            return None;
        }
        let process = OwnedHandle::from_raw_handle(process);
        let access = if writing {
            FILE_MAP_WRITE | FILE_MAP_READ
        } else {
            FILE_MAP_READ
        };
        let mut local = null_mut();
        if DuplicateHandle(
            process.as_raw_handle(),
            handle,
            GetCurrentProcess(),
            &mut local,
            access,
            0,
            0,
        ) == 0
        {
            return None;
        }
        let local = OwnedHandle::from_raw_handle(local);
        View::new(&local, len, access)
    }
}

fn receive_checked(host: HWND, panel: HWND, msg: u32, len: usize) -> Option<isize> {
    let mut pid = 0;
    if panel.is_null()
        || unsafe { GetWindowThreadProcessId(panel, &mut pid) } == 0
        || STATE.with(|s| s.try_borrow().is_err())
    {
        return None;
    }
    let home = home::owns(pid);
    if msg == TAKE {
        // The home UI can still be restoring from its hidden state here.
        if !home || len != REPLY_LEN {
            return None;
        }
        let view = copy_section(panel, pid, len, true)?;
        payload(EMPTY, &view.read(HEADER)?)?;
        let ids = ROUTES.with_borrow_mut(Routes::take)?;
        let reply = id_packet(&ids)?;
        return view.write(&reply).then_some(reply.len() as isize);
    }
    if msg != REQUEST
        || !(HEADER + 1..=FRAME + HEADER).contains(&len)
        || unsafe {
            panel != GetForegroundWindow() || IsWindowVisible(panel) == 0 || IsIconic(panel) != 0
        }
    {
        return None;
    }
    let editor = home || editors()?.contains(&pid);
    if !editor && !tools::owns_clipboard(pid) {
        return None;
    }
    let bytes = copy_section(panel, pid, len, false)?.read(len)?;
    let cmd = serde_json::from_slice(payload(COMMAND, &bytes)?).ok()?;
    let result = match cmd {
        Request::Import(t) => request_import(t),
        Request::Quick if editor => launch(Launch::Quick {
            previous: panel as usize,
        }),
        Request::Widget if editor => launch(Launch::Widget),
        Request::Restore if editor && current(Kind::Quick).ok()? == Some(pid) => {
            return Some(previous(pid)? as isize);
        }
        Request::Locate(id) if editor && id != 0 => {
            open(host, home::OPEN_TODO_ITEM, vec![id]);
            Ok(())
        }
        _ => return None,
    };
    Some(if result.is_ok() { 1 } else { 2 })
}

pub(crate) fn receive(host: HWND, panel: HWND, msg: u32, len: usize) -> isize {
    receive_checked(host, panel, msg, len).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_and_reply_frames_are_not_interchangeable() {
        let bytes = packet(COMMAND, b"tmp");
        assert_eq!(payload(COMMAND, &bytes), Some(b"tmp".as_slice()));
        assert!(payload(ANSWER, &bytes).is_none());
        for n in 0..bytes.len() {
            assert!(payload(COMMAND, &bytes[..n]).is_none());
        }
        let mut malformed = bytes.clone();
        malformed[8..16].fill(255);
        assert!(payload(COMMAND, &malformed).is_none());
        assert!(ids(&packet(ANSWER, b"short")).is_none());
        assert!(ids(&packet(ANSWER, &[0; 8])).is_none());
    }

    #[test]
    fn anonymous_section_carries_every_id_in_one_bounded_read() {
        let all = (1..=ID_LIMIT as u64).collect::<Vec<_>>();
        let reply = id_packet(&all).unwrap();
        let mapping = mapping(REPLY_LEN).unwrap();
        let output = View::new(&mapping, REPLY_LEN, FILE_MAP_WRITE).unwrap();
        let input = View::new(&mapping, REPLY_LEN, FILE_MAP_READ).unwrap();
        assert!(output.write(&reply));
        assert!(!output.write(&vec![1; REPLY_LEN + 1]));
        assert!(!input.write(b"rejected"));
        assert!(input.read(REPLY_LEN + 1).is_none());
        assert_eq!(ids(&input.read(REPLY_LEN).unwrap()), Some(all));
    }

    fn hidden_panel() -> HWND {
        // Message-only test window. No desktop, product or clipboard access.
        let panel = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                w!(""),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        assert!(!panel.is_null());
        panel
    }

    #[test]
    fn reopening_quick_updates_the_return_target_without_trusting_a_reused_handle() {
        let first = hidden_panel();
        let next = hidden_panel();
        let owner = std::process::id() + 1;
        let quick = |hwnd| Launch::Quick {
            previous: hwnd as usize,
        };
        remember(owner, &quick(first));
        assert_eq!(previous(owner), Some(first as usize));
        assert_eq!(previous(owner + 1), None);
        remember(owner, &Launch::Widget);
        assert_eq!(previous(owner), Some(first as usize));
        remember(owner, &quick(next));
        assert_eq!(previous(owner), Some(next as usize));
        let mut origin = Origin::read(next as usize).unwrap();
        origin.thread += 1;
        PREVIOUS.set(Some((owner, origin)));
        assert_eq!(previous(owner), None);
        remember(owner, &quick(first));
        unsafe {
            DestroyWindow(first);
            DestroyWindow(next);
        }
        assert_eq!(previous(owner), None);
        PREVIOUS.set(None);
    }

    #[test]
    fn a_published_section_is_consumed_once_with_only_the_requested_rights() {
        let panel = hidden_panel();
        let map = mapping(REPLY_LEN).unwrap();
        let sender = View::new(&map, REPLY_LEN, FILE_MAP_WRITE).unwrap();
        let pid = std::process::id();
        for writing in [false, true] {
            let bytes = packet(if writing { EMPTY } else { COMMAND }, &[]);
            assert!(sender.write(&bytes));
            assert_ne!(
                unsafe { SetPropW(panel, property(writing), map.as_raw_handle()) },
                0
            );
            let peer = copy_section(panel, pid, REPLY_LEN, writing).unwrap();
            assert!(copy_section(panel, pid, REPLY_LEN, writing).is_none());
            assert_eq!(peer.read(HEADER).unwrap(), bytes);
            let answer = id_packet(&[17]).unwrap();
            assert_eq!(peer.write(&answer), writing);
            if writing {
                assert_eq!(ids(&sender.read(answer.len()).unwrap()), Some(vec![17]));
            }
        }
        unsafe { DestroyWindow(panel) };
    }

    #[test]
    fn a_widget_request_and_reminder_route_can_share_the_same_window() {
        let panel = hidden_panel();
        let request = mapping(32).unwrap();
        let reply = mapping(REPLY_LEN).unwrap();
        let pid = std::process::id();
        assert_ne!(
            unsafe { SetPropW(panel, PROPERTY, request.as_raw_handle()) },
            0
        );
        assert_ne!(
            unsafe { SetPropW(panel, ROUTE_PROPERTY, reply.as_raw_handle()) },
            0
        );
        let route = copy_section(panel, pid, REPLY_LEN, true).unwrap();
        assert!(route.write(b"route"));
        assert!(copy_section(panel, pid, REPLY_LEN, true).is_none());
        let command = copy_section(panel, pid, 32, false).unwrap();
        assert!(!command.write(b"abc"));
        assert_eq!(&command.read(5).unwrap()[..], &[0; 5]);
        unsafe { DestroyWindow(panel) };
    }

    #[test]
    fn routing_claims_once_and_never_steals_an_in_flight_click() {
        let mut r = Routes {
            next: Some((home::OPEN_TODO, vec![4, 2])),
            active: None,
        };
        r.claim(home::OPEN_TODO);
        r.next = Some((home::OPEN_TODO_ITEM, vec![1]));
        assert_eq!(r.take(), Some(vec![4, 2]));
        assert_eq!(r.take(), None);
        r.claim(home::OPEN_TODO_ITEM);
        assert_eq!(r.take(), Some(vec![1]));
        r.next = Some((home::OPEN_TODO_ITEM, vec![5]));
        r.claim(home::OPEN_RECORDED);
        assert!(r.take().is_none());
        r.active = Some((Instant::now() - Duration::from_secs(61), vec![4]));
        assert!(r.take().is_none());
    }
}
