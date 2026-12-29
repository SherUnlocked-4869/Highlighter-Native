//! Read-only Everything IPC client and local file operations.
//!
//! Native speaks Everything's window-message protocol directly in this process.
//! Existing user instances always come first and are never terminated or
//! reconfigured. An optional bundled component is launched on demand only when
//! no instance exists, the user enabled it and both the binary and its license
//! notice are present; shutdown only closes the child this process started.
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    ffi::c_void,
    io::Read,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::null_mut,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CreateCompatibleDC, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GetDIBits, GetObjectW, HBITMAP, HDC, HGDIOBJ, RGBQUAD,
    },
    System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW},
    UI::{Shell::*, WindowsAndMessaging::*},
};
use crate::{STATE, settings::search::SearchSettings, ui_process::UiChild};

const EVERYTHING_WM_IPC: u32 = 0x0400;
const IPC_CLASS_PREFIX: &str = "EVERYTHING_TASKBAR_NOTIFICATION";
const COPYDATA_QUERY2W: u32 = 18;
const IPC_GET_MAJOR_VERSION: u32 = 0;
const IPC_GET_MINOR_VERSION: u32 = 1;
const IPC_GET_REVISION: u32 = 2;
const IPC_GET_BUILD_NUMBER: u32 = 3;
const IPC_IS_DB_LOADED: u32 = 401;

const REQ_FILE_NAME: u32 = 0x0000_0001;
const REQ_PATH: u32 = 0x0000_0002;
const REQ_EXTENSION: u32 = 0x0000_0008;
const REQ_SIZE: u32 = 0x0000_0010;
const REQ_DATE_MODIFIED: u32 = 0x0000_0040;
const REQ_ATTRIBUTES: u32 = 0x0000_0100;
const REQ_HIGHLIGHTED_NAME: u32 = 0x0000_2000;
const REQ_HIGHLIGHTED_PATH: u32 = 0x0000_4000;
const QUERY_REQUEST_FLAGS: u32 = REQ_FILE_NAME
    | REQ_PATH
    | REQ_EXTENSION
    | REQ_SIZE
    | REQ_DATE_MODIFIED
    | REQ_ATTRIBUTES
    | REQ_HIGHLIGHTED_NAME
    | REQ_HIGHLIGHTED_PATH;
const REQUEST_FLAGS_ORDER: [(u32, &str); 8] = [
    (REQ_FILE_NAME, "name"),
    (REQ_PATH, "path"),
    (REQ_EXTENSION, "extension"),
    (REQ_SIZE, "size"),
    (REQ_DATE_MODIFIED, "modifiedAt"),
    (REQ_ATTRIBUTES, "attributes"),
    (REQ_HIGHLIGHTED_NAME, "highlightedName"),
    (REQ_HIGHLIGHTED_PATH, "highlightedPath"),
];
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
const SEARCH_MATCH_PATH: u32 = 0x0000_0004;
const SORT_NAME_ASC: u32 = 1;
const SORT_NAME_DESC: u32 = 2;
const SORT_PATH_ASC: u32 = 3;
const SORT_PATH_DESC: u32 = 4;
const SORT_SIZE_ASC: u32 = 5;
const SORT_SIZE_DESC: u32 = 6;
const SORT_DATE_MODIFIED_ASC: u32 = 13;
const SORT_DATE_MODIFIED_DESC: u32 = 14;
const PROBE_SEARCH: &str = "*.exe";
const PROBE_TIMEOUT_MS: u32 = 1500;
const PROBE_FLAGS: u32 = REQ_FILE_NAME;
const QUERY_TIMEOUT_DEFAULT_MS: u64 = 5000;
const MAX_PROBED_WINDOWS: usize = 6;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BUNDLED_INSTANCE: &str = "HighlighterNative";
const BUNDLED_LICENSE: &str = "Everything-LICENSE.txt";
const QUERY_CACHE_LIMIT: usize = 24;
const PREVIEW_TEXT_MAX: usize = 512 * 1024;
const PREVIEW_IMAGE_MAX: u64 = 24 * 1024 * 1024;
const SHELL_ICON_CACHE_LIMIT: usize = 256;
static SHELL_ICON_CACHE: OnceLock<Mutex<HashMap<String, Option<Vec<u8>>>>> = OnceLock::new();
const MAX_KEYWORD_UNITS: usize = 2048;
static NEXT_QUERY_ID: AtomicU32 = AtomicU32::new(1);

#[derive(Default)]
struct BundledState {
    attempted: bool,
    failed: bool,
    child: Option<Child>,
}
static BUNDLED: OnceLock<Mutex<BundledState>> = OnceLock::new();
fn bundled_state() -> &'static Mutex<BundledState> {
    BUNDLED.get_or_init(|| Mutex::new(BundledState::default()))
}
fn bundled_candidates(dir: &Path) -> [PathBuf; 4] {
    [
        dir.join("Everything.exe"),
        dir.join("everything.exe"),
        dir.join("tools").join("Everything.exe"),
        dir.join("tools").join("everything.exe"),
    ]
}
/// A bundled executable is usable only when its redistribution license notice
/// sits beside it. Otherwise search stays in external mode.
fn bundled_resource() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    for candidate in bundled_candidates(dir) {
        if candidate.is_file()
            && candidate
                .parent()
                .map(|parent| {
                    parent
                        .join(BUNDLED_LICENSE)
                        .metadata()
                        .map(|meta| meta.is_file() && meta.len() > 0)
                        .unwrap_or(false)
                })
                .unwrap_or(false)
        {
            return Some(candidate);
        }
    }
    None
}
/// Whether the installation contains both the bundled binary and its license.
pub fn bundled_available() -> bool {
    bundled_resource().is_some()
}
fn existing_ipc_present() -> bool {
    !enumerate_ipc_windows().is_empty()
}
/// Start the managed bundled instance on demand. Existing instances always
/// win; a failed/previous launch or communication error is never retried.
fn start_bundled_if_allowed() -> bool {
    if std::env::args().any(|arg| arg == "--local-search-ui") {
        return false;
    }
    if existing_ipc_present() {
        return false;
    }
    if !SearchSettings::load().use_bundled_everything {
        return false;
    }
    let Some(program) = bundled_resource() else {
        return false;
    };
    let mut state = bundled_state().lock().unwrap_or_else(|e| e.into_inner());
    if state.attempted || state.failed {
        return false;
    }
    if existing_ipc_present() {
        return false;
    }
    state.attempted = true;
    let spawned = Command::new(program)
        .args(["-instance", BUNDLED_INSTANCE, "-minimized"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    match spawned {
        Ok(child) => {
            state.child = Some(child);
            true
        }
        Err(_) => {
            state.failed = true;
            false
        }
    }
}
/// Stop only the instance this host started; external user instances are untouched.
pub fn shutdown() {
    if let Ok(mut state) = bundled_state().lock() {
        if let Some(mut child) = state.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    pub running: bool,
    pub ipc_available: bool,
    pub db_loaded: bool,
    pub query_answered: bool,
    pub version: Option<String>,
    pub instance: Option<String>,
    pub probe_total: u32,
    pub bundled_available: bool,
}
impl Status {
    pub fn ready(&self) -> bool {
        self.running && self.db_loaded && self.query_answered
    }
    pub fn unavailable(&self) -> bool {
        self.running && !self.query_answered
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct SearchItem {
    pub name: String,
    pub path: String,
    pub extension: String,
    pub size: u64,
    pub modified_at: u64,
    pub full_path: String,
    pub is_folder: bool,
    pub highlighted_name: String,
    pub highlighted_path: String,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct QueryResult {
    pub total: u32,
    pub items: Vec<SearchItem>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuerySpec {
    pub search: String,
    pub match_path: bool,
    pub max_results: u32,
    pub sort_mode: String,
}
#[derive(Clone, Debug)]
pub struct SearchError {
    pub code: &'static str,
    pub message: String,
}
impl SearchError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}
impl std::fmt::Display for SearchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Normalize a category rule the same way the original search window does.
pub fn normalize_category_rule(rule: &str) -> String {
    let text = rule.trim();
    if text.is_empty() {
        return String::new();
    }
    if text.contains(':') || text.contains(' ') || text.contains('*') {
        return text.to_owned();
    }
    let extensions: Vec<&str> = text
        .split(|c: char| matches!(c, ';' | ',' | '，' | '；' | '、') || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| part.strip_prefix('.').unwrap_or(part))
        .collect();
    if extensions.is_empty() {
        String::new()
    } else {
        format!("ext:{}", extensions.join(";"))
    }
}

pub fn build_query(keyword: &str, rule: &str) -> String {
    let keyword = keyword.trim();
    let rule = normalize_category_rule(rule);
    if keyword.is_empty() {
        rule
    } else if rule.is_empty() {
        keyword.to_owned()
    } else {
        format!("{keyword} {rule}")
    }
}

/// With path matching on, a plain keyword searches names and full paths in two
/// batches; separators need only the path batch. The category rule rides along.
pub fn plan_search(keyword: &str, rule: &str, match_path: bool, max_results: u32, sort_mode: &str) -> Vec<QuerySpec> {
    let text = keyword.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let search = build_query(text, rule);
    let has_separator = text.contains(['\\', '/']);
    let plans: Vec<(String, bool)> = if match_path && !has_separator {
        vec![(search.clone(), false), (search, true)]
    } else {
        vec![(search, match_path && has_separator)]
    };
    plans
        .into_iter()
        .map(|(search, match_path)| QuerySpec {
            search,
            match_path,
            max_results: max_results.clamp(1, 2000),
            sort_mode: normalize_sort(sort_mode).to_owned(),
        })
        .collect()
}

fn normalize_sort(mode: &str) -> &'static str {
    match mode {
        "modified-asc" => "modified-asc",
        "name-asc" => "name-asc",
        "name-desc" => "name-desc",
        "path-asc" => "path-asc",
        "path-desc" => "path-desc",
        "size-asc" => "size-asc",
        "size-desc" => "size-desc",
        _ => "modified-desc",
    }
}
fn parse_sort(mode: &str) -> u32 {
    match normalize_sort(mode) {
        "name-asc" => SORT_NAME_ASC,
        "name-desc" => SORT_NAME_DESC,
        "path-asc" => SORT_PATH_ASC,
        "path-desc" => SORT_PATH_DESC,
        "size-asc" => SORT_SIZE_ASC,
        "size-desc" => SORT_SIZE_DESC,
        "modified-asc" => SORT_DATE_MODIFIED_ASC,
        _ => SORT_DATE_MODIFIED_DESC,
    }
}
fn item_name(item: &SearchItem) -> String {
    if !item.name.is_empty() {
        return item.name.to_lowercase();
    }
    item.full_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_lowercase()
}
/// The first hit owns the display fields (including highlights). A single
/// batch retains Everything's ordering, even for a non-default sort.
pub fn merge_results(mut batches: Vec<QueryResult>, sort_mode: &str) -> QueryResult {
    use std::collections::HashSet;
    if batches.len() == 1 {
        let mut only = batches.pop().unwrap();
        let mut seen = HashSet::with_capacity(only.items.len());
        only.items.retain(|item| {
            !item.full_path.is_empty() && seen.insert(item.full_path.to_lowercase())
        });
        return only;
    }

    let total = batches.iter().map(|b| b.total).max().unwrap_or_default();
    let sort = normalize_sort(sort_mode);
    let by_name = matches!(sort, "name-asc" | "name-desc");
    // Both deduplication and tie-breaking borrow the same lowercase strings.
    // Sort references, then move only the selected results out of the batches.
    let paths: Vec<_> = batches.iter().flat_map(|b| &b.items)
        .map(|item| item.full_path.to_lowercase()).collect();
    let mut seen = HashSet::with_capacity(paths.len());
    let mut rows = Vec::with_capacity(paths.len());
    for (item, path) in batches.iter_mut().flat_map(|b| &mut b.items).zip(&paths) {
        if !path.is_empty() && seen.insert(path.as_str()) {
            rows.push((path, by_name.then(|| item_name(item)), item));
        }
    }
    drop(seen);
    // After deduplication the path tie-breaker gives a total ordering.
    rows.sort_unstable_by(|(pa, na, a), (pb, nb, b)| {
        match sort {
            "name-asc" => na.cmp(nb),
            "name-desc" => nb.cmp(na),
            "path-asc" => pa.cmp(pb),
            "path-desc" => pb.cmp(pa),
            "size-asc" => a.size.cmp(&b.size),
            "size-desc" => b.size.cmp(&a.size),
            "modified-asc" => a.modified_at.cmp(&b.modified_at),
            _ => b.modified_at.cmp(&a.modified_at),
        }.then_with(|| pa.cmp(pb))
    });
    let items = rows.into_iter().map(|(_, _, item)| std::mem::take(item)).collect();
    QueryResult { total, items }
}

// ==================== Everything IPC bridge ====================
struct QueryTask {
    target: usize,
    query_id: u32,
    buffer: Vec<u8>,
    timeout_ms: u32,
    tx: mpsc::Sender<Result<Vec<u8>, String>>,
}
static REPLY_HWND: OnceLock<usize> = OnceLock::new();
static PENDING: OnceLock<Mutex<Option<QueryTask>>> = OnceLock::new();
static IPC_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static TARGET: OnceLock<Mutex<Option<TargetInfo>>> = OnceLock::new();
static QUERY_CACHE: OnceLock<Mutex<ResultCache>> = OnceLock::new();
mod visibility;
pub use visibility::CacheGeneration;
mod attachment;
pub use attachment::FileVersion;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CachePolicy {
    Recent,
    Refresh,
}

#[derive(Default)]
struct ResultCache(VecDeque<(QuerySpec, QueryResult, Instant)>);

impl ResultCache {
    fn clear(&mut self) {
        self.0.clear();
    }

    fn lookup(&mut self, key: &QuerySpec, policy: CachePolicy, now: Instant) -> Option<QueryResult> {
        // Evict before refreshing, including when the replacement query fails.
        self.0.retain(|(k, _, expires)| {
            now < *expires && (policy != CachePolicy::Refresh || k != key)
        });
        self.0.iter().find(|(k, _, _)| k == key).map(|(_, v, _)| v.clone())
    }

    fn insert(&mut self, key: QuerySpec, result: QueryResult, now: Instant) {
        let age = if result.items.is_empty() { 500 } else { 2_000 };
        self.0.retain(|(k, _, expires)| now < *expires && *k != key);
        self.0.push_back((key, result, now + Duration::from_millis(age)));
        while self.0.len() > QUERY_CACHE_LIMIT {
            self.0.pop_front();
        }
    }
}
const REPLY_CLASS: *const u16 = windows_sys::core::w!("Highlighter.Native.LocalSearchReply");

fn pending() -> &'static Mutex<Option<QueryTask>> {
    PENDING.get_or_init(|| Mutex::new(None))
}
fn ipc_lock() -> &'static Mutex<()> {
    IPC_LOCK.get_or_init(|| Mutex::new(()))
}
fn target_cache() -> &'static Mutex<Option<TargetInfo>> {
    TARGET.get_or_init(|| Mutex::new(None))
}
fn query_cache() -> &'static Mutex<ResultCache> {
    QUERY_CACHE.get_or_init(|| Mutex::new(ResultCache::default()))
}

unsafe extern "system" fn reply_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_APP => {
            let task = unsafe { Box::from_raw(wp as *mut QueryTask) };
            let state = pending();
            let previous = state.lock().unwrap_or_else(|e| e.into_inner()).replace(*task);
            if let Some(stale) = previous {
                let _ = stale.tx.send(Err("overrun".to_owned()));
            }
            let (target, timeout_ms, buffer) = {
                let guard = state.lock().unwrap_or_else(|e| e.into_inner());
                let Some(p) = guard.as_ref() else { return 1 };
                (p.target, p.timeout_ms, p.buffer.clone())
            };
            let copydata = COPYDATASTRUCT {
                dwData: COPYDATA_QUERY2W as usize,
                cbData: buffer.len() as u32,
                lpData: buffer.as_ptr() as *mut c_void,
            };
            let mut result = 0usize;
            let sent = unsafe {
                SendMessageTimeoutW(
                    target as HWND,
                    WM_COPYDATA,
                    hwnd as usize,
                    &copydata as *const COPYDATASTRUCT as isize,
                    SMTO_ABORTIFHUNG,
                    timeout_ms,
                    &mut result,
                )
            };
            if sent == 0 {
                if let Some(failed) = state.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    let _ = failed.tx.send(Err("send-failed".to_owned()));
                }
            }
            1
        }
        WM_COPYDATA => {
            let copydata = unsafe { &*(lp as *const COPYDATASTRUCT) };
            let reply_id = copydata.dwData as u32;
            let taken = {
                let mut guard = pending().lock().unwrap_or_else(|e| e.into_inner());
                if matches!(guard.as_ref(), Some(p) if p.query_id == reply_id) {
                    guard.take()
                } else {
                    None
                }
            };
            let Some(pending) = taken else { return 0 };
            let data = if copydata.cbData > 0 && !copydata.lpData.is_null() {
                unsafe {
                    std::slice::from_raw_parts(copydata.lpData as *const u8, copydata.cbData as usize)
                }
                .to_vec()
            } else {
                Vec::new()
            };
            let _ = pending.tx.send(Ok(data));
            1
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn spawn_reply_window() -> Result<usize, String> {
    let (tx, rx) = mpsc::channel::<usize>();
    thread::Builder::new()
        .name("local-search-ipc".into())
        .spawn(move || unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(reply_proc),
                hInstance: instance,
                lpszClassName: REPLY_CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                let _ = tx.send(0);
                return;
            }
            let hwnd = CreateWindowExW(
                0,
                REPLY_CLASS,
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if hwnd.is_null() {
                let _ = tx.send(0);
                return;
            }
            let _ = tx.send(hwnd as usize);
            let mut message = MSG::default();
            while GetMessageW(&mut message, hwnd, 0, 0) > 0 {
                DispatchMessageW(&message);
            }
        })
        .map_err(|e| e.to_string())?;
    let hwnd = rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "reply window timeout".to_owned())?;
    if hwnd == 0 {
        Err("reply window unavailable".to_owned())
    } else {
        Ok(hwnd)
    }
}
fn reply_hwnd() -> Result<usize, String> {
    let hwnd = *REPLY_HWND.get_or_init(|| spawn_reply_window().unwrap_or(0));
    if hwnd == 0 {
        Err("reply window unavailable".to_owned())
    } else {
        Ok(hwnd)
    }
}
fn send_copydata(target: usize, buffer: Vec<u8>, query_id: u32, timeout_ms: u32) -> Result<Vec<u8>, String> {
    let reply = reply_hwnd()?;
    let _guard = ipc_lock().lock().unwrap_or_else(|e| e.into_inner());
    let (tx, rx) = mpsc::channel();
    let task = Box::new(QueryTask { target, query_id, buffer, timeout_ms, tx });
    let task_ptr = Box::into_raw(task);
    let posted = unsafe { PostMessageW(reply as HWND, WM_APP, task_ptr as usize, 0) };
    if posted == 0 {
        unsafe { drop(Box::from_raw(task_ptr)); }
        return Err("send-failed".to_owned());
    }
    // The timeout covers dispatch and the asynchronous result. A silent
    // instance must not hold up every later query for an extra four seconds.
    match rx.recv_timeout(Duration::from_millis(u64::from(timeout_ms) + 250)) {
        Ok(result) => result,
        Err(_) => {
            let mut guard = pending().lock().unwrap_or_else(|e| e.into_inner());
            if matches!(guard.as_ref(), Some(p) if p.query_id == query_id) {
                guard.take();
            }
            Err("timeout".to_owned())
        }
    }
}
fn build_query_buffer(
    reply_hwnd: usize,
    search: &str,
    search_flags: u32,
    request_flags: u32,
    sort: u32,
    offset: u32,
    max_results: u32,
) -> (Vec<u8>, u32) {
    let id = NEXT_QUERY_ID.fetch_add(1, Ordering::Relaxed);
    let mut buffer = Vec::with_capacity(30 + search.len() * 2);
    buffer.extend_from_slice(&(reply_hwnd as u32).to_le_bytes());
    buffer.extend_from_slice(&id.to_le_bytes());
    buffer.extend_from_slice(&search_flags.to_le_bytes());
    buffer.extend_from_slice(&offset.to_le_bytes());
    buffer.extend_from_slice(&max_results.to_le_bytes());
    buffer.extend_from_slice(&request_flags.to_le_bytes());
    buffer.extend_from_slice(&sort.to_le_bytes());
    for unit in search.encode_utf16() {
        buffer.extend_from_slice(&unit.to_le_bytes());
    }
    buffer.extend_from_slice(&0u16.to_le_bytes());
    (buffer, id)
}
fn read_u16_string(data: &[u8], cursor: &mut usize) -> Option<String> {
    if *cursor + 4 > data.len() {
        return None;
    }
    let len = u32::from_le_bytes(data[*cursor..*cursor + 4].try_into().ok()?) as usize;
    *cursor += 4;
    let bytes = len.checked_add(1)?.checked_mul(2)?;
    if *cursor + bytes > data.len() || data[*cursor + bytes - 2..*cursor + bytes] != [0, 0] {
        return None;
    }
    let units: Vec<u16> = data[*cursor..*cursor + len * 2]
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    *cursor += bytes;
    // A malformed surrogate and a real U+FFFD must never resolve to the
    // same clipboard, drag, preview or shell target.
    if units.contains(&0) {
        return None;
    }
    String::from_utf16(&units).ok()
}
fn read_u32(data: &[u8], cursor: &mut usize) -> Option<u32> {
    if *cursor + 4 > data.len() {
        return None;
    }
    let value = u32::from_le_bytes(data[*cursor..*cursor + 4].try_into().ok()?);
    *cursor += 4;
    Some(value)
}
fn read_u64(data: &[u8], cursor: &mut usize) -> Option<u64> {
    if *cursor + 8 > data.len() {
        return None;
    }
    let value = u64::from_le_bytes(data[*cursor..*cursor + 8].try_into().ok()?);
    *cursor += 8;
    Some(value)
}
fn filetime_to_unix_ms(raw: u64) -> Option<u64> {
    if raw == 0 {
        None
    } else {
        Some((raw / 10_000).saturating_sub(11_644_473_600_000))
    }
}
fn parse_item(data: &[u8], flags: u32) -> Option<SearchItem> {
    let mut cursor = 0;
    let mut name = String::new();
    let mut path = String::new();
    let mut extension = String::new();
    let mut size = 0u64;
    let mut modified_at = 0u64;
    let mut attributes = 0u32;
    let mut highlighted_name = String::new();
    let mut highlighted_path = String::new();
    for (flag, _) in REQUEST_FLAGS_ORDER {
        if flags & flag == 0 {
            continue;
        }
        match flag {
            REQ_SIZE => size = read_u64(data, &mut cursor)?,
            REQ_DATE_MODIFIED => {
                modified_at = filetime_to_unix_ms(read_u64(data, &mut cursor)?).unwrap_or(0)
            }
            REQ_ATTRIBUTES => attributes = read_u32(data, &mut cursor)?,
            REQ_FILE_NAME => name = read_u16_string(data, &mut cursor)?,
            REQ_PATH => path = read_u16_string(data, &mut cursor)?,
            REQ_EXTENSION => extension = read_u16_string(data, &mut cursor)?,
            REQ_HIGHLIGHTED_NAME => highlighted_name = read_u16_string(data, &mut cursor)?,
            REQ_HIGHLIGHTED_PATH => highlighted_path = read_u16_string(data, &mut cursor)?,
            _ => {}
        }
    }
    if name.is_empty() {
        return None;
    }
    let full_path = if path.ends_with(['\\', '/']) {
        format!("{path}{name}")
    } else {
        format!("{path}\\{name}")
    };
    Some(SearchItem {
        name,
        path,
        extension,
        size,
        modified_at,
        full_path,
        is_folder: attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
        highlighted_name,
        highlighted_path,
    })
}

fn parse_reply(data: &[u8], expected_flags: u32) -> Result<(u32, Vec<SearchItem>), String> {
    if data.len() < 20 {
        return Err("bad-reply".to_owned());
    }
    let total = u32::from_le_bytes(data[0..4].try_into().unwrap());
    let num_items = u32::from_le_bytes(data[4..8].try_into().unwrap());
    let reply_flags = u32::from_le_bytes(data[12..16].try_into().unwrap()) & expected_flags;
    if num_items == 0 {
        return Ok((total, Vec::new()));
    }
    let required = expected_flags & (REQ_FILE_NAME | REQ_PATH);
    if reply_flags & required != required {
        return Err("bad-reply".into());
    }
    let payload = 20 + 8 * num_items as usize;
    let headers = data.get(20..payload).ok_or("bad-reply")?;
    // LIST2 has one independent byte offset per row. Decode from the back
    // so a short row cannot consume a later valid record, and an invalid
    // offset inside a good record cannot truncate it. Restore result order.
    let mut offsets: Vec<_> = headers
        .as_chunks::<8>()
        .0
        .iter()
        .take(5000)
        .enumerate()
        .filter_map(|(i, header)| {
            let start = u32::from_le_bytes(header[4..].try_into().ok()?) as usize;
            (payload..data.len())
                .contains(&start)
                .then_some((std::cmp::Reverse(start), i))
        })
        .collect();
    offsets.sort_unstable();
    offsets.dedup_by_key(|entry| entry.0);
    let mut end = data.len();
    let mut rows = Vec::with_capacity(offsets.len());
    for (std::cmp::Reverse(start), index) in offsets {
        if let Some(item) = parse_item(&data[start..end], reply_flags) {
            rows.push((index, item));
            end = start;
        }
    }
    if rows.is_empty() {
        return Err("bad-reply".into());
    }
    rows.sort_unstable_by_key(|entry| entry.0);
    Ok((total, rows.into_iter().map(|(_, item)| item).collect()))
}

fn send_ipc_command(hwnd: usize, command: u32) -> Option<usize> {
    let mut result = 0usize;
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd as HWND,
            EVERYTHING_WM_IPC,
            command as usize,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            PROBE_TIMEOUT_MS,
            &mut result,
        )
    };
    (sent != 0).then_some(result)
}
fn probe_window(hwnd: usize) -> Result<u32, String> {
    let reply = reply_hwnd()?;
    let (buffer, query_id) = build_query_buffer(reply, PROBE_SEARCH, 0, PROBE_FLAGS, SORT_NAME_ASC, 0, 1);
    let data = send_copydata(hwnd, buffer, query_id, PROBE_TIMEOUT_MS)?;
    parse_reply(&data, PROBE_FLAGS).map(|(total, _)| total)
}
unsafe extern "system" fn enum_ipc_proc(hwnd: HWND, lp: LPARAM) -> i32 {
    let results = unsafe { &mut *(lp as *mut Vec<(usize, String)>) };
    let mut buffer = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    if len > 0 {
        let class_name = String::from_utf16_lossy(&buffer[..len as usize]);
        if class_name.starts_with(IPC_CLASS_PREFIX) && results.len() < MAX_PROBED_WINDOWS {
            results.push((hwnd as usize, class_name));
        }
    }
    1
}
fn enumerate_ipc_windows() -> Vec<(usize, String)> {
    let mut results: Vec<(usize, String)> = Vec::new();
    unsafe {
        EnumWindows(Some(enum_ipc_proc), (&mut results as *mut Vec<(usize, String)>) as isize);
    }
    results
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProbeState {
    Answered(u32),
    BadReply,
    SendFailed,
    Timeout,
}
impl ProbeState {
    fn classify(probe: &Result<u32, String>) -> Self {
        match probe {
            Ok(total) => Self::Answered(*total),
            Err(message) if message == "send-failed" => Self::SendFailed,
            Err(message) if message == "timeout" => Self::Timeout,
            Err(_) => Self::BadReply,
        }
    }
    fn answered(self) -> bool {
        matches!(self, Self::Answered(_))
    }
    fn content_total(self) -> u32 {
        match self {
            Self::Answered(total) => total,
            _ => 0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CandidateSignals {
    probe: ProbeState,
    ipc_available: bool,
    db_loaded: bool,
    has_version: bool,
}
fn candidate_score(signals: &CandidateSignals) -> i64 {
    let ready_bonus = if signals.ipc_available && signals.db_loaded { 10 } else { 0 };
    if signals.probe.answered() {
        return match signals.probe {
            ProbeState::Answered(total) if total > 0 => 3000 + i64::from(total.min(100)) + ready_bonus,
            ProbeState::Answered(_) => 2000 + ready_bonus,
            _ => 1000 + ready_bonus,
        };
    }
    if signals.ipc_available && signals.db_loaded {
        200
    } else if signals.ipc_available || signals.has_version || signals.db_loaded {
        100
    } else {
        0
    }
}
fn rank_candidates(candidates: &[CandidateSignals]) -> Option<usize> {
    let mut best: Option<(usize, i64)> = None;
    for (index, signals) in candidates.iter().enumerate() {
        let score = candidate_score(signals);
        if score > 0 && best.is_none_or(|(_, best_score)| score > best_score) {
            best = Some((index, score));
        }
    }
    best.map(|(index, _)| index)
}
#[derive(Clone, Debug)]
struct TargetInfo {
    hwnd: usize,
    pid: u32,
    class_name: String,
    version: Option<(u32, u32, u32, u32)>,
    ipc_available: bool,
    db_loaded: bool,
    probe_total: u32,
    probe_answered: bool,
}
fn window_pid(hwnd: usize) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd as HWND, &mut pid) };
    pid
}

impl TargetInfo {
    fn same_instance(&self, other: &Self) -> bool {
        self.pid != 0 && self.pid == other.pid && self.hwnd == other.hwnd
            && self.class_name == other.class_name
    }
}

fn resolve_target() -> Option<TargetInfo> {
    let candidates = enumerate_ipc_windows();
    let mut signals = Vec::with_capacity(candidates.len());
    let mut snapshots = Vec::with_capacity(candidates.len());
    for (hwnd, _) in &candidates {
        let minor = send_ipc_command(*hwnd, IPC_GET_MINOR_VERSION);
        let version = minor.map(|m| {
            (
                send_ipc_command(*hwnd, IPC_GET_MAJOR_VERSION).unwrap_or(0) as u32,
                m as u32,
                send_ipc_command(*hwnd, IPC_GET_REVISION).unwrap_or(0) as u32,
                send_ipc_command(*hwnd, IPC_GET_BUILD_NUMBER).unwrap_or(0) as u32,
            )
        });
        let ipc_available = matches!(minor, Some(value) if value >= 4);
        let db_loaded_flag = send_ipc_command(*hwnd, IPC_IS_DB_LOADED).unwrap_or(0) != 0;
        let probe = ProbeState::classify(&probe_window(*hwnd));
        let probe_total = probe.content_total();
        signals.push(CandidateSignals { probe, ipc_available, db_loaded: db_loaded_flag, has_version: version.is_some() });
        snapshots.push((version, db_loaded_flag || probe_total > 0, probe_total, probe.answered()));
    }
    if let Some(index) = rank_candidates(&signals) {
        let (version, db_loaded, probe_total, probe_answered) = snapshots[index];
        let (hwnd, class_name) = candidates[index].clone();
        return Some(TargetInfo {
            hwnd,
            pid: window_pid(hwnd),
            class_name,
            version,
            ipc_available: signals[index].ipc_available,
            db_loaded,
            probe_total,
            probe_answered,
        });
    }
    candidates.first().map(|(hwnd, class_name)| TargetInfo {
        hwnd: *hwnd,
        pid: window_pid(*hwnd),
        class_name: class_name.clone(),
        version: None,
        ipc_available: false,
        db_loaded: false,
        probe_total: 0,
        probe_answered: false,
    })
}
fn target_live(target: &TargetInfo) -> bool {
    if target.pid == 0 || window_pid(target.hwnd) != target.pid {
        return false;
    }
    let mut buffer = [0u16; 256];
    let len = unsafe { GetClassNameW(target.hwnd as HWND, buffer.as_mut_ptr(), buffer.len() as i32) };
    len > 0 && String::from_utf16_lossy(&buffer[..len as usize]) == target.class_name
}
fn status_from_target(target: &TargetInfo, bundled_available: bool) -> Status {
    let version = target.version.map(|(a, b, c, d)| format!("{a}.{b}.{c}.{d}"));
    let instance = target
        .class_name
        .strip_prefix(IPC_CLASS_PREFIX)
        .map(|rest| rest.trim_start_matches('(').trim_end_matches(')'))
        .filter(|rest| !rest.is_empty())
        .map(str::to_owned);
    Status {
        running: true,
        ipc_available: target.ipc_available,
        db_loaded: target.db_loaded,
        query_answered: target.probe_answered,
        version,
        instance,
        probe_total: target.probe_total,
        bundled_available,
    }
}
/// Read-only status. Enumerates Everything IPC windows and probes the best
/// candidate; never starts, stops or reconfigures Everything.
pub fn status() -> Status {
    let available = bundled_resource().is_some();
    // Share discovery with the first typed query, including the IPC probe.
    // Only background callers enter this lock.
    let mut cache = target_cache().lock().unwrap_or_else(|e| e.into_inner());
    let resolved = resolve_target();
    if !cache.as_ref().zip(resolved.as_ref()).is_some_and(|(a, b)| a.same_instance(b))
        || resolved.as_ref().is_none_or(|t| !t.probe_answered || !t.db_loaded)
    {
        query_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    *cache = resolved;
    match cache.as_ref() {
        Some(target) => {
            status_from_target(target, available)
        }
        None => {
            Status {
                running: false,
                ipc_available: false,
                db_loaded: false,
                query_answered: false,
                version: None,
                instance: None,
                probe_total: 0,
                bundled_available: available,
            }
        }
    }
}
fn run_query_on(target: &TargetInfo, search: &str, max_results: u32, match_path: bool, sort_mode: &str) -> Result<QueryResult, SearchError> {
    let reply = reply_hwnd().map_err(|m| SearchError::new("ipc", m))?;
    let sort = parse_sort(sort_mode);
    let search_flags = if match_path { SEARCH_MATCH_PATH } else { 0 };
    let (buffer, query_id) = build_query_buffer(
        reply,
        search,
        search_flags,
        QUERY_REQUEST_FLAGS,
        sort,
        0,
        max_results,
    );
    let data = send_copydata(target.hwnd, buffer, query_id, QUERY_TIMEOUT_DEFAULT_MS as u32)
        .map_err(|message| {
            let code = match message.as_str() {
                "send-failed" | "timeout" => "communication",
                _ => "ipc",
            };
            SearchError::new(code, format!("Everything 查询失败：{message}"))
        })?;
    let (total, items) = parse_reply(&data, QUERY_REQUEST_FLAGS)
        .map_err(|m| SearchError::new("bad-reply", format!("Everything 返回了无法解析的结果：{m}")))?;
    Ok(QueryResult { total, items })
}
/// Run a normalized Everything query. Only a live parsed reply supplies
/// connection status. A cached hit cannot confirm current availability.
pub fn query_with_generation(
    mut spec: QuerySpec,
    policy: CachePolicy,
    generation: CacheGeneration,
) -> Result<(QueryResult, Option<Status>), SearchError> {
    generation.check()?;
    if spec.search.trim().is_empty() {
        return Ok((QueryResult::default(), None));
    }
    if spec.search.encode_utf16().count() > MAX_KEYWORD_UNITS {
        return Err(SearchError::new("too-long", "查询内容过长"));
    }
    spec.max_results = spec.max_results.clamp(1, 2000);
    spec.sort_mode = normalize_sort(&spec.sort_mode).to_owned();
    let mut target = {
        let mut cache = target_cache().lock().unwrap_or_else(|e| e.into_inner());
        generation.check()?;
        match cache.clone().filter(target_live) {
            Some(t) => {
                if t.probe_answered && t.db_loaded {
                    let mut hits = query_cache().lock().unwrap_or_else(|e| e.into_inner());
                    generation.check()?;
                    if let Some(result) = hits.lookup(&spec, policy, Instant::now()) {
                        return Ok((result, None));
                    }
                }
                t
            }
            None => {
                query_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
                let resolved = resolve_target().ok_or_else(|| SearchError::new("not-running", "未检测到运行中的 Everything，请先安装并启动 Everything"))?;
                *cache = Some(resolved.clone());
                resolved
            }
        }
    };
    let mut retried = false;
    let result = loop {
        generation.check()?;
        match run_query_on(&target, &spec.search, spec.max_results, spec.match_path, &spec.sort_mode) {
            Ok(result) => break result,
            Err(error) if error.code == "communication" && !retried => {
                retried = true;
                let mut cache = target_cache().lock().unwrap_or_else(|e| e.into_inner());
                generation.check()?;
                query_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
                *cache = resolve_target();
                let Some(next) = cache.clone() else {
                    return Err(SearchError::new("not-running", "Everything 已停止运行"));
                };
                if next.same_instance(&target) && !next.probe_answered { return Err(error); }
                target = next;
            }
            Err(error) => return Err(error),
        }
    };
    target.probe_answered = true;
    target.db_loaded |= result.total > 0;
    let status = status_from_target(&target, bundled_available());
    let mut current = target_cache().lock().unwrap_or_else(|e| e.into_inner());
    generation.check()?;
    if current.as_ref().is_some_and(|t| t.same_instance(&target)) && status.ready() {
        *current = Some(target);
        query_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert_live(spec, &result, Instant::now(), || {
                generation == CacheGeneration::current()
            });
    }
    Ok((result, Some(status)))
}

// ==================== Shell icons and image decoding ====================
fn icon_cache() -> &'static Mutex<HashMap<String, Option<Vec<u8>>>> {
    SHELL_ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}
fn icon_cache_key(path: &std::path::Path, meta: &std::fs::Metadata) -> String {
    if meta.is_dir() {
        return "dir".to_owned();
    }
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "exe" | "lnk" | "ico" | "url" | "cur" | "cpl" | "scr" | "msi" => {
            format!("path:{}", path.to_string_lossy().to_lowercase())
        }
        "" => "file".to_owned(),
        _ => format!("ext:{extension}"),
    }
}
fn bitmap_size(bitmap: HBITMAP, dc: HDC) -> Option<(i32, i32)> {
    let mut info = BITMAP::default();
    let read = unsafe {
        GetObjectW(
            bitmap as HGDIOBJ,
            size_of::<BITMAP>() as i32,
            (&mut info as *mut BITMAP).cast(),
        )
    };
    (read != 0 && info.bmWidth > 0 && info.bmHeight > 0 && !dc.is_null())
        .then_some((info.bmWidth, info.bmHeight))
}
fn icon_to_png(icon: HICON) -> Option<Vec<u8>> {
    let mut info = ICONINFO::default();
    if unsafe { GetIconInfo(icon, &mut info) } == 0 {
        return None;
    }
    let result = (|| {
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        if dc.is_null() {
            return None;
        }
        let png = (|| {
            if info.hbmColor.is_null() {
                return None;
            }
            let (width, height) = bitmap_size(info.hbmColor, dc)?;
            if width > 256 || height > 256 {
                return None;
            }
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            };
            let mut pixels = vec![0u8; width as usize * height as usize * 4];
            let lines = unsafe {
                GetDIBits(
                    dc,
                    info.hbmColor,
                    0,
                    height as u32,
                    pixels.as_mut_ptr().cast(),
                    &mut bmi,
                    DIB_RGB_COLORS,
                )
            };
            if lines == 0 {
                return None;
            }
            let mut has_alpha = pixels.chunks_exact(4).any(|pixel| pixel[3] != 0);
            if !has_alpha && !info.hbmMask.is_null() && !info.hbmColor.is_null() {
                #[repr(C)]
                struct MonoInfo {
                    header: BITMAPINFOHEADER,
                    colors: [RGBQUAD; 2],
                }
                let row_bytes = ((width as usize + 31) / 32) * 4;
                let mut mask = vec![0u8; row_bytes * height as usize];
                let mut mono = MonoInfo {
                    header: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width,
                        biHeight: -height,
                        biPlanes: 1,
                        biBitCount: 1,
                        biCompression: BI_RGB,
                        biClrUsed: 2,
                        ..Default::default()
                    },
                    colors: [
                        RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 },
                        RGBQUAD { rgbBlue: 255, rgbGreen: 255, rgbRed: 255, rgbReserved: 0 },
                    ],
                };
                let copied = unsafe {
                    GetDIBits(
                        dc,
                        info.hbmMask,
                        0,
                        height as u32,
                        mask.as_mut_ptr().cast(),
                        &mut mono as *mut MonoInfo as *mut BITMAPINFO,
                        DIB_RGB_COLORS,
                    )
                };
                if copied != 0 {
                    has_alpha = true;
                    for y in 0..height as usize {
                        for x in 0..width as usize {
                            let bit = (mask[y * row_bytes + x / 8] >> (7 - (x & 7))) & 1;
                            pixels[(y * width as usize + x) * 4 + 3] = if bit == 1 { 0 } else { 255 };
                        }
                    }
                }
            }
            if !has_alpha {
                for pixel in pixels.chunks_exact_mut(4) {
                    pixel[3] = 255;
                }
            }
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            let mut out = Vec::new();
            let mut encoder = png::Encoder::new(&mut out, width as u32, height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Fast);
            let mut writer = encoder.write_header().ok()?;
            writer.write_image_data(&pixels).ok()?;
            writer.finish().ok()?;
            Some(out)
        })();
        unsafe { DeleteDC(dc) };
        png
    })();
    unsafe {
        if !info.hbmColor.is_null() {
            DeleteObject(info.hbmColor as HGDIOBJ);
        }
        if !info.hbmMask.is_null() {
            DeleteObject(info.hbmMask as HGDIOBJ);
        }
    }
    result
}
/// Extract the per-file shell icon on demand as encoded PNG bytes. Results are
/// cached by folder/file type (or full path for custom-icon file types).
pub fn shell_icon(target: &str) -> Option<Vec<u8>> {
    let path = path_string(target)?;
    let meta = std::fs::metadata(&path).ok()?;
    let key = icon_cache_key(&path, &meta);
    if let Some(hit) = icon_cache().lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return hit.clone();
    }
    let wide = wide_path(&path);
    let mut info = SHFILEINFOW::default();
    let found = unsafe {
        SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    let icon = if found != 0 && !info.hIcon.is_null() {
        let png = icon_to_png(info.hIcon);
        unsafe { DestroyIcon(info.hIcon) };
        png
    } else {
        None
    };
    {
        let mut cache = icon_cache().lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= SHELL_ICON_CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(key, icon.clone());
    }
    icon
}
// ==================== File actions and Quick Look ====================
#[derive(Debug, Default)]
pub struct Preview {
    pub ok: bool,
    pub kind: &'static str,
    pub reason: Option<&'static str>,
    pub name: String,
    pub path: String,
    pub extension: String,
    pub size: u64,
    pub modified_at: u64,
    pub text: String,
    pub json: JsonLayout,
    pub normalized: bool,
    pub lossy: bool,
    pub truncated: bool,
    pub limit_bytes: u64,
    pub image: Option<Vec<u8>>,
}
impl Preview {
    fn info(self, reason: &'static str) -> Self {
        Self { reason: Some(reason), ..self }
    }

    fn unreadable(self) -> Self {
        Self { ok: false, reason: Some("unreadable"), ..self }
    }
}

fn path_string(input: &str) -> Option<PathBuf> {
    let value = input.trim();
    if value.is_empty() || value.contains('\0') {
        return None;
    }
    let path = PathBuf::from(value);
    path.is_absolute().then_some(path)
}
fn wide_path(path: &std::path::Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}
fn shell_open(path: &std::path::Path) -> bool {
    let verb = windows_sys::core::w!("open");
    let wide = wide_path(path);
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            verb,
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    result as isize > 32
}
/// Open a result with the Windows shell. Only absolute existing paths are accepted.
pub fn open_path(target: &str) -> Result<(), &'static str> {
    let path = path_string(target).ok_or("无效的文件路径")?;
    if shell_open(&path) { Ok(()) } else { Err("无法打开该路径") }
}
/// Reveal a result in Explorer. Only absolute existing paths are accepted.
pub fn reveal_path(target: &str) -> Result<(), &'static str> {
    let path = path_string(target).ok_or("无效的文件路径")?;
    if !path.exists() {
        return Err("路径已不存在");
    }
    let wide = wide_path(&path);
    unsafe {
        let pidl = ILCreateFromPathW(wide.as_ptr());
        if pidl.is_null() {
            return Err("无法定位该路径");
        }
        let hr = SHOpenFolderAndSelectItems(pidl, 0, std::ptr::null(), 0);
        ILFree(pidl);
        if hr >= 0 {
            Ok(())
        } else {
            // Some shell configurations reject the folder-and-select call;
            // fall back to opening Explorer on the containing folder.
            let folder = path.parent().unwrap_or(&path);
            if shell_open(folder) {
                Ok(())
            } else {
                Err("无法打开所在目录")
            }
        }
    }
}
fn metadata_for(path: &std::path::Path, meta: &std::fs::Metadata) -> Preview {
    Preview {
        ok: true,
        kind: "info",
        limit_bytes: PREVIEW_TEXT_MAX as u64,
        name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        path: path.to_string_lossy().into_owned(),
        extension: path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default(),
        size: meta.len(),
        modified_at: meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis().min(u128::from(u64::MAX)) as u64),
        ..Default::default()
    }
}
fn preview_kind(extension: &str, name: &str) -> &'static str {
    match extension {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" | "avif" => "image",
        "json" | "webmanifest" => "json",
        "md" | "markdown" | "mdx" | "mdown" | "mkd" => "markdown",
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "vue" | "svelte" | "css" | "scss"
        | "less" | "html" | "htm" | "xml" | "xaml" | "py" | "java" | "c" | "h" | "cc"
        | "cpp" | "cxx" | "hpp" | "cs" | "go" | "rs" | "rb" | "php" | "sh" | "bash"
        | "zsh" | "ps1" | "psm1" | "bat" | "cmd" | "sql" | "yaml" | "yml" | "toml"
        | "ini" | "conf" | "cfg" | "properties" | "env" | "lua" | "kt" | "kts" | "swift"
        | "dart" | "r" | "pl" | "scala" | "gradle" | "m" | "mm" => "code",
        "txt" | "text" | "log" | "csv" | "tsv" | "rst" | "nfo" | "srt" | "vtt" | "ics"
        | "desktop" | "gitignore" | "gitattributes" | "editorconfig" => "text",
        _ => match name.to_lowercase().as_str() {
            "readme" | "license" | "licence" | "changelog" | "authors" | "notice" | "makefile"
            | "dockerfile" | "procfile" | ".gitignore" | ".gitattributes" | ".editorconfig" | ".env" => "text",
            _ => match name.rsplit_once('.') {
                Some((stem, _)) if matches!(stem.to_lowercase().as_str(), "readme" | "license" | "licence" | "changelog" | "authors" | "notice" | "makefile" | "dockerfile" | "procfile") => "text",
                _ => "info",
            },
        },
    }
}
mod text;
pub use text::JsonLayout;
// The file may have grown or been replaced after metadata(). Never hand a
// partial image to a codec. One sentinel byte detects growth even at the cap.
fn read_image(file: impl Read, expected: u64) -> Result<Vec<u8>, &'static str> {
    if expected > PREVIEW_IMAGE_MAX {
        return Err("image-too-large");
    }
    let mut bytes = Vec::with_capacity(expected as usize + 1);
    file.take(expected + 1).read_to_end(&mut bytes).map_err(|_| "unreadable")?;
    match bytes.len() as u64 {
        0 => Err("empty"),
        n if n > PREVIEW_IMAGE_MAX => Err("image-too-large"),
        n if n != expected => Err("unreadable"),
        _ => Ok(bytes),
    }
}

/// Bounded read-only Quick Look input. All image formats, including AVIF,
/// are decoded from these bytes by the same background preview job.
pub fn preview_file(target: &str) -> Preview {
    let fail = |reason| Preview {
        kind: "info",
        reason: Some(reason),
        path: target.to_owned(),
        limit_bytes: PREVIEW_TEXT_MAX as u64,
        ..Default::default()
    };
    let Some(path) = path_string(target) else { return fail("invalid-path") };
    let Ok(stat) = std::fs::metadata(&path) else { return fail("missing") };
    let mut preview = metadata_for(&path, &stat);
    if stat.is_dir() { return preview.info("directory"); }
    if !stat.is_file() { return preview.info("unsupported"); }
    let kind = preview_kind(&preview.extension, &preview.name);
    if kind == "info" { return preview.info("unsupported"); }
    if kind == "image" {
        preview.limit_bytes = PREVIEW_IMAGE_MAX;
        if preview.size > PREVIEW_IMAGE_MAX { return preview.info("image-too-large"); }
        let Ok(file) = std::fs::File::open(&path) else { return preview.unreadable() };
        return match read_image(file, preview.size) {
            Ok(bytes) => Preview { kind, image: Some(bytes), ..preview },
            Err("unreadable") => preview.unreadable(),
            Err(reason) => preview.info(reason),
        };
    }

    let Ok(file) = std::fs::File::open(&path) else {
        return preview.unreadable();
    };
    text::read(file, kind, preview)
}

pub const PANEL_PROPERTY: *const u16 = windows_sys::core::w!("Highlighter.Native.LocalSearchPanel");
pub const PANEL_MONITOR: *const u16 = windows_sys::core::w!("Highlighter.Native.LocalSearchMonitor");
pub const PRESENT_PANEL: u32 = WM_APP + 141;

unsafe extern "system" fn find_child_window(hwnd: HWND, lp: isize) -> i32 {
    let search = unsafe { &mut *(lp as *mut (u32, usize)) };
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    // The process also owns GPUI helper windows and an Everything reply window.
    if pid == search.0 && unsafe { GetPropW(hwnd, PANEL_PROPERTY) } == hwnd {
        search.1 = hwnd as usize;
        0
    } else {
        1
    }
}
fn child_window(pid: u32) -> Option<HWND> {
    let mut search = (pid, 0usize);
    unsafe { EnumWindows(Some(find_child_window), (&mut search as *mut (u32, usize)) as isize) };
    (search.1 != 0).then_some(search.1 as HWND)
}
/// Show the existing search panel or launch one owned UI child. Only the user
/// action path calls this; game mode is checked by the dispatch/tray/hotkey gates.
pub(crate) fn open(host: HWND) {
    // Capture the invocation display before starting Everything or the UI.
    // Only the monitor handle survives the gesture, never a cursor history.
    unsafe {
        use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
        let mut point = POINT::default();
        RemovePropW(host, PANEL_MONITOR);
        if GetCursorPos(&mut point) != 0 {
            SetPropW(host, PANEL_MONITOR, MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST));
        }
    }
    let running = STATE.with_borrow_mut(|state| {
        if state.search.as_ref().is_some_and(UiChild::exited) {
            state.search = None;
        }
        state.search.as_ref().map(UiChild::id)
    });
    if let Some(pid) = running {
        // An opening child will present itself once its window is ready.
        unsafe { AllowSetForegroundWindow(pid) };
        if let Some(hwnd) = child_window(pid) {
            unsafe { PostMessageW(hwnd, PRESENT_PANEL, 0, 0) };
        }
        return;
    }
    let _ = start_bundled_if_allowed();
    let spawned = std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name("highlighter-native.exe"))
        .and_then(|program| UiChild::spawn(&program, &["--local-search-ui"], false).ok());
    match spawned {
        Some(child) => {
            unsafe { AllowSetForegroundWindow(child.id()) };
            STATE.with_borrow_mut(|state| state.search = Some(child));
        }
        None => crate::tools::surface_notice("无法启动本地搜索"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_buffer_matches_everything_list2_layout() {
        let (buffer, id) = build_query_buffer(0x1234_5678, "中文", 0, REQ_FILE_NAME, SORT_NAME_ASC, 0, 5);
        assert_ne!(id, 0);
        assert_eq!(u32::from_le_bytes(buffer[0..4].try_into().unwrap()), 0x1234_5678);
        assert_eq!(u32::from_le_bytes(buffer[4..8].try_into().unwrap()), id);
        assert_eq!(u32::from_le_bytes(buffer[12..16].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(buffer[20..24].try_into().unwrap()), REQ_FILE_NAME);
        let units: Vec<u16> = buffer[28..].chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
        assert_eq!(String::from_utf16_lossy(&units[..2]), "中文");
        assert_eq!(units[2], 0);
    }

    fn push_string(out: &mut Vec<u8>, value: &str) {
        out.extend_from_slice(&(value.encode_utf16().count() as u32).to_le_bytes());
        for unit in value.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    fn sample_reply() -> Vec<u8> {
        let mut payload = Vec::new();
        push_string(&mut payload, "report.pdf");
        push_string(&mut payload, "C:\\Users\\Demo\\Docs");
        push_string(&mut payload, "pdf");
        payload.extend_from_slice(&1024u64.to_le_bytes());
        payload.extend_from_slice(&(116_444_736_000_000_000u64 + 5_000_000).to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        push_string(&mut payload, "report.pdf");
        push_string(&mut payload, "C:\\Users\\Demo\\Docs\\report.pdf");
        let mut data = Vec::new();
        data.extend_from_slice(&7u32.to_le_bytes());
        data.extend_from_slice(&1u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&QUERY_REQUEST_FLAGS.to_le_bytes());
        data.extend_from_slice(&SORT_DATE_MODIFIED_DESC.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&28u32.to_le_bytes());
        data.extend_from_slice(&payload);
        data
    }
    #[test]
    fn reply_parses_fields_and_rejects_truncated_payload() {
        let data = sample_reply();
        let (total, items) = parse_reply(&data, QUERY_REQUEST_FLAGS).unwrap();
        assert_eq!(total, 7);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "report.pdf");
        assert_eq!(items[0].full_path, "C:\\Users\\Demo\\Docs\\report.pdf");
        assert_eq!(items[0].size, 1024);
        assert_eq!(items[0].modified_at, 500);
        assert!(!items[0].is_folder);
        assert!(parse_reply(&data[..data.len() - 3], QUERY_REQUEST_FLAGS).is_err());
        assert!(parse_reply(&data[..12], QUERY_REQUEST_FLAGS).is_err());
    }

    fn two_field_reply(rows: &[(&str, &str)]) -> (Vec<u8>, Vec<usize>) {
        let mut data = vec![0u8; 20 + 8 * rows.len()];
        let count = (rows.len() as u32).to_le_bytes();
        data[..4].copy_from_slice(&count);
        data[4..8].copy_from_slice(&count);
        data[12..16].copy_from_slice(&(REQ_FILE_NAME | REQ_PATH).to_le_bytes());
        let mut offsets = Vec::new();
        for (i, (name, path)) in rows.iter().enumerate() {
            let start = data.len();
            data[24 + 8 * i..28 + 8 * i].copy_from_slice(&(start as u32).to_le_bytes());
            offsets.push(start);
            push_string(&mut data, name);
            push_string(&mut data, path);
        }
        (data, offsets)
    }

    #[test]
    fn invalid_utf16_never_redirects_to_a_literal_replacement_character() {
        let (mut data, positions) = two_field_reply(&[
            ("before", "C:\\A"),
            ("�.txt", "C:\\B"),
            ("�.txt", "C:\\B"),
            ("a", "C:\\�"),
            ("a", "C:\\�"),
            ("📎", "C:\\D"),
        ]);
        let name = positions[1] + 4;
        data[name..name + 2].copy_from_slice(&0xd800u16.to_le_bytes());
        let folder = positions[3] + 8 + 4 + 6;
        data[folder..folder + 2].copy_from_slice(&0xdc00u16.to_le_bytes());
        let (total, items) = parse_reply(&data, QUERY_REQUEST_FLAGS).unwrap();
        assert_eq!(total, 6);
        assert_eq!(
            items
                .iter()
                .map(|item| item.full_path.as_str())
                .collect::<Vec<_>>(),
            [r"C:\A\before", r"C:\B\�.txt", r"C:\�\a", r"C:\D\📎"]
        );
    }

    #[test]
    fn short_rows_bad_offsets_and_missing_terminators_leave_valid_neighbors_in_order() {
        let (data, positions) =
            two_field_reply(&[("one", "C:\\A"), ("bad", "C:\\B"), ("three", "C:\\C")]);
        let names = |bytes: &[u8]| {
            parse_reply(bytes, QUERY_REQUEST_FLAGS)
                .unwrap()
                .1
                .into_iter()
                .map(|item| item.name)
                .collect::<Vec<_>>()
        };
        for bad in [0, 28, positions[0] + 1, data.len(), u32::MAX as usize] {
            let mut reply = data.clone();
            reply[32..36].copy_from_slice(&(bad as u32).to_le_bytes());
            assert_eq!(names(&reply), ["one", "three"]);
        }
        let mut bad = data.clone();
        bad[positions[2] - 2] = b'!'; // missing path terminator
        assert_eq!(names(&bad), ["one", "three"]);
        let mut bad = data.clone();
        bad[positions[1] + 4..positions[1] + 6].copy_from_slice(&0u16.to_le_bytes());
        assert_eq!(names(&bad), ["one", "three"]);
        let mut short = data.clone();
        short.drain(positions[2] - 3..positions[2]);
        short[40..44].copy_from_slice(&((positions[2] - 3) as u32).to_le_bytes());
        assert_eq!(names(&short), ["one", "three"]);
        assert_eq!(names(&data[..data.len() - 1]), ["one", "bad"]);
        let mut swapped = data.clone();
        swapped[24..28].copy_from_slice(&(positions[2] as u32).to_le_bytes());
        swapped[40..44].copy_from_slice(&(positions[0] as u32).to_le_bytes());
        assert_eq!(names(&swapped), ["three", "bad", "one"]);
        assert!(parse_reply(&data[..43], QUERY_REQUEST_FLAGS).is_err());
    }

    #[test]
    fn same_instance_changes_refresh_both_batches_even_before_expiry() {
        let mut cache = ResultCache::default();
        let now = Instant::now();
        let sample = parse_reply(&sample_reply(), QUERY_REQUEST_FLAGS).unwrap().1.remove(0);
        let specs = plan_search("demo", "", true, 60, "name-asc");
        let mut calls = 0;
        let mut fetch = |policy, at, n: usize, name: &str| {
            for spec in &specs {
                if let Some(hit) = cache.lookup(spec, policy, at) {
                    assert_eq!(hit.items.len(), n);
                    assert!(hit.items.iter().all(|v| v.name == name));
                } else {
                    calls += 1;
                    let mut item = sample.clone();
                    item.name = name.to_owned();
                    cache.insert(spec.clone(), QueryResult { total: n as u32, items: vec![item; n] }, at);
                }
            }
            calls
        };
        use CachePolicy::*;
        assert_eq!(fetch(Recent, now, 1, "demo"), 2);
        assert_eq!(fetch(Recent, now, 1, "demo"), 2);
        assert_eq!(fetch(Refresh, now, 2, "demo"), 4);
        assert_eq!(fetch(Refresh, now, 2, "renamed"), 6);
        assert_eq!(fetch(Recent, now, 2, "renamed"), 6);
        assert_eq!(fetch(Refresh, now, 0, ""), 8);
        assert_eq!(fetch(Recent, now + Duration::from_millis(500), 1, "back"), 10);
        assert_eq!(fetch(Recent, now + Duration::from_millis(2499), 1, "back"), 10);
        assert_eq!(fetch(Recent, now + Duration::from_millis(2500), 0, ""), 12);
    }

    #[test]
    fn refresh_failure_cannot_reuse_old_hit_or_another_process() {
        let mut cache = ResultCache::default();
        let now = Instant::now();
        for n in 0..32 {
            let spec = plan_search(&n.to_string(), "", false, 60, "name-asc").remove(0);
            cache.insert(spec, QueryResult::default(), now);
        }
        assert_eq!(cache.0.len(), QUERY_CACHE_LIMIT);
        let latest = &plan_search("31", "", false, 60, "name-asc")[0];
        assert!(cache.lookup(latest, CachePolicy::Refresh, now).is_none());
        assert!(cache.lookup(latest, CachePolicy::Recent, now).is_none());
        let target = TargetInfo {
            hwnd: 10, pid: 20, class_name: "example".into(), version: None,
            ipc_available: true, db_loaded: true, probe_total: 0, probe_answered: true,
        };
        assert!(!target.same_instance(&TargetInfo { pid: 21, ..target.clone() }));
        assert!(target.same_instance(&target));
    }

    #[test]
    fn query_planning_and_merge_follow_original_rules() {
        assert_eq!(normalize_category_rule("xls;xlsx"), "ext:xls;xlsx");
        assert_eq!(normalize_category_rule("xls; xlsx"), "xls; xlsx");
        assert_eq!(normalize_category_rule("ext:pdf"), "ext:pdf");
        assert_eq!(build_query("报告", "ext:pdf"), "报告 ext:pdf");
        let plain = plan_search("report", "ext:pdf", true, 600, "modified-desc");
        assert_eq!(plain.len(), 2);
        assert!(!plain[0].match_path && plain[1].match_path);
        assert_eq!(plain[0].search, "report ext:pdf");
        let with_slash = plan_search("docs/report", "", true, 600, "bogus");
        assert_eq!(with_slash.len(), 1);
        assert!(with_slash[0].match_path);
        assert_eq!(with_slash[0].sort_mode, "modified-desc");
        assert!(plan_search("   ", "", true, 600, "modified-desc").is_empty());
        let item = |name: &str, size: u64, path: &str| SearchItem {
            name: name.into(), path: String::new(), extension: String::new(), size, modified_at: 0,
            full_path: path.into(), is_folder: false, highlighted_name: String::new(), highlighted_path: String::new(),
        };
        let merged = merge_results(vec![
            QueryResult { total: 2, items: vec![item("B", 2, "C:\\b"), item("A", 9, "C:\\a")] },
            QueryResult { total: 5, items: vec![item("A", 9, "c:\\A"), item("C", 1, "C:\\c")] },
        ], "size-desc");
        assert_eq!(merged.total, 5);
        assert_eq!(merged.items.len(), 3);
        assert_eq!(merged.items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), vec!["A", "B", "C"]);
    }
    #[test]
    fn merged_order_uses_first_hit_fallback_names_and_stable_ties() {
        let item = |path: &str, name: &str, size, modified_at| SearchItem {
            full_path: path.into(), name: name.into(), size, modified_at,
            highlighted_name: format!("hit-{path}"), ..Default::default()
        };
        let a = QueryResult { total: 12, items: vec![
            item("D:/Z", "", 1, 2), item("C:\\Ä", "b", 1, 3),
            item("c:\\ä", "ignored", 99, 99), item("", "invalid", 99, 99),
        ] };
        let b = QueryResult { total: 18, items: vec![
            item("C:\\A", "", 3, 2), item("c:\\Ä", "ignored", 99, 99),
            item("E:/f", "B", 2, 1),
        ] };
        let paths = |r: QueryResult| r.items.into_iter().map(|i| i.full_path).collect::<Vec<_>>();
        let (z, mid, first, last) = ("D:/Z", "C:\\Ä", "C:\\A", "E:/f");
        assert_eq!(paths(merge_results(vec![a.clone()], "name-asc")), [z, mid]);
        for (sort, expected) in [
            ("name-asc", [first, mid, last, z]), ("name-desc", [z, mid, last, first]),
            ("path-asc", [first, mid, z, last]), ("path-desc", [last, z, mid, first]),
            ("size-asc", [mid, z, last, first]), ("size-desc", [first, last, mid, z]),
            ("modified-asc", [last, first, z, mid]), ("modified-desc", [mid, first, z, last]),
            ("invalid", [mid, first, z, last]),
        ] {
            let result = merge_results(vec![a.clone(), b.clone()], sort);
            assert_eq!(result.total, 18);
            let kept = result.items.iter().find(|i| i.full_path == mid).unwrap();
            assert_eq!(kept.highlighted_name, "hit-C:\\Ä");
            assert_eq!(paths(result), expected, "{sort}");
        }
        assert!(merge_results(Vec::new(), "name-asc").items.is_empty());
    }

    #[test]
    fn candidate_rank_prefers_answering_index() {
        let yes = CandidateSignals { probe: ProbeState::Answered(0), ipc_available: true, db_loaded: true, has_version: true };
        let silent = CandidateSignals { probe: ProbeState::Timeout, ipc_available: true, db_loaded: true, has_version: true };
        assert!(candidate_score(&yes) > candidate_score(&silent));
        let ranked = rank_candidates(&[silent, yes]);
        assert_eq!(ranked, Some(1));
        let none = rank_candidates(&[CandidateSignals { probe: ProbeState::Timeout, ipc_available: false, db_loaded: false, has_version: false }]);
        assert_eq!(none, None);
    }
    #[test]
    fn preview_image_read_rechecks_length_before_decode() {
        assert_eq!(read_image(&b"abc"[..], 3).unwrap(), b"abc");
        assert_eq!(read_image(&b""[..], 0), Err("empty"));
        assert_eq!(read_image(&b"a"[..], 2), Err("unreadable"));
        let mut source = std::io::Cursor::new(b"larger after stat");
        assert_eq!(read_image(&mut source, PREVIEW_IMAGE_MAX + 1), Err("image-too-large"));
        assert_eq!(source.position(), 0);
        assert_eq!(read_image(&mut source, 4), Err("unreadable"));
        assert_eq!(source.position(), 5);
        let mut growing = std::io::repeat(0).take(PREVIEW_IMAGE_MAX + 2);
        assert_eq!(read_image(&mut growing, PREVIEW_IMAGE_MAX), Err("image-too-large"));
        assert_eq!(growing.limit(), 1);
    }
    #[test]
    fn preview_decoding_and_classification_are_bounded() {
        assert_eq!(preview_kind("png", "photo.PNG"), "image");
        assert_eq!(preview_kind("avif", "photo.avif"), "image");
        let candidates = bundled_candidates(Path::new("C:\\App"));
        assert_eq!(candidates.len(), 4);
        assert!(candidates[0].ends_with("Everything.exe"));
        assert!(candidates[3].ends_with(Path::new("tools").join("everything.exe")));
        assert_eq!(preview_kind("rs", "main.rs"), "code");
        assert_eq!(preview_kind("", "README"), "text");
        assert_eq!(preview_kind("bin", "data.bin"), "info");
    }
}
