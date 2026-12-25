//! Opt-in session clipboard. The message window emits only sequence numbers.
//! Only a read that could not open the clipboard is retried. Writes are one-shot.
use super::formats::{self, Bitmap, Content};
use async_channel::Sender;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::RefCell,
    collections::HashMap,
    ptr::{null, null_mut},
    sync::{
        Arc, OnceLock, Weak,
        atomic::{AtomicU32, Ordering},
    },
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{
            DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*,
            Threading::GetCurrentThreadId,
        },
        UI::{
            Input::KeyboardAndMouse::{GetActiveWindow, GetFocus},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const DIB: u32 = 8; // CF_DIB
const TEXT: u32 = 13; // CF_UNICODETEXT
const FILES: u32 = 15; // CF_HDROP
const DIBV5: u32 = 17; // CF_DIBV5
const LIMIT: usize = 32_768;
pub(super) const BUSY: &str = "剪贴板忙，请稍后再试";
const CHANGED: &str = "剪贴板已变化，请重新操作";
const INACTIVE: &str = "面板或焦点已变化，未复制";
const PRIVATE: &str = "内容标记为私密，已跳过";
const INVALID: &str = "文本格式无效或长度超限";
const CLASS: *const u16 = w!("Highlighter.Native.ClipboardSession");

pub(super) fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn local_recorded(seconds: u64) -> Option<SYSTEMTIME> {
    if seconds == 0 {
        return None;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToSystemTime(file: *const FILETIME, utc: *mut SYSTEMTIME) -> i32;
        fn SystemTimeToTzSpecificLocalTime(
            zone: *const std::ffi::c_void,
            utc: *const SYSTEMTIME,
            local: *mut SYSTEMTIME,
        ) -> i32;
    }
    let ticks = seconds
        .checked_add(11_644_473_600)?
        .checked_mul(10_000_000)?;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        if FileTimeToSystemTime(&file, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0
        {
            return None;
        }
    }
    Some(local)
}

// Local calendar dates, including the current day. Compute both midnights
// separately so a daylight-saving transition need not last 24 hours.
pub(super) fn local_days(now: u64, days: u32) -> Option<[u64; 2]> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SystemTimeToFileTime(time: *const SYSTEMTIME, file: *mut FILETIME) -> i32;
        fn FileTimeToSystemTime(file: *const FILETIME, time: *mut SYSTEMTIME) -> i32;
        fn TzSpecificLocalTimeToSystemTime(
            zone: *const std::ffi::c_void,
            local: *const SYSTEMTIME,
            utc: *mut SYSTEMTIME,
        ) -> i32;
    }
    fn ticks(time: &SYSTEMTIME) -> Option<u64> {
        let mut f = FILETIME::default();
        (unsafe { SystemTimeToFileTime(time, &mut f) } != 0)
            .then(|| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime))
    }
    const DAY: u64 = 86400 * 10_000_000;
    let local = local_recorded(now)?;
    let midnight = SYSTEMTIME {
        wYear: local.wYear,
        wMonth: local.wMonth,
        wDay: local.wDay,
        ..Default::default()
    };
    let end = ticks(&midnight)?.checked_add(DAY)?;
    let unix = |v: u64| {
        let mut day = SYSTEMTIME::default();
        let mut utc = SYSTEMTIME::default();
        let f = FILETIME {
            dwLowDateTime: v as u32,
            dwHighDateTime: (v >> 32) as u32,
        };
        if unsafe {
            FileTimeToSystemTime(&f, &mut day) == 0
                || TzSpecificLocalTimeToSystemTime(null(), &day, &mut utc) == 0
        } {
            return None;
        }
        (ticks(&utc)? / 10_000_000).checked_sub(11_644_473_600)
    };
    Some([
        unix(end.checked_sub(DAY.checked_mul(days.into())?)?)?,
        unix(end)?,
    ])
}

pub(super) fn recorded_time(seconds: u64) -> Option<String> {
    let local = local_recorded(seconds)?;
    Some(format!(
        "{:02}/{:02} {:02}:{:02}",
        local.wMonth, local.wDay, local.wHour, local.wMinute
    ))
}

// Only the panel owns the read permission. A queued worker must not keep
// permission alive after stop, clear, a change of mode or window destruction.
#[derive(Default)]
pub(super) struct ReadAccess(Arc<AtomicU32>, Arc<[String]>);

#[derive(Clone)]
pub(super) struct ReadRequest {
    access: Weak<AtomicU32>,
    exclusions: Arc<[String]>,
    pub(super) sequence: u32,
    owner: Arc<OnceLock<Owner>>,
}

// Capture on the first worker attempt. A retry can only inspect the same
// revision and owner, including an initially null owner. Never hold an open
// clipboard or a thread-affine window across an await.
struct Owner {
    handle: isize,
    process: Option<(u32, u32)>,
}

impl ReadAccess {
    pub(super) fn with_exclusions(exclusions: Vec<String>) -> Self {
        Self(Arc::default(), exclusions.into())
    }
    pub(super) fn requests(&self) -> impl Fn(u32) -> ReadRequest + use<> {
        let access = Arc::downgrade(&self.0);
        let exclusions = self.1.clone();
        move |sequence| ReadRequest {
            access: access.clone(),
            exclusions: exclusions.clone(),
            sequence,
            owner: Arc::default(),
        }
    }

    fn published(&self, sequence: u32) {
        if sequence != 0 {
            self.0.store(sequence, Ordering::Release);
        }
    }
}

impl ReadRequest {
    pub(super) fn active(&self) -> bool {
        self.access.upgrade().is_some_and(|excluded| {
            self.sequence == 0 || self.sequence != excluded.load(Ordering::Acquire)
        })
    }

    fn check(&self) -> Result<(), &'static str> {
        if !self.active() {
            return Err("已取消收录");
        }
        let owner = self.owner.get_or_init(|| {
            let handle = unsafe { GetClipboardOwner() };
            Owner {
                handle: handle as isize,
                process: owner_process(handle),
            }
        });
        let handle = owner.handle as HWND;
        if unchanged(self.sequence, handle) && owner.process == owner_process(handle) {
            Ok(())
        } else {
            Err(CHANGED)
        }
    }
}

// Suppress both the temporary WM_COPY content and the restored revision.
// Notifications can arrive while the owner is still rendering its text.
fn selection_transfer(sequence: u32) -> bool {
    use platform_win::selection::{COPY_IN_PROGRESS, RESTORED_SEQUENCE};
    unsafe {
        let host = FindWindowW(platform_win::HOST, null());
        if host.is_null() {
            return false;
        }
        let owner = GetClipboardOwner();
        let source = GetPropW(host, COPY_IN_PROGRESS) as usize as u32;
        if owner == host {
            return source != 0 || sequence == GetPropW(host, RESTORED_SEQUENCE) as usize as u32;
        }
        if source == 0 {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(owner, &mut pid) != 0 && pid == source
    }
}

struct Watch {
    last: u32,
    tx: Sender<u32>,
}
impl Watch {
    fn update(&mut self, seq: u32) {
        if seq != 0 && seq != self.last {
            self.last = seq;
            if selection_transfer(seq) {
                return;
            }
            // Only the latest content can still be collected during a burst.
            let _ = self.tx.force_send(seq);
        }
    }
}
const ASK_ORDINARY: u32 = WM_APP + 55;
const ASK_ALL: u32 = WM_APP + 56;
const RESULT: u32 = WM_APP + 57;

#[derive(Clone, Copy)]
pub(super) struct ClearRequest {
    owner: usize,
    reply: isize,
    pub all: bool,
}
#[derive(Clone, Copy)]
pub(super) enum ConfigEvent {
    Reload,
    Ask(ClearRequest),
}
impl ClearRequest {
    // A window message can only request a prompt. Only the panel's own
    // confirmation dialog may authorize removing the exact displayed set.
    pub(super) fn confirm(self, count: usize) -> bool {
        use highlighter_host::home as prefs;
        let owner = self.owner as HWND;
        let mut authorized = 0;
        unsafe {
            let host = FindWindowW(platform_win::HOST, null());
            let mut pid = 0;
            let mut reply_pid = 0;
            if host.is_null()
                || GetWindowThreadProcessId(owner, &mut pid) == 0
                || GetWindowThreadProcessId(self.reply as HWND, &mut reply_pid) == 0
                || pid != reply_pid
                || SendMessageTimeoutW(
                    host,
                    prefs::COMMAND,
                    prefs::CLIP_OWNER,
                    owner as isize,
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    350,
                    &mut authorized,
                ) == 0
                || authorized != 1
                || GetForegroundWindow() != owner
            {
                return false;
            }
            let prompt = if self.all {
                platform_win::tr_format!(
                    "清空全部 {count} 条记录（含置顶）？此操作无法撤销。",
                    "Clear all {count} items including pinned items? This cannot be undone.",
                    "清空全部 {count} 筆記錄（含置頂）？此操作無法復原。"
                )
            } else {
                platform_win::tr_format!(
                    "清空 {count} 条普通记录？置顶记录保留。",
                    "Clear {count} unpinned items? Pinned items will be kept.",
                    "清空 {count} 筆一般記錄？置頂記錄會保留。"
                )
            };
            MessageBoxW(
                owner,
                platform_win::wide(&prompt).as_ptr(),
                platform_win::wide(&format!("Highlighter · {}", platform_win::locale::tr("剪贴板历史"))).as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            ) == IDYES
                && IsWindow(owner) != 0
        }
    }
    pub(super) fn finish(self, result: usize) {
        unsafe {
            PostMessageW(self.reply as HWND, RESULT, result, 0);
        }
    }
}

pub(crate) struct ReplyWindow(Window);
impl Drop for ReplyWindow {
    fn drop(&mut self) {
        let _ = REPLIES.try_with(|all| all.borrow_mut().remove(&self.0.0));
    }
}
pub(crate) fn request_clear(
    panel: HWND,
    owner: HWND,
    all: bool,
    tx: Sender<usize>,
) -> Result<ReplyWindow, &'static str> {
    let reply = ReplyWindow(Window::new()?);
    REPLIES.with_borrow_mut(|replies| replies.insert(reply.0.0, tx));
    let msg = if all { ASK_ALL } else { ASK_ORDINARY };
    if unsafe { PostMessageW(panel, msg, owner as usize, reply.0.0 as isize) } == 0 {
        return Err("剪贴板面板未响应");
    }
    Ok(reply)
}
thread_local! {
    static REPLIES:RefCell<HashMap<HWND,Sender<usize>>>=RefCell::new(HashMap::new());
    static OPTIONS:RefCell<HashMap<HWND,Sender<ConfigEvent>>>=RefCell::new(HashMap::new());
    static WATCHES: RefCell<HashMap<HWND, Watch>> = RefCell::new(HashMap::new());
}

unsafe extern "system" fn callback(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        highlighter_host::home::CLIP_STATS => super::capacity::word(wp),
        RESULT => {
            let _ = REPLIES.try_with(|all| {
                if let Ok(replies) = all.try_borrow()
                    && let Some(tx) = replies.get(&hwnd)
                {
                    let _ = tx.try_send(wp);
                }
            });
            0
        }
        ASK_ORDINARY | ASK_ALL => {
            let request = ClearRequest {
                owner: wp,
                reply: lp,
                all: msg == ASK_ALL,
            };
            let sent = OPTIONS
                .try_with(|all| {
                    all.try_borrow()
                        .ok()?
                        .get(&hwnd)?
                        .try_send(ConfigEvent::Ask(request))
                        .ok()
                })
                .ok()
                .flatten();
            if sent.is_none() {
                request.finish(3)
            }
            0
        }
        highlighter_host::home::CLIP_UPDATE => {
            let _ = OPTIONS.try_with(|all| {
                if let Ok(windows) = all.try_borrow()
                    && let Some(tx) = windows.get(&hwnd)
                {
                    if let Ok(Some(ConfigEvent::Ask(old))) = tx.force_send(ConfigEvent::Reload) {
                        old.finish(3);
                    }
                }
            });
            0
        }
        WM_CLIPBOARDUPDATE => {
            let seq = sequence();
            let _ = WATCHES.try_with(|all| {
                if let Ok(mut watches) = all.try_borrow_mut()
                    && let Some(watch) = watches.get_mut(&hwnd)
                {
                    watch.update(seq);
                }
            });
            0
        }
        WM_CLOSE => 0, // The owner drops this message-only window.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

struct Window(HWND);
impl Window {
    fn new() -> Result<Self, &'static str> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(callback),
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            };
            if instance.is_null()
                || (RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS)
            {
                return Err("无法注册剪贴板窗口");
            }
            let hwnd = CreateWindowExW(
                0,
                CLASS,
                w!(""),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err("无法创建剪贴板窗口");
            }
            Ok(Self(hwnd))
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

// Created and dropped on the GPUI message thread. No polling or worker thread.
pub(super) struct Options(Window);
pub(super) fn options(tx: Sender<ConfigEvent>) -> Result<Options, &'static str> {
    let window = Window::new()?;
    if unsafe { SetWindowTextW(window.0, highlighter_host::home::CLIP_CONTROL) } == 0 {
        return Err("无法连接剪贴板设置");
    }
    OPTIONS.with_borrow_mut(|all| all.insert(window.0, tx));
    Ok(Options(window))
}
impl Drop for Options {
    fn drop(&mut self) {
        let _ = OPTIONS.try_with(|all| all.borrow_mut().remove(&self.0.0));
    }
}

pub(super) struct Listener(Window);
pub(super) fn listen(tx: Sender<u32>) -> Result<Listener, &'static str> {
    let window = Window::new()?;
    if unsafe { AddClipboardFormatListener(window.0) } == 0 {
        return Err("无法监听剪贴板");
    }
    // Ignore any initial notification for the content present at opt-in.
    let watch = Watch {
        last: sequence(),
        tx,
    };
    WATCHES.with_borrow_mut(|all| all.insert(window.0, watch));
    Ok(Listener(window))
}
impl Drop for Listener {
    fn drop(&mut self) {
        let hwnd = self.0.0;
        let _ = WATCHES.try_with(|all| all.borrow_mut().remove(&hwnd));
        unsafe {
            RemoveClipboardFormatListener(hwnd);
        }
    }
}

struct Open;
impl Open {
    fn finish(self) -> Result<(), &'static str> {
        // The early-return path still uses Drop. Never close twice or report
        // a confirmed publication if Windows did not release the clipboard.
        std::mem::forget(self);
        if unsafe { CloseClipboard() } == 0 {
            return Err("剪贴板关闭失败，结果未确认");
        }
        Ok(())
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}
fn try_open(window: &Window) -> Option<Open> {
    // Construct the guard only on success. Dropping an eagerly constructed
    // guard on a busy result would call CloseClipboard without ownership.
    (unsafe { OpenClipboard(window.0) } != 0).then(|| Open)
}

// An old owner can already have exited. Compare the actual owner (including
// null) together with a nonzero sequence, not just one of them.
fn unchanged(expected: u32, owner: HWND) -> bool {
    expected != 0 && sequence() == expected && unsafe { GetClipboardOwner() } == owner
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Site {
    panel: isize,
    focus: isize,
}

impl Site {
    fn current(window: &gpui::Window) -> Option<Self> {
        if !window.is_window_active() || !window.is_visible() {
            return None;
        }
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        let panel = handle.hwnd.get() as HWND;
        unsafe {
            let focus = GetFocus();
            let local = |hwnd| {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, &mut pid) == GetCurrentThreadId()
                    && pid == std::process::id()
            };
            if focus.is_null()
                || GetForegroundWindow() != panel
                || GetActiveWindow() != panel
                || !local(panel)
                || IsIconic(panel) != 0
                || IsWindowVisible(panel) == 0
                || (focus != panel && (IsChild(panel, focus) == 0 || !local(focus)))
            {
                return None;
            }
            Some(Self {
                panel: panel as isize,
                focus: focus as isize,
            })
        }
    }
}

// The owner can legitimately be null. Treat it as part of the original
// snapshot even then, rather than sampling a fresh owner after preparation.
#[derive(Clone, Copy)]
pub(super) struct CopyTarget {
    site: Site,
    sequence: u32,
    owner: isize,
}

impl CopyTarget {
    pub(super) fn capture(window: &gpui::Window) -> Result<Self, &'static str> {
        let site = Site::current(window).ok_or(INACTIVE)?;
        let expected = sequence();
        let owner = unsafe { GetClipboardOwner() };
        if !unchanged(expected, owner) {
            return Err(CHANGED);
        }
        Ok(Self {
            site,
            sequence: expected,
            owner: owner as isize,
        })
    }

    fn check(&self, site: Option<Site>, sequence: u32, owner: isize) -> Result<(), &'static str> {
        if site != Some(self.site) {
            return Err(INACTIVE);
        }
        if sequence == 0 || sequence != self.sequence || owner != self.owner {
            return Err(CHANGED);
        }
        Ok(())
    }

    pub(super) fn verify(&self, window: &gpui::Window) -> Result<(), &'static str> {
        self.check(
            Site::current(window),
            sequence(),
            unsafe { GetClipboardOwner() } as isize,
        )
    }

    // After EmptyClipboard the original sequence and owner are no longer valid.
    // The same foreground panel and focused control must still own the action.
    pub(super) fn panel_active(&self, window: &gpui::Window) -> bool {
        Site::current(window) == Some(self.site)
    }
}

enum ReadBlock {
    Policy,
    Files,
    Image,
    Text,
}

fn with_bytes<T>(
    format: u32,
    block: ReadBlock,
    f: impl FnOnce(&[u8]) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    unsafe {
        let handle = GetClipboardData(format);
        if handle.is_null() {
            return Err("无法读取剪贴板数据");
        }
        let size = GlobalSize(handle);
        // Reject oversized media before locking. Never interpret a truncated
        // file list as a smaller successful collection.
        let len = match block {
            ReadBlock::Files if size > formats::MAX_DROP_BYTES => return Err("文件列表超过 256 KiB"),
            ReadBlock::Image if size > formats::MAX_DIB_BYTES => return Err("图片数据过大"),
            ReadBlock::Files | ReadBlock::Image => size,
            ReadBlock::Text => size.min((LIMIT + 1) * 2),
            ReadBlock::Policy => size.min(4),
        };
        if len == 0 {
            return Err("剪贴板数据无效");
        }
        let data = GlobalLock(handle);
        if data.is_null() {
            return Err("无法锁定剪贴板数据");
        }
        let result = f(std::slice::from_raw_parts(data.cast(), len));
        SetLastError(0);
        if GlobalUnlock(handle) == 0 && GetLastError() != 0 {
            return Err("无法释放剪贴板数据");
        }
        result
    }
}

fn allow_format(name: &str, flag: impl FnOnce() -> bool) -> bool {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "canincludeinclipboardhistory" | "canuploadtocloudclipboard" => flag(),
        "excludeclipboardcontentfrommonitorprocessing"
        | "clipboard viewer ignore"
        | "clipboardviewerignore" => false,
        _ => ![
            "keepass",
            "bitwarden",
            "1password",
            "onepassword",
            "lastpass",
            "passwordmanager",
            "password manager",
            "passwordsafe",
            "password safe",
            "concealedtype",
        ]
        .iter()
        .any(|&key| lower.contains(key)),
    }
}

// Registered file/image formats may coexist with fallback text. Do not
// silently collect a path, URL or description in place of unsupported media.
#[derive(Default)]
struct Media {
    files: bool,
    uri: bool,
    image: bool,
    first_dib: Option<u32>,
    encoded: Vec<u32>,
}
impl Media {
    fn note(&mut self, format: u32, name: &str) {
        let lower = name.to_ascii_lowercase();
        self.files |= format == FILES
            || matches!(
                lower.as_str(),
                "filename"
                    | "filenamew"
                    | "filegroupdescriptor"
                    | "filegroupdescriptorw"
                    | "filecontents"
                    | "shell idlist array"
            );
        self.uri |= lower == "text/uri-list";
        if matches!(format, DIB | DIBV5) {
            self.first_dib.get_or_insert(format);
        }
        if format >= 0xc000
            && self.encoded.len() < 4
            && matches!(
                lower.as_str(),
                "png" | "image/png" | "jfif" | "jpeg" | "jpg" | "image/jpeg" | "image/jpg"
                    | "webp" | "image/webp" | "bmp" | "image/bmp"
            )
        {
            self.encoded.push(format);
        }
        // CF_BITMAP, METAFILEPICT, TIFF, DIB, ENHMETAFILE, DIBV5 and display variants.
        self.image |= matches!(format, 2 | 3 | 6 | DIB | 14 | DIBV5 | 0x82 | 0x83 | 0x8e)
            || lower.starts_with("image/")
            || matches!(
                lower.as_str(),
                "png"
                    | "jfif"
                    | "jpeg"
                    | "jpg"
                    | "gif"
                    | "webp"
                    | "svg"
                    | "bmp"
                    | "bitmap"
                    | "dib"
                    | "tiff"
                    | "heic"
                    | "avif"
            );
    }
    fn images(&self) -> impl Iterator<Item = u32> + '_ {
        // Prefer the first advertised bitmap over a synthesized conversion.
        // A virtual file may include a shell thumbnail. Only use a separately
        // offered encoded image in that case, never its file stream or URL.
        let dibs = if self.first_dib == Some(DIBV5) {
            [DIBV5, DIB]
        } else {
            [DIB, DIBV5]
        };
        dibs.into_iter()
            .filter(move |_| !self.files)
            .chain(self.encoded.iter().copied())
    }
    fn choose(&self, media: bool, available: impl Fn(u32) -> bool) -> Result<u32, &'static str> {
        if media {
            if available(FILES) {
                return Ok(FILES);
            }
            if let Some(format) = self.images().find(|&id| available(id)) {
                return Ok(format);
            }
            if self.files || self.uri {
                return Err("仅支持 Unicode 文件列表");
            }
            if self.image {
                return Err("暂不支持此剪贴板图片格式");
            }
        }
        if available(TEXT) {
            Ok(TEXT)
        } else if media {
            Err("没有可收录的文字、图片或文件列表")
        } else {
            Err("剪贴板中没有文本")
        }
    }
}

fn check_formats(request: &ReadRequest) -> Result<Media, &'static str> {
    let mut hints = Media::default();
    let mut format = 0;
    let mut name = [0u16; 256];
    for _ in 0..128 {
        unsafe {
            SetLastError(0);
            format = EnumClipboardFormats(format);
            if format == 0 {
                return if GetLastError() == 0 {
                    Ok(hints)
                } else {
                    Err(PRIVATE)
                };
            }
            if format < 0xc000 {
                hints.note(format, "");
                continue;
            }
            let n = GetClipboardFormatNameW(format, name.as_mut_ptr(), name.len() as i32);
            if n <= 0 {
                return Err(PRIVATE);
            }
            let name = String::from_utf16(&name[..n as usize]).map_err(|_| PRIVATE)?;
            if !allow_format(&name, || {
                request.active()
                    && with_bytes(format, ReadBlock::Policy, |data| {
                        Ok(data.starts_with(&1u32.to_le_bytes()))
                    })
                    .unwrap_or(false)
            }) {
                return Err(PRIVATE);
            }
            hints.note(format, &name);
        }
    }
    Err(PRIVATE)
}

fn decode(bytes: &[u8]) -> Result<String, &'static str> {
    let mut text = Vec::new();
    for &pair in bytes.as_chunks::<2>().0.iter().take(LIMIT + 1) {
        let unit = u16::from_le_bytes(pair);
        if unit == 0 {
            if text.is_empty() {
                return Err("剪贴板文本为空");
            }
            return String::from_utf16(&text).map_err(|_| INVALID);
        }
        text.push(unit);
    }
    Err(INVALID)
}

fn owner_process(owner: HWND) -> Option<(u32, u32)> {
    if owner.is_null() {
        return None;
    }
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(owner, &mut pid) };
    (pid != 0 && thread != 0).then_some((pid, thread))
}

pub(super) fn valid_source(name: &str) -> bool {
    (5..=128).contains(&name.len())
        && name.ends_with(".exe")
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        && name.to_lowercase() == name
}

fn source_name(pid: u32) -> Option<Arc<str>> {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut path = [0u16; 1024];
        let mut n = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut n);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
        let exe = path
            .get(..n as usize)?
            .rsplit(|c| *c == 92 || *c == 47)
            .next()?;
        let name = String::from_utf16(exe).ok()?.to_lowercase();
        valid_source(&name).then(|| Arc::from(name))
    }
}

pub(super) async fn collect(
    request: &ReadRequest,
    options: u32,
    executor: &gpui::BackgroundExecutor,
) -> Result<(Content, Option<Arc<str>>), &'static str> {
    // Keep the sequence from the user's action or notification, even when
    // this work was queued and a different owner has copied in the meantime.
    request.check()?;
    // The foreground application may already have changed. Attribute only
    // to a stable clipboard owner, never to the focused window or its title.
    let source = request
        .owner
        .get()
        .and_then(|owner| owner.process)
        .and_then(|(pid, _)| source_name(pid));
    if !request.exclusions.is_empty() {
        let source = source.as_deref().ok_or("剪贴板来源无法识别，已跳过")?;
        if request.exclusions.iter().any(|name| name == source) {
            return Err("已跳过排除应用的内容");
        }
    }
    // Other listeners commonly race for the same update. Match the original
    // short backoff, then allow slower readers to finish (650 ms total wait).
    // This is event-driven: at most one active read and one newer notification.
    for delay in [0, 5, 15, 30, 60, 120, 180, 240] {
        if delay != 0 {
            request.check()?;
            executor.timer(std::time::Duration::from_millis(delay)).await;
        }
        request.check()?;
        if selection_transfer(request.sequence) {
            return Err(CHANGED);
        }
        if let Some(content) = read_once(request, options)? {
            return Ok((content, source));
        }
    }
    Err(BUSY)
}

fn read_once(request: &ReadRequest, options: u32) -> Result<Option<Content>, &'static str> {
    let window = Window::new()?;
    let Some(opened) = try_open(&window) else {
        return Ok(None);
    };
    request.check()?;
    if unsafe { GetOpenClipboardWindow() } != window.0 || selection_transfer(request.sequence) {
        return Err(CHANGED);
    }
    let media = check_formats(request)?;
    let available = |id| unsafe { IsClipboardFormatAvailable(id) != 0 };
    let format = media.choose(true, available)?;
    use highlighter_host::home as prefs;
    let (kind, block) = match format {
        FILES => (prefs::FILES, ReadBlock::Files),
        TEXT => (prefs::TEXT, ReadBlock::Text),
        _ => (prefs::IMAGES, ReadBlock::Image),
    };
    if options & kind == 0 {
        return Err("已跳过未开启的类型");
    }
    // Reading a delayed-rendered policy flag can itself change the sequence.
    request.check()?;
    if kind == prefs::IMAGES {
        // Alternate representations must belong to the same checked clipboard
        // revision. Never fall through to plain text after an image failure.
        let mut reason = "图片格式不支持或数据不完整";
        for id in media.images().filter(|&id| available(id)) {
            request.check()?;
            let result = with_bytes(id, ReadBlock::Image, |bytes| {
                request.check()?;
                if matches!(id, DIB | DIBV5) {
                    return Bitmap::from_dib(bytes).map(ImageData::Bitmap);
                }
                // Do not keep a clipboard lock while decompressing an image.
                let format = formats::encoded_format(bytes)?;
                Ok(ImageData::Encoded(format, bytes.to_vec()))
            });
            request.check()?;
            match result {
                Ok(data) => {
                    opened.finish()?;
                    let bitmap = match data {
                        ImageData::Bitmap(bitmap) => bitmap,
                        ImageData::Encoded(format, bytes) => Bitmap::from_encoded(format, &bytes)?,
                    };
                    request.check()?;
                    return Ok(Some(Content::Image(bitmap)));
                }
                Err(error) => reason = error,
            }
        }
        return Err(reason);
    }
    let content = with_bytes(format, block, |bytes| {
        // GetClipboardData may have waited on delayed rendering.
        request.check()?;
        match format {
            FILES => formats::read_files(bytes).map(Content::Files),
            TEXT => decode(bytes).map(Content::Text),
            _ => Err("不支持此格式"),
        }
    })?;
    request.check()?;
    opened.finish()?;
    Ok(Some(content))
}

enum ImageData {
    Bitmap(Bitmap),
    Encoded(image::ImageFormat, Vec<u8>),
}

fn encode(text: &str) -> Result<Vec<u16>, &'static str> {
    let mut units: Vec<_> = text.encode_utf16().take(LIMIT + 1).collect();
    if units.is_empty() || units.len() > LIMIT || units.contains(&0) {
        return Err(INVALID);
    }
    units.push(0);
    Ok(units)
}
struct Block(HGLOBAL);
impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            GlobalFree(self.0);
        }
    }
}

pub(super) struct Prepared {
    format: u32,
    block: Block,
}
// SAFETY: Only prepare_block constructs this type, after unlocking its private
// movable HGLOBAL. No pointer or HWND crosses threads. The single owner either
// frees the allocation or transfers it to Windows via SetClipboardData.
unsafe impl Send for Prepared {}

fn prepare_block(
    format: u32,
    size: usize,
    write: impl FnOnce(&mut [u8]),
) -> Result<Prepared, &'static str> {
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size);
        if handle.is_null() {
            return Err("无法准备复制内容");
        }
        let block = Block(handle);
        let data = GlobalLock(handle);
        if data.is_null() {
            return Err("无法锁定复制内容");
        }
        write(std::slice::from_raw_parts_mut(data.cast(), size));
        // The private movable block has exactly one lock. A zero return is
        // success only when GetLastError is also zero.
        SetLastError(0);
        if GlobalUnlock(handle) != 0 || GetLastError() != 0 {
            return Err("无法准备复制内容");
        }

        Ok(Prepared { format, block })
    }
}

// The ordinary 32,768 UTF-16-unit limit remains unchanged. A separately
// reviewed merge is bounded in UTF-8 bytes before allocating the Win32 block.
pub(super) fn prepare_merged(text: &str) -> Result<Prepared, &'static str> {
    if text.is_empty() || text.len() > super::merge::LIMIT || text.contains('\0') {
        return Err(INVALID);
    }
    text_block(text.encode_utf16().chain([0]).collect())
}

fn text_block(units: Vec<u16>) -> Result<Prepared, &'static str> {
    prepare_block(TEXT, units.len() * 2, |out| {
        for (pair, unit) in out.as_chunks_mut::<2>().0.iter_mut().zip(units) {
            *pair = unit.to_le_bytes();
        }
    })
}

pub(super) fn prepare(content: &Content) -> Result<Prepared, &'static str> {
    match content {
        Content::Saved(record) => prepare(&record.original()?),
        Content::Text(text) => text_block(encode(text)?),
        Content::Image(image) => prepare_block(DIB, image.dib_size(), |out| image.write_dib(out)),
        Content::Archived(photo) => {
            let image = photo.original()?;
            prepare_block(DIB, image.dib_size(), |out| image.write_dib(out))
        }
        Content::Files(files) => {
            let bytes = formats::write_files(files)?;
            prepare_block(FILES, bytes.len(), |out| out.copy_from_slice(&bytes))
        }
    }
}

// Keep the private owner alive until a paste has either finished or been cancelled.
pub(super) struct Published {
    owner: Window,
    sequence: u32,
}

impl Published {
    pub(super) fn current(&self) -> bool {
        unchanged(self.sequence, self.owner.0)
    }
}

pub(super) fn publish(
    prepared: Prepared,
    expected: &CopyTarget,
    panel: &gpui::Window,
    private: bool,
    listening: Option<&ReadAccess>,
) -> Result<Published, &'static str> {
    expected.verify(panel)?;
    let policy = platform_win::ClipboardPolicy::prepare(private)?;
    let window = Window::new()?;
    let Prepared { format, block } = prepared;
    unsafe {
        let opened = try_open(&window).ok_or(BUSY)?;
        if GetOpenClipboardWindow() != window.0 {
            return Err(CHANGED);
        }
        expected.verify(panel)?;
        if EmptyClipboard() == 0 {
            return Err("无法清空剪贴板");
        }
        // EmptyClipboard changes the sequence and owner. The policy checks our
        // new ownership on every transfer. Recheck focus before the payload.
        policy.publish(window.0, || {
            expected.panel_active(panel) && !SetClipboardData(format, block.0).is_null()
        })?;
        std::mem::forget(block); // The OS owns it only after SetClipboardData succeeds.
        // Capture our exact sequence under the lock. A different application
        // can copy immediately after CloseClipboard and must never be excluded.
        if let Some(access) = listening {
            access.published(sequence());
        }
        opened.finish()?;
        // Windows may synthesize a companion format when closing. Only
        // acknowledge the final sequence while our private owner still holds it.
        let result = Published {
            sequence: sequence(),
            owner: window,
        };
        if !result.current() {
            return Err(CHANGED);
        }
        if let Some(access) = listening {
            access.published(result.sequence);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interaction_a_listener_ignores_own_write_and_rejects_old_jobs_after_restart() {
        let access = ReadAccess::default();
        let request = access.requests();
        let ours = request(43);
        let next = request(44);
        assert!(ours.active() && next.active());
        access.published(43);
        assert!(!ours.active() && next.active());
        access.published(0);
        assert!(!ours.active());
        let queued = next.clone();
        drop(access);
        let fresh = ReadAccess::default();
        assert!(queued.check().is_err() && next.check().is_err());
        assert!(!request(44).active());
        assert!(fresh.requests()(43).active());
    }

    #[test]
    fn intent_guard_preserves_original_owner_sequence_panel_and_focus() {
        let site = Site {
            panel: 42,
            focus: 43,
        };
        let saved = CopyTarget {
            site,
            sequence: 7,
            owner: 0,
        };
        assert_eq!(saved.check(Some(site), 7, 0), Ok(()));
        assert_eq!(saved.check(Some(site), 7, 99), Err(CHANGED));
        assert_eq!(saved.check(Some(site), 8, 0), Err(CHANGED));
        assert_eq!(saved.check(Some(site), 0, 0), Err(CHANGED));
        for changed in [
            None,
            Some(Site { panel: 45, ..site }),
            Some(Site { focus: 42, ..site }),
        ] {
            assert_eq!(saved.check(changed, 7, 0), Err(INACTIVE));
        }
    }

    #[test]
    fn media_clip_priority_and_unsupported_sources() {
        let mut hints = Media::default();
        assert_eq!(hints.choose(false, |id| id == TEXT), Ok(TEXT));
        assert_eq!(hints.choose(true, |id| id == TEXT), Ok(TEXT));
        for (format, name) in [(17, ""), (0xc000, "PNG"), (0xc001, "image/webp")] {
            let mut image = Media::default();
            image.note(format, name);
            assert!(image.choose(true, |id| id == TEXT).is_err());
        }
        hints.note(DIB, "");
        assert_eq!(hints.choose(true, |id| id != FILES), Ok(DIB));
        hints.note(0xc002, "FileGroupDescriptorW");
        assert!(hints.choose(true, |id| id != FILES).is_err());
        assert_eq!(hints.choose(true, |_| true), Ok(FILES));
        assert_eq!(hints.choose(false, |_| true), Ok(TEXT));
    }

    #[test]
    fn bounded_terminated_utf16_round_trip() {
        let text = "🧪".repeat(LIMIT / 2);
        let units = encode(&text).unwrap();
        let bytes: Vec<_> = units.into_iter().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&bytes).unwrap(), text);
        assert!(encode(&(text + "中")).is_err());
        assert!(encode("前\0后").is_err());
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
        assert!(decode(&[0, 0xd8, 0, 0]).is_err());
        assert!(decode(&[0, 0]).is_err());
    }

    #[test]
    fn reject_private_markers_and_denied_history_flags() {
        for name in [
            "ExcludeClipboardContentFromMonitorProcessing",
            "Clipboard Viewer Ignore",
            "KeePassXC",
            "Bitwarden",
            "com.agilebits.onepassword",
        ] {
            assert!(!allow_format(name, || panic!("marker needs no data")));
        }
        for flag in ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
            assert!(!allow_format(flag, || false));
            assert!(allow_format(flag, || true));
        }
        assert!(allow_format("HTML Format", || panic!("unexpected read")));
    }

    #[test]
    fn notifications_ignore_initial_and_duplicate_sequences() {
        let (tx, rx) = async_channel::bounded(1);
        let mut watch = Watch { last: 7, tx };
        watch.update(7);
        watch.update(0);
        assert!(rx.is_empty());
        watch.update(8);
        watch.update(9);
        assert_eq!(rx.try_recv(), Ok(9));
        watch.update(9);
        assert!(rx.is_empty());
    }
}

#[cfg(test)]
#[test]
fn merged_text_block_preserves_every_utf16_unit_with_just_one_terminator() {
    let text = "甲👩🏽‍💻\r\nb".repeat(6000);
    let payload = prepare_merged(&text).unwrap();
    assert_eq!(payload.format, TEXT);
    let expected: Vec<_> = text.encode_utf16().chain([0]).collect();
    assert!(expected.len() > LIMIT);
    unsafe {
        let ptr = GlobalLock(payload.block.0).cast::<u16>();
        assert!(!ptr.is_null());
        assert_eq!(std::slice::from_raw_parts(ptr, expected.len()), &expected);
        GlobalUnlock(payload.block.0);
    }
}
