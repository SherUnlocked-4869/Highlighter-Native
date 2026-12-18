//! First product recording slice: capture one selected physical monitor with
//! Windows Graphics Capture and encode it as video-only WebM through FFmpeg.
//! The recorder runs only in the resident host; UI processes ask for start/stop/status.
mod wgc;
mod audio;
use crate::{
    STATE,
    home::{RECORD_STATUS, RECORD_STOP, RECORD_TOGGLE_PAUSE},
    ui_process::UiChild,
};
use crate::settings::recording::{self, RecordingSettings};
use std::{
    fs,
    io::{self, Write},
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::null_mut,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW, MonitorFromPoint},
    Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
    Foundation::{CloseHandle, HWND, RECT, SYSTEMTIME},
    System::{
        SystemInformation::GetLocalTime,
        Threading::{GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::{EnumWindows, FindWindowW, GWL_EXSTYLE, GetClassNameW, GetWindowDisplayAffinity, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, MONITORINFOF_PRIMARY, PostMessageW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SW_SHOWNORMAL, SendMessageTimeoutW, WM_APP, WS_EX_TOOLWINDOW}},
};

pub const BAR_MESSAGE: u32 = WM_APP + 136;
pub const BAR_UNSAFE: usize = 64;
/// Notices posted to the host window by a region recording worker.
pub(crate) const REGION_EVENT: u32 = WM_APP + 137;
pub(crate) const REGION_FIRST_FRAME: usize = 1;
pub(crate) const REGION_FINISHED: usize = 2;
pub const PHASE_IDLE: u8 = 1;
pub const PHASE_STARTING: u8 = 2;
pub const PHASE_RECORDING: u8 = 3;
pub const PHASE_STOPPING: u8 = 4;
pub const PHASE_ERROR: u8 = 5;
pub const PHASE_PAUSED: u8 = 6;
pub const ERROR_NO_MONITOR: u8 = 1;
pub const ERROR_NO_ENCODER: u8 = 2;
pub const ERROR_OUTPUT: u8 = 3;
pub const ERROR_CAPTURE: u8 = 4;
pub const ERROR_ENCODER: u8 = 5;
pub const ERROR_REGION: u8 = 6;
pub const ERROR_WINDOW_CLOSED: u8 = 7;
pub const ERROR_WINDOW_MINIMIZED: u8 = 8;
pub const ERROR_WINDOW_RESIZED: u8 = 9;
pub const ERROR_WINDOW_BLOCKED: u8 = 10;
pub const AUDIO_TRACK_SYSTEM: u8 = 1;
pub const AUDIO_TRACK_MIC: u8 = 2;
pub const AUDIO_WARNING_SYSTEM_FAILED: u8 = 1;
pub const AUDIO_WARNING_MIC_FAILED: u8 = 2;
pub const AUDIO_WARNING_ALL_FAILED: u8 = 3;
pub const AUDIO_WARNING_MIX_FAILED: u8 = 4;
pub const AUDIO_WARNING_MUX_FAILED: u8 = 5;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub(crate) const REGION_EXPIRED: &str = "区域录制选区已失效，请重新框选";
pub(crate) const REGION_TOO_SMALL: &str = "区域录制选区至少需要 2 × 2 像素，请重新框选";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    pub handle: isize,
    pub title: String,
    pub app: String,
    pub width: u32,
    pub height: u32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedFile {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub phase: u8,
    pub elapsed_secs: u32,
    pub error_code: u8,
    pub audio_tracks: u8,
    pub audio_warning: u8,
    pub audio_known: bool,
}
impl Status {
    pub fn active(&self) -> bool {
        matches!(self.phase, PHASE_STARTING | PHASE_RECORDING | PHASE_PAUSED | PHASE_STOPPING)
    }
}
pub fn audio_tracks_key(tracks: u8) -> &'static str {
    match tracks & (AUDIO_TRACK_SYSTEM | AUDIO_TRACK_MIC) {
        t if t == AUDIO_TRACK_SYSTEM | AUDIO_TRACK_MIC => "实际保留音轨：系统声音 + 麦克风",
        AUDIO_TRACK_SYSTEM => "实际保留音轨：系统声音",
        AUDIO_TRACK_MIC => "实际保留音轨：麦克风",
        _ => "实际保留音轨：无声",
    }
}
pub fn audio_warning_key(code: u8) -> &'static str {
    match code {
        AUDIO_WARNING_SYSTEM_FAILED => "系统声音采集失败（权限或设备不可用），已保留其余可用音轨",
        AUDIO_WARNING_MIC_FAILED => "麦克风采集失败（权限拒绝或设备断开），已保留其余可用音轨",
        AUDIO_WARNING_ALL_FAILED => "系统声音与麦克风均未能采集，已保留无声视频",
        AUDIO_WARNING_MIX_FAILED => "混音失败，已回退为单一音轨",
        AUDIO_WARNING_MUX_FAILED => "音频合并失败，已保留无声视频",
        _ => "",
    }
}
pub fn error_key(code: u8) -> &'static str {
    match code {
        ERROR_NO_MONITOR => "找不到所选的录制显示器",
        ERROR_NO_ENCODER => "未找到 FFmpeg 编码组件（请安装并在 PATH 中提供）",
        ERROR_OUTPUT => "无法创建录制保存目录",
        ERROR_CAPTURE => "屏幕捕获启动或读取失败",
        ERROR_ENCODER => "FFmpeg 编码进程异常退出，录制文件可能不完整",
        ERROR_REGION => "区域录制选区已失效，请重新框选",
        ERROR_WINDOW_CLOSED => "录制窗口已关闭或不可见，录制已结束",
        ERROR_WINDOW_MINIMIZED => "录制窗口已最小化；请还原窗口后继续录制或重新开始",
        ERROR_WINDOW_RESIZED => "录制窗口尺寸已变化，录制已结束",
        ERROR_WINDOW_BLOCKED => "所选窗口无法捕获（可能已禁止捕获或受保护）",
        _ => "录制失败",
    }
}
/// Pack phase, elapsed seconds and error code into the usize reply used by
/// the existing host command channel.
pub fn pack(status: &Status) -> usize {
    let phase = usize::from(status.phase.clamp(1, 6));
    let elapsed = (status.elapsed_secs as usize) & 0xffff_ffff;
    let error = usize::from(status.error_code);
    let tracks = usize::from(status.audio_tracks & 3);
    let warning = usize::from(status.audio_warning & 15);
    let known = usize::from(status.audio_known);
    phase | (elapsed << 8) | (error << 40) | (tracks << 48) | (warning << 50) | (known << 54)
}
pub fn unpack(value: usize) -> Status {
    Status {
        phase: (value & 0xff) as u8,
        elapsed_secs: ((value >> 8) & 0xffff_ffff) as u32,
        error_code: ((value >> 40) & 0xff) as u8,
        audio_tracks: ((value >> 48) & 3) as u8,
        audio_warning: ((value >> 50) & 15) as u8,
        audio_known: ((value >> 54) & 1) != 0,
    }
}

/// One-shot region selected in the screenshot window. Coordinates are
/// physical desktop pixels. `monitor_rect` is the source display's
/// `rcMonitor` captured at the same moment as the selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RegionTarget {
    pub monitor_id: String,
    pub monitor_rect: [i32; 4],
    pub selection: [i32; 4],
}

/// Validated local rectangle and final even output size. The top-left stays at
/// the original odd offset; only the width and height are rounded down.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RegionPlan {
    left: u32,
    top: u32,
    display_width: u32,
    display_height: u32,
    width: u32,
    height: u32,
}

/// Prepared value passed from the screenshot thread to `start_region`
/// without re-reading the selection or settings after the window is hidden.
pub(crate) struct RegionStart {
    target: RegionTarget,
    plan: RegionPlan,
    settings: RecordingSettings,
    ffmpeg: PathBuf,
    output: PathBuf,
    host: usize,
    token: usize,
}

enum RunTarget {
    Display(usize),
    Region {
        target: RegionTarget,
        plan: RegionPlan,
        host: usize,
        token: usize,
    },
    Window {
        target: WindowTarget,
    },
}
impl RunTarget {
    fn notice(&self, kind: usize) {
        if let Self::Region { host, token, .. } = self
            && *host != 0
        {
            unsafe {
                PostMessageW(*host as HWND, REGION_EVENT, *token, kind as isize);
            }
        }
    }
}

struct Slot {
    frame: Vec<u8>,
    width: usize,
    height: usize,
    ready: bool,
    error: Option<u8>,
    closed: bool,
}
impl Default for Slot {
    fn default() -> Self {
        Self { frame: Vec::new(), width: 0, height: 0, ready: false, error: None, closed: false }
    }
}
type SlotSync = (Mutex<Slot>, Condvar);

/// Shared active-time clock for the video loop and every audio track, so all
/// streams pause and resume on the same timeline.
pub(super) struct ActiveClock {
    state: Mutex<ClockState>,
}
struct ClockState {
    accumulated: Duration,
    active_since: Option<Instant>,
}
impl ActiveClock {
    fn new() -> Self {
        Self {
            state: Mutex::new(ClockState {
                accumulated: Duration::ZERO,
                active_since: Some(Instant::now()),
            }),
        }
    }
    pub(super) fn elapsed(&self) -> Duration {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.accumulated + state.active_since.map(|since| since.elapsed()).unwrap_or_default()
    }
    pub(super) fn pause(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(since) = state.active_since.take() {
            state.accumulated = state.accumulated.saturating_add(since.elapsed());
        }
    }
    pub(super) fn resume(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.active_since.is_none() {
            state.active_since = Some(Instant::now());
        }
    }
    fn finish(&self) -> Duration {
        self.pause();
        self.elapsed()
    }
}

struct Recorder {
    status: Mutex<Status>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
    bar_region: Mutex<Option<[i32; 4]>>,
}
fn recorder() -> &'static Recorder {
    static RECORDER: OnceLock<Recorder> = OnceLock::new();
    RECORDER.get_or_init(|| Recorder {
        status: Mutex::new(Status { phase: PHASE_IDLE, ..Default::default() }),
        stop: Arc::new(AtomicBool::new(false)),
        paused: Arc::new(AtomicBool::new(false)),
        worker: Mutex::new(None),
        bar_region: Mutex::new(None),
    })
}

unsafe extern "system" fn enum_monitor(
    monitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut windows_sys::Win32::Foundation::RECT,
    lp: isize,
) -> windows_sys::core::BOOL {
    let out = unsafe { &mut *(lp as *mut Vec<MonitorInfo>) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(monitor, (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>()) } != 0 {
        let end = info.szDevice.iter().position(|c| *c == 0).unwrap_or(info.szDevice.len());
        let id = String::from_utf16_lossy(&info.szDevice[..end]);
        out.push(MonitorInfo {
            id,
            width: (info.monitorInfo.rcMonitor.right - info.monitorInfo.rcMonitor.left).max(0) as u32,
            height: (info.monitorInfo.rcMonitor.bottom - info.monitorInfo.rcMonitor.top).max(0) as u32,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    1
}
/// Enumerate active physical displays, primary first.
pub fn monitors() -> Vec<MonitorInfo> {
    let mut result: Vec<MonitorInfo> = Vec::new();
    unsafe {
        EnumDisplayMonitors(null_mut(), null_mut(), Some(enum_monitor), (&mut result as *mut Vec<MonitorInfo>) as isize);
    }
    result.sort_by(|a, b| b.primary.cmp(&a.primary).then_with(|| a.id.cmp(&b.id)));
    result
}
fn monitor_handle(id: &str) -> Option<HMONITOR> {
    struct Search<'a> {
        id: &'a str,
        found: Option<HMONITOR>,
    }
    unsafe extern "system" fn find(
        monitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut windows_sys::Win32::Foundation::RECT,
        lp: isize,
    ) -> windows_sys::core::BOOL {
        let search = unsafe { &mut *(lp as *mut Search<'_>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if search.found.is_none()
            && unsafe { GetMonitorInfoW(monitor, (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>()) } != 0
        {
            let end = info.szDevice.iter().position(|c| *c == 0).unwrap_or(info.szDevice.len());
            if String::from_utf16_lossy(&info.szDevice[..end]) == search.id {
                search.found = Some(monitor);
                return 0;
            }
        }
        1
    }
    let mut search = Search { id, found: None };
    unsafe { EnumDisplayMonitors(null_mut(), null_mut(), Some(find), (&mut search as *mut Search<'_>) as isize) };
    search.found
}
fn cursor_monitor() -> Option<HMONITOR> {
    let mut point = windows_sys::Win32::Foundation::POINT::default();
    unsafe {
        if windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point) == 0 {
            return None;
        }
        let monitor = MonitorFromPoint(point, 2);
        (!monitor.is_null()).then_some(monitor)
    }
}

fn monitor_rect(id: &str) -> Option<[i32; 4]> {
    let monitor = monitor_handle(id)?;
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(monitor, (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>()) } == 0 {
        return None;
    }
    let r = info.monitorInfo.rcMonitor;
    Some([r.left, r.top, r.right, r.bottom])
}

/// One-shot window target selected in the recording workbench. The process
/// and window class keep a later HWND reuse from turning the same-numeric
/// handle into a different capture target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WindowTarget {
    hwnd: isize,
    pid: u32,
    class: String,
}

fn window_class(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buffer[..len as usize])
    }
}

fn window_text(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; len as usize + 1];
    let copied = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    if copied <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..copied as usize])
        .replace(['\r', '\n'], " ")
        .trim()
        .to_owned()
}

fn window_app(pid: u32) -> String {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return String::new();
        }
        let mut buffer = [0u16; 512];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 || len == 0 {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        let name = path.rsplit('\\').next().unwrap_or(path.as_str());
        name.strip_suffix(".exe").or_else(|| name.strip_suffix(".EXE")).unwrap_or(name).to_owned()
    }
}

fn window_frame(hwnd: HWND) -> Option<[i32; 4]> {
    let mut frame = RECT::default();
    let extended = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&mut frame as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
    } >= 0;
    if !extended || frame.right <= frame.left || frame.bottom <= frame.top {
        if unsafe { GetWindowRect(hwnd, &mut frame) } == 0 {
            return None;
        }
    }
    if frame.right <= frame.left || frame.bottom <= frame.top {
        return None;
    }
    Some([frame.left, frame.top, frame.right, frame.bottom])
}

fn window_size(hwnd: HWND) -> Option<(i32, i32)> {
    let [left, top, right, bottom] = window_frame(hwnd)?;
    Some((right - left, bottom - top))
}

fn cloaked_window(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        );
    }
    cloaked != 0
}

struct WindowList {
    out: Vec<WindowInfo>,
    own_pid: u32,
}

unsafe extern "system" fn enum_window(hwnd: HWND, lp: isize) -> windows_sys::core::BOOL {
    let list = unsafe { &mut *(lp as *mut WindowList) };
    if list.out.len() >= 48 {
        return 0;
    }
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return 1;
        }
        let mut pid = 0u32;
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0 || pid == list.own_pid {
            return 1;
        }
        if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 {
            return 1;
        }
        let mut affinity = 0u32;
        if GetWindowDisplayAffinity(hwnd, &mut affinity) != 0 && affinity != 0 {
            return 1;
        }
        if cloaked_window(hwnd) {
            return 1;
        }
        let class = window_class(hwnd);
        if matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return 1;
        }
        let title = window_text(hwnd);
        if title.is_empty() {
            return 1;
        }
        let Some([left, top, right, bottom]) = window_frame(hwnd) else {
            return 1;
        };
        let width = (right - left).max(0) as u32;
        let height = (bottom - top).max(0) as u32;
        if width < 2 || height < 2 {
            return 1;
        }
        list.out.push(WindowInfo {
            handle: hwnd as isize,
            title,
            app: window_app(pid),
            width,
            height,
        });
    }
    1
}

/// Visible, titled top-level windows in z-order (the foreground candidate
/// first after excluding this process). Never persists titles or handles.
pub fn windows() -> Vec<WindowInfo> {
    let mut list = WindowList { out: Vec::new(), own_pid: unsafe { GetCurrentProcessId() } };
    unsafe {
        EnumWindows(Some(enum_window), (&mut list as *mut WindowList) as isize);
    }
    list.out
}

fn window_target(handle: isize) -> Result<WindowTarget, u8> {
    if handle == 0 {
        return Err(ERROR_WINDOW_CLOSED);
    }
    let hwnd = handle as HWND;
    let mut pid = 0u32;
    if unsafe { IsWindow(hwnd) } == 0
        || unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0
        || pid == unsafe { GetCurrentProcessId() }
    {
        return Err(ERROR_WINDOW_CLOSED);
    }
    let class = window_class(hwnd);
    if class.is_empty() {
        return Err(ERROR_WINDOW_CLOSED);
    }
    let target = WindowTarget { hwnd: handle, pid, class };
    if let Some(code) = window_problem(&target, None) {
        return Err(code);
    }
    Ok(target)
}

/// None means the exact original window is still capturable. `baseline` is
/// the visible frame size captured after the countdown, before WGC starts.
fn window_problem(target: &WindowTarget, baseline: Option<(i32, i32)>) -> Option<u8> {
    let hwnd = target.hwnd as HWND;
    unsafe {
        if IsWindow(hwnd) == 0 {
            return Some(ERROR_WINDOW_CLOSED);
        }
        let mut pid = 0u32;
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || pid != target.pid
            || window_class(hwnd) != target.class
        {
            return Some(ERROR_WINDOW_CLOSED);
        }
        let mut affinity = 0u32;
        if GetWindowDisplayAffinity(hwnd, &mut affinity) != 0 && affinity != 0 {
            return Some(ERROR_WINDOW_BLOCKED);
        }
        if IsIconic(hwnd) != 0 {
            return Some(ERROR_WINDOW_MINIMIZED);
        }
        if IsWindowVisible(hwnd) == 0 || cloaked_window(hwnd) {
            return Some(ERROR_WINDOW_CLOSED);
        }
        if let Some(expected) = baseline
            && window_size(hwnd) != Some(expected)
        {
            return Some(ERROR_WINDOW_RESIZED);
        }
    }
    None
}

/// Check the original selection before rounding down, then keep the top-left
/// and return a local WGC source rectangle and even output dimensions.
fn plan_region(target: &RegionTarget) -> Result<RegionPlan, &'static str> {
    let rect = monitor_rect(&target.monitor_id).ok_or(REGION_EXPIRED)?;
    if rect != target.monitor_rect {
        return Err(REGION_EXPIRED);
    }
    let [left, top, right, bottom] = rect.map(i64::from);
    let [selected_left, selected_top, selected_right, selected_bottom] =
        target.selection.map(i64::from);
    if right <= left
        || bottom <= top
        || selected_right <= selected_left
        || selected_bottom <= selected_top
        || selected_left < left
        || selected_top < top
        || selected_right > right
        || selected_bottom > bottom
    {
        return Err(REGION_EXPIRED);
    }
    let width = (selected_right - selected_left) & !1;
    let height = (selected_bottom - selected_top) & !1;
    if width < 2 || height < 2 {
        return Err(REGION_TOO_SMALL);
    }
    let display_width = u32::try_from(right - left).map_err(|_| REGION_EXPIRED)?;
    let display_height = u32::try_from(bottom - top).map_err(|_| REGION_EXPIRED)?;
    let width = u32::try_from(width).map_err(|_| REGION_EXPIRED)?;
    let height = u32::try_from(height).map_err(|_| REGION_EXPIRED)?;
    let left = u32::try_from(selected_left - left).map_err(|_| REGION_EXPIRED)?;
    let top = u32::try_from(selected_top - top).map_err(|_| REGION_EXPIRED)?;
    if left.checked_add(width).is_none_or(|end| end > display_width)
        || top.checked_add(height).is_none_or(|end| end > display_height)
        || (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .is_none()
    {
        return Err(REGION_EXPIRED);
    }
    Ok(RegionPlan {
        left,
        top,
        display_width,
        display_height,
        width,
        height,
    })
}

pub fn default_output_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        return PathBuf::from(profile).join("Videos").join("Highlighter Native").join("录屏");
    }
    std::env::temp_dir().join("Highlighter Native").join("录屏")
}
pub fn output_dir(settings: &RecordingSettings) -> PathBuf {
    let custom = settings.save_directory.trim();
    if custom.is_empty() {
        default_output_dir()
    } else {
        PathBuf::from(custom)
    }
}
/// Completed-looking WebM files in the output folder, newest first. An active
/// recording is still growing; callers refresh only when idle.
pub fn recent_recordings(settings: &RecordingSettings, limit: usize) -> Vec<RecordedFile> {
    let dir = output_dir(settings);
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<(std::time::SystemTime, RecordedFile)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()).map(|ext| !ext.eq_ignore_ascii_case("webm")).unwrap_or(true) {
                return None;
            }
            let meta = entry.metadata().ok()?;
            if !meta.is_file() || meta.len() == 0 {
                return None;
            }
            let name = path.file_name()?.to_string_lossy().into_owned();
            Some((meta.modified().ok()?, RecordedFile { path, name, size: meta.len() }))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.name.cmp(&a.1.name)));
    files.into_iter().take(limit.min(20)).map(|(_, file)| file).collect()
}
fn output_file_path(dir: &Path) -> PathBuf {
    let mut now = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut now) };
    let stem = format!(
        "录屏-{:04}{:02}{:02}-{:02}{:02}{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    );
    let mut path = dir.join(format!("{stem}.webm"));
    let mut suffix = 1u32;
    while path.exists() {
        path = dir.join(format!("{stem}-{suffix}.webm"));
        suffix += 1;
    }
    path
}
pub fn open_output_dir(settings: &RecordingSettings) -> Result<(), &'static str> {
    let dir = output_dir(settings);
    fs::create_dir_all(&dir).map_err(|_| "无法创建录制保存目录")?;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let verb = windows_sys::core::w!("open");
    let result = unsafe {
        ShellExecuteW(null_mut(), verb, wide.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL)
    };
    if result as isize > 32 { Ok(()) } else { Err("无法打开录制保存目录") }
}
fn find_ffmpeg() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for candidate in [dir.join("ffmpeg.exe"), dir.join("tools").join("ffmpeg.exe")] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let status = Command::new("ffmpeg")
        .args(["-version"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .ok()?;
    status.success().then(|| PathBuf::from("ffmpeg"))
}
fn set_error(code: u8) {
    if let Ok(mut status) = recorder().status.lock() {
        status.phase = PHASE_ERROR;
        status.error_code = code;
        status.audio_tracks = 0;
        status.audio_warning = 0;
        status.audio_known = false;
    }
}
pub fn status() -> Status {
    recorder().status.lock().map(|s| s.clone()).unwrap_or(Status { phase: PHASE_ERROR, ..Default::default() })
}
pub fn packed_status() -> usize {
    pack(&status())
}
fn begin_recording(rec: &'static Recorder) -> Result<(), &'static str> {
    {
        let status = rec.status.lock().map_err(|_| "录制状态不可用")?;
        if status.active() {
            return Err("已有录制正在进行");
        }
    }
    if let Ok(mut worker) = rec.worker.lock() && let Some(previous) = worker.take() {
        let _ = previous.join();
    }
    Ok(())
}

fn reset_for_start(rec: &'static Recorder) {
    rec.stop.store(false, Ordering::Release);
    rec.paused.store(false, Ordering::Release);
    if let Ok(mut status) = rec.status.lock() {
        *status = Status { phase: PHASE_STARTING, ..Default::default() };
    }
}

fn spawn_worker(
    rec: &'static Recorder,
    target: RunTarget,
    settings: RecordingSettings,
    ffmpeg: Option<PathBuf>,
    output: PathBuf,
) -> Result<(), &'static str> {
    let handle = thread::Builder::new()
        .name("highlighter-recording".into())
        .spawn(move || {
            let result = run_recording(&target, settings, output.clone(), ffmpeg);
            if let Ok(mut status) = rec.status.lock() {
                match result {
                    Ok(RecordOutcome::Saved(elapsed, audio)) => {
                        status.phase = PHASE_IDLE;
                        status.elapsed_secs = elapsed.as_secs().min(u64::from(u32::MAX)) as u32;
                        status.error_code = 0;
                        apply_audio(&mut status, audio);
                        recording::set_last_output(&output);
                    }
                    Ok(RecordOutcome::SavedWithError(elapsed, code, audio)) => {
                        status.phase = PHASE_ERROR;
                        status.elapsed_secs = elapsed.as_secs().min(u64::from(u32::MAX)) as u32;
                        status.error_code = code;
                        apply_audio(&mut status, audio);
                        recording::set_last_output(&output);
                    }
                    Ok(RecordOutcome::Cancelled) => {
                        status.phase = PHASE_IDLE;
                        status.elapsed_secs = 0;
                        status.error_code = 0;
                        apply_audio(&mut status, AudioOutcome::default());
                    }
                    Err(code) => {
                        status.phase = PHASE_ERROR;
                        status.error_code = code;
                        apply_audio(&mut status, AudioOutcome::default());
                    }
                }
            }
            target.notice(REGION_FINISHED);
        })
        .map_err(|_| {
            set_error(ERROR_CAPTURE);
            "无法启动录制线程"
        })?;
    if let Ok(mut worker) = rec.worker.lock() {
        *worker = Some(handle);
    }
    Ok(())
}

pub fn start() -> Result<(), &'static str> {
    let rec = recorder();
    begin_recording(rec)?;
    let settings = RecordingSettings::load();
    let monitor = if settings.last_display_id.is_empty() {
        cursor_monitor()
    } else {
        monitor_handle(&settings.last_display_id)
    }
    .or_else(cursor_monitor)
    ;
    let Some(monitor) = monitor else {
        set_error(ERROR_NO_MONITOR);
        return Err("找不到所选的录制显示器");
    };
    let dir = output_dir(&settings);
    if fs::create_dir_all(&dir).is_err() {
        set_error(ERROR_OUTPUT);
        return Err("无法创建录制保存目录");
    }
    let output = output_file_path(&dir);
    reset_for_start(rec);
    set_bar_region(rec, None);
    spawn_worker(rec, RunTarget::Display(monitor as usize), settings, None, output)?;
    launch_bar(None);
    Ok(())
}

/// Start one selected top-level window. The HWND is only an ephemeral target:
/// it is never persisted, and any later failure ends this session instead of
/// falling back to a display or another window.
pub fn start_window(handle: isize) -> Result<(), &'static str> {
    let rec = recorder();
    begin_recording(rec)?;
    let target = match window_target(handle) {
        Ok(target) => target,
        Err(code) => {
            set_error(code);
            return Err(error_key(code));
        }
    };
    let settings = RecordingSettings::load();
    let dir = output_dir(&settings);
    if fs::create_dir_all(&dir).is_err() {
        set_error(ERROR_OUTPUT);
        return Err("无法创建录制保存目录");
    }
    let output = output_file_path(&dir);
    reset_for_start(rec);
    set_bar_region(rec, None);
    spawn_worker(rec, RunTarget::Window { target }, settings, None, output)?;
    launch_bar(None);
    Ok(())
}

/// Check the one-shot selection, settings, output directory and encoder
/// before the screenshot window is hidden. No recorder state is changed.
pub(crate) fn prepare_region(
    target: RegionTarget,
    host: usize,
    token: usize,
) -> Result<RegionStart, &'static str> {
    if status().active() {
        return Err("已有录制正在进行");
    }
    let plan = plan_region(&target)?;
    let settings = RecordingSettings::load();
    let dir = output_dir(&settings);
    if fs::create_dir_all(&dir).is_err() {
        return Err("无法创建录制保存目录");
    }
    let ffmpeg = find_ffmpeg().ok_or("未找到 FFmpeg 编码组件（请安装并在 PATH 中提供）")?;
    let output = output_file_path(&dir);
    Ok(RegionStart { target, plan, settings, ffmpeg, output, host, token })
}

/// Start a prepared region recording. The worker revalidates the display after
/// the countdown and before creating the WGC item.
pub(crate) fn start_region(prepared: RegionStart) -> Result<(), &'static str> {
    let rec = recorder();
    let RegionStart { target, plan, settings, ffmpeg, output, host, token } = prepared;
    begin_recording(rec)?;
    let bar_region = target.selection;
    match plan_region(&target) {
        Ok(current) if current == plan => {}
        _ => return Err(REGION_EXPIRED),
    }
    reset_for_start(rec);
    set_bar_region(rec, Some(bar_region));
    spawn_worker(
        rec,
        RunTarget::Region { target, plan, host, token },
        settings,
        Some(ffmpeg),
        output,
    )?;
    launch_bar(Some(bar_region));
    Ok(())
}
pub fn stop() {
    let rec = recorder();
    if let Ok(mut status) = rec.status.lock() {
        if matches!(status.phase, PHASE_STARTING | PHASE_RECORDING | PHASE_PAUSED) {
            status.phase = PHASE_STOPPING;
            rec.stop.store(true, Ordering::Release);
        }
    }
}
pub fn pause() {
    let rec = recorder();
    if let Ok(mut status) = rec.status.lock() {
        if status.phase == PHASE_RECORDING {
            rec.paused.store(true, Ordering::Release);
            status.phase = PHASE_PAUSED;
        }
    }
}
pub fn resume() {
    let rec = recorder();
    if let Ok(mut status) = rec.status.lock() {
        if status.phase == PHASE_PAUSED {
            rec.paused.store(false, Ordering::Release);
            status.phase = PHASE_RECORDING;
            status.error_code = 0;
        }
    }
}
pub fn toggle_pause() {
    match status().phase {
        PHASE_RECORDING => pause(),
        PHASE_PAUSED => resume(),
        _ => {}
    }
}
/// Global shortcut toggle: start full-screen recording when idle, stop or
/// cancel while active, and ignore repeated presses during stopping.
pub fn toggle() {
    match status().phase {
        PHASE_STARTING | PHASE_RECORDING | PHASE_PAUSED => stop(),
        PHASE_STOPPING => {}
        _ => {
            let _ = start();
        }
    }
}
fn set_bar_region(rec: &Recorder, region: Option<[i32; 4]>) {
    if let Ok(mut slot) = rec.bar_region.lock() {
        *slot = region;
    }
}
/// Reopen the floating control bar if it was closed while a session is active.
pub fn show_bar() -> bool {
    if !matches!(status().phase, PHASE_STARTING | PHASE_RECORDING | PHASE_PAUSED) {
        return false;
    }
    let region = recorder().bar_region.lock().ok().and_then(|slot| *slot);
    launch_bar(region);
    true
}
fn launch_bar(region: Option<[i32; 4]>) {
    let alive = STATE.with_borrow_mut(|state| {
        if state.record_bar.as_ref().is_some_and(UiChild::exited) {
            state.record_bar = None;
        }
        state.record_bar.is_some()
    });
    if alive {
        return;
    }
    let child = std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name("highlighter-native.exe"))
        .and_then(|program| match region {
            Some([left, top, right, bottom]) => {
                // UiChild accepts only ASCII alphanumerics and -_: in flags.
                let encoded = format!(
                    "{:08x}{:08x}{:08x}{:08x}",
                    left as u32, top as u32, right as u32, bottom as u32
                );
                UiChild::spawn(
                    &program,
                    &["--recording-bar", "--region", &encoded],
                    false,
                )
                .ok()
            }
            None => UiChild::spawn(&program, &["--recording-bar"], false).ok(),
        });
    STATE.with_borrow_mut(|state| state.record_bar = child);
}
/// Sent by the recording control bar. It is separate from the home UI command
/// channel so a bar status poll never steals HOME_WINDOW from the main window.
pub(crate) fn bar_dispatch(_host: windows_sys::Win32::Foundation::HWND, command: usize, window: windows_sys::Win32::Foundation::HWND) -> isize {
    let mut pid = 0;
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(window, &mut pid) };
    let owns = pid != 0 && STATE.with_borrow(|state| {
        state.record_bar.as_ref().is_some_and(|child| child.id() == pid && !child.exited())
    });
    if !owns {
        return 0;
    }
    match command {
        RECORD_STATUS => packed_status() as isize,
        RECORD_TOGGLE_PAUSE => {
            toggle_pause();
            packed_status() as isize
        }
        RECORD_STOP => {
            stop();
            1
        }
        BAR_UNSAFE => {
            crate::tools::surface_notice("录屏控制条无法安全显示，已保持隐藏；请用托盘菜单停止录制");
            1
        }
        _ => 0,
    }
}
/// UI-side helper used only by the recording control-bar process.
pub fn request_bar(window: windows_sys::Win32::Foundation::HWND, command: usize) -> usize {
    let host = unsafe { FindWindowW(platform_win::HOST, std::ptr::null()) };
    if host.is_null() {
        return 0;
    }
    let mut result = 0;
    unsafe {
        SendMessageTimeoutW(
            host,
            BAR_MESSAGE,
            command,
            window as isize,
            SMTO_BLOCK | SMTO_ABORTIFHUNG,
            350,
            &mut result,
        );
    }
    result
}
/// Called on host exit: finish the active file before the process disappears.
pub fn shutdown() {
    let rec = recorder();
    let worker = rec.worker.lock().ok().and_then(|mut w| w.take());
    if let Some(handle) = worker {
        stop();
        let _ = handle.join();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AudioOutcome {
    tracks: u8,
    warning: u8,
    known: bool,
}
impl AudioOutcome {
    fn reported(tracks: u8, warning: u8) -> Self {
        Self { tracks, warning, known: true }
    }
}
fn apply_audio(status: &mut Status, audio: AudioOutcome) {
    status.audio_tracks = audio.tracks;
    status.audio_warning = audio.warning;
    status.audio_known = audio.known;
}
fn capture_warning(failed: u8, available: u8) -> u8 {
    if failed == 0 {
        return 0;
    }
    if available == 0 {
        let both = AUDIO_TRACK_SYSTEM | AUDIO_TRACK_MIC;
        if failed & both == both {
            AUDIO_WARNING_ALL_FAILED
        } else if failed & AUDIO_TRACK_MIC != 0 {
            AUDIO_WARNING_MIC_FAILED
        } else {
            AUDIO_WARNING_SYSTEM_FAILED
        }
    } else if failed & AUDIO_TRACK_MIC != 0 {
        AUDIO_WARNING_MIC_FAILED
    } else {
        AUDIO_WARNING_SYSTEM_FAILED
    }
}

enum RecordOutcome {
    Saved(Duration, AudioOutcome),
    SavedWithError(Duration, u8, AudioOutcome),
    Cancelled,
}
fn run_recording(
    target: &RunTarget,
    settings: RecordingSettings,
    output: PathBuf,
    ffmpeg: Option<PathBuf>,
) -> Result<RecordOutcome, u8> {
    let rec = recorder();
    let stop = rec.stop.clone();
    let ffmpeg = match ffmpeg {
        Some(path) => path,
        None => find_ffmpeg().ok_or(ERROR_NO_ENCODER)?,
    };
    // Countdown is interruptible by the Stop button and never creates a file.
    for _ in 0..settings.countdown {
        let until = Instant::now() + Duration::from_secs(1);
        while Instant::now() < until {
            if stop.load(Ordering::Acquire) {
                return Ok(RecordOutcome::Cancelled);
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
    if stop.load(Ordering::Acquire) {
        return Ok(RecordOutcome::Cancelled);
    }
    let window_target = match target {
        RunTarget::Window { target } => Some(target.clone()),
        _ => None,
    };
    let window_baseline = match &window_target {
        Some(target) => {
            if let Some(code) = window_problem(target, None) {
                return Err(code);
            }
            Some(window_size(target.hwnd as HWND).ok_or(ERROR_WINDOW_CLOSED)?)
        }
        None => None,
    };
    let (monitor, region) = match target {
        RunTarget::Display(monitor) => (*monitor as HMONITOR, None),
        RunTarget::Region { target, plan, .. } => {
            match plan_region(target) {
                Ok(current) if &current == plan => {}
                _ => return Err(ERROR_REGION),
            }
            let monitor = monitor_handle(&target.monitor_id).ok_or(ERROR_REGION)?;
            (monitor, Some(plan.clone()))
        }
        RunTarget::Window { .. } => (null_mut(), None),
    };
    let monitor = monitor as usize;
    let slot: Arc<SlotSync> = Arc::new((Mutex::new(Slot::default()), Condvar::new()));
    let capture_slot = slot.clone();
    let capture_stop = stop.clone();
    let capture_window_target = window_target.clone();
    let capture = thread::Builder::new()
        .name("highlighter-wgc-capture".into())
        .spawn(move || {
            let monitor = monitor as HMONITOR;
            let capture_window = capture_window_target;
            let started = if let Some(window) = &capture_window {
                wgc::Source::start_window(window.hwnd)
            } else if let Some(plan) = region {
                wgc::Source::start_region(
                    monitor,
                    wgc::Crop {
                        left: plan.left,
                        top: plan.top,
                        width: plan.width,
                        height: plan.height,
                    },
                    (plan.display_width, plan.display_height),
                )
            } else {
                wgc::Source::start_monitor(monitor)
            };
            let mut source = match started {
                Ok(source) => source,
                Err(_) => {
                    let code = match &capture_window {
                        Some(target) => window_problem(target, window_baseline)
                            .unwrap_or(ERROR_WINDOW_BLOCKED),
                        None => ERROR_CAPTURE,
                    };
                    let (lock, cv) = &*capture_slot;
                    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    guard.error = Some(code);
                    guard.closed = true;
                    cv.notify_all();
                    return;
                }
            };
            loop {
                if capture_stop.load(Ordering::Acquire) {
                    break;
                }
                match source.next_frame() {
                    Ok((bytes, width, height)) => {
                        let (lock, cv) = &*capture_slot;
                        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                        guard.frame.clear();
                        guard.frame.extend_from_slice(bytes);
                        guard.width = width;
                        guard.height = height;
                        guard.ready = true;
                        cv.notify_all();
                    }
                    Err(error) if error.kind() == io::ErrorKind::TimedOut => continue,
                    Err(_) => {
                        let code = match &capture_window {
                            Some(target) => window_problem(target, window_baseline)
                                .unwrap_or(ERROR_CAPTURE),
                            None => ERROR_CAPTURE,
                        };
                        let (lock, cv) = &*capture_slot;
                        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                        guard.error = Some(code);
                        guard.closed = true;
                        cv.notify_all();
                        break;
                    }
                }
            }
            let (lock, cv) = &*capture_slot;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.closed = true;
            cv.notify_all();
        })
        .map_err(|_| ERROR_CAPTURE)?;
    // Wait for the first real frame. A capture failure is reported before ffmpeg starts.
    // A broken WGC item or a desktop that never produces a frame must not hang
    // preparation forever; stopping stays responsive through the same flag.
    let first_deadline = Instant::now() + Duration::from_secs(10);
    let first = {
        let (lock, cv) = &*slot;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if stop.load(Ordering::Acquire) {
                guard.closed = true;
                cv.notify_all();
                break None;
            }
            if let Some(target) = &window_target
                && let Some(code) = window_problem(target, None)
            {
                stop.store(true, Ordering::Release);
                break Some(Err(code));
            }
            if let Some(code) = guard.error {
                break Some(Err(code));
            }
            if guard.ready {
                break Some(Ok((guard.width, guard.height)));
            }
            if guard.closed {
                break Some(Err(guard.error.unwrap_or(ERROR_CAPTURE)));
            }
            if Instant::now() >= first_deadline {
                stop.store(true, Ordering::Release);
                break Some(Err(ERROR_CAPTURE));
            }
            let (next, _) = cv
                .wait_timeout(guard, Duration::from_millis(100))
                .unwrap_or_else(|e| e.into_inner());
            guard = next;
        }
    };
    let Some(first) = first else {
        let _ = capture.join();
        return Ok(RecordOutcome::Cancelled);
    };
    let (width, height) = match first {
        Ok(size) => size,
        Err(code) => {
            let _ = capture.join();
            return Err(code);
        }
    };
    if stop.load(Ordering::Acquire) {
        let _ = capture.join();
        return Ok(RecordOutcome::Cancelled);
    }
    let Some(frame_bytes) = width.checked_mul(height).and_then(|pixels| pixels.checked_mul(4)) else {
        stop.store(true, Ordering::Release);
        let _ = capture.join();
        return Err(ERROR_CAPTURE);
    };
    let fps = settings.frame_rate.max(1);
    let crf = match settings.quality.as_str() {
        "ultra" => "20",
        "high" => "28",
        _ => "34",
    };
    let audio_requests: Vec<(audio::Source, u32)> = {
        let mut requests = Vec::new();
        if settings.audio_system {
            requests.push((audio::Source::System, settings.audio_system_gain));
        }
        if settings.audio_microphone {
            requests.push((audio::Source::Microphone, settings.audio_microphone_gain));
        }
        requests
    };
    let audio_enabled = !audio_requests.is_empty();
    let system_wav = output.with_extension("system.audio.wav");
    let mic_wav = output.with_extension("mic.audio.wav");
    let video_path = if audio_enabled {
        output.with_extension("video.webm")
    } else {
        output.clone()
    };
    let _ = fs::remove_file(&video_path);
    if audio_enabled {
        let _ = fs::remove_file(&system_wav);
        let _ = fs::remove_file(&mic_wav);
    }
    let args = vec![
        "-y".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "bgra".to_owned(),
        "-video_size".to_owned(),
        format!("{width}x{height}"),
        "-framerate".to_owned(),
        fps.to_string(),
        "-i".to_owned(),
        "pipe:0".to_owned(),
        "-an".to_owned(),
        "-c:v".to_owned(),
        "libvpx".to_owned(),
        "-b:v".to_owned(),
        "0".to_owned(),
        "-crf".to_owned(),
        crf.to_owned(),
        "-deadline".to_owned(),
        "realtime".to_owned(),
        "-cpu-used".to_owned(),
        "8".to_owned(),
        "-g".to_owned(),
        fps.saturating_mul(2).to_string(),
        "-pix_fmt".to_owned(),
        "yuv420p".to_owned(),
        "-f".to_owned(),
        "webm".to_owned(),
        video_path.to_string_lossy().into_owned(),
    ];
    let mut command = Command::new(&ffmpeg);
    command
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) => {
            stop.store(true, Ordering::Release);
            let _ = capture.join();
            return Err(ERROR_NO_ENCODER);
        }
    };
    let Some(mut stdin) = child.stdin.take() else {
        stop.store(true, Ordering::Release);
        let _ = child.kill();
        let _ = child.wait();
        let _ = capture.join();
        let _ = fs::remove_file(&output);
        let _ = fs::remove_file(&video_path);
        let _ = fs::remove_file(&system_wav);
        let _ = fs::remove_file(&mic_wav);
        return Err(ERROR_ENCODER);
    };
    {
        if let Ok(mut status) = rec.status.lock() {
            status.phase = PHASE_RECORDING;
            status.elapsed_secs = 0;
            status.error_code = 0;
        }
    }
    let frame_time = Duration::from_secs_f64(1.0 / f64::from(fps));
    let clock = Arc::new(ActiveClock::new());
    let paused = rec.paused.clone();
    let mut audio_handles: Vec<(
        audio::Source,
        u32,
        PathBuf,
        thread::JoinHandle<Result<(), String>>,
    )> = Vec::new();
    let mut failed_capture: u8 = 0;
    for (source, gain) in audio_requests {
        let wav = match source {
            audio::Source::System => system_wav.clone(),
            audio::Source::Microphone => mic_wav.clone(),
        };
        let stop_audio = stop.clone();
        let paused_audio = paused.clone();
        let clock_audio = clock.clone();
        let path_for_thread = wav.clone();
        let thread_name = match source {
            audio::Source::System => "highlighter-wasapi-system",
            audio::Source::Microphone => "highlighter-wasapi-mic",
        };
        match thread::Builder::new()
            .name(thread_name.into())
            .spawn(move || audio::capture(&path_for_thread, source, stop_audio, paused_audio, clock_audio))
        {
            Ok(handle) => audio_handles.push((source, gain, wav, handle)),
            Err(_) => {
                failed_capture |= source.bit();
                let _ = fs::remove_file(&wav);
            }
        }
    }
    let mut next = Instant::now();
    let mut last_report = Instant::now();
    let mut clock_paused = false;
    let mut failure = None;
    let mut interrupt = None;
    let mut frames_written = 0u64;
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        if let Some(target) = &window_target {
            match window_problem(target, window_baseline) {
                Some(ERROR_WINDOW_MINIMIZED) => {
                    if !paused.load(Ordering::Acquire) {
                        paused.store(true, Ordering::Release);
                    }
                }
                Some(code) => {
                    interrupt = Some(code);
                    stop.store(true, Ordering::Release);
                    break;
                }
                None => {}
            }
        }
        if paused.load(Ordering::Acquire) {
            if !clock_paused {
                clock.pause();
                clock_paused = true;
            }
            if last_report.elapsed() >= Duration::from_millis(200) {
                last_report = Instant::now();
                let secs = clock.elapsed().as_secs().min(u64::from(u32::MAX)) as u32;
                if let Ok(mut status) = rec.status.lock() {
                    if matches!(status.phase, PHASE_RECORDING | PHASE_PAUSED) {
                        status.phase = PHASE_PAUSED;
                        status.elapsed_secs = secs;
                        status.error_code = if window_target.as_ref().is_some_and(|target| {
                            window_problem(target, window_baseline) == Some(ERROR_WINDOW_MINIMIZED)
                        }) {
                            ERROR_WINDOW_MINIMIZED
                        } else {
                            0
                        };
                    }
                }
            }
            let (lock, _) = &*slot;
            let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(code) = guard.error {
                match window_target.as_ref().and_then(|target| {
                    window_problem(target, window_baseline)
                }) {
                    Some(state) => interrupt = Some(state),
                    None => failure = Some(code),
                }
                drop(guard);
                stop.store(true, Ordering::Release);
                break;
            }
            drop(guard);
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        if clock_paused {
            clock.resume();
            clock_paused = false;
            next = Instant::now();
            if let Ok(mut status) = rec.status.lock() {
                if status.phase == PHASE_PAUSED {
                    status.phase = PHASE_RECORDING;
                }
                status.error_code = 0;
            }
        }
        let now = Instant::now();
        if next > now {
            let wait = (next - now).min(Duration::from_millis(10));
            thread::sleep(wait);
            continue;
        }
        let (lock, _) = &*slot;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(code) = guard.error {
            match window_target.as_ref().and_then(|target| {
                window_problem(target, window_baseline)
            }) {
                Some(ERROR_WINDOW_MINIMIZED) => {
                    paused.store(true, Ordering::Release);
                    drop(guard);
                    continue;
                }
                Some(state) => interrupt = Some(state),
                None => failure = Some(code),
            }
        } else if guard.ready
            && guard.width == width
            && guard.height == height
            && guard.frame.len() == frame_bytes
        {
            if stdin.write_all(&guard.frame).is_err() {
                failure = Some(ERROR_ENCODER);
            } else {
                frames_written += 1;
                if frames_written == 1 {
                    target.notice(REGION_FIRST_FRAME);
                }
            }
        } else {
            failure = Some(ERROR_CAPTURE);
        }
        drop(guard);
        if failure.is_some() || interrupt.is_some() {
            stop.store(true, Ordering::Release);
            break;
        }
        let elapsed = clock.elapsed();
        if last_report.elapsed() >= Duration::from_millis(200) {
            last_report = Instant::now();
            if let Ok(mut status) = rec.status.lock() {
                status.elapsed_secs = elapsed.as_secs().min(u64::from(u32::MAX)) as u32;
            }
        }
        next = next + frame_time;
        if next + frame_time < Instant::now() {
            next = Instant::now();
        }
    }
    let elapsed = clock.finish();
    if let Ok(mut status) = rec.status.lock() {
        status.elapsed_secs = elapsed.as_secs().min(u64::from(u32::MAX)) as u32;
        if status.phase != PHASE_ERROR {
            status.phase = PHASE_STOPPING;
        }
    }

    stop.store(true, Ordering::Release);
    drop(stdin);
    let encoded = child.wait().map(|status| status.success()).unwrap_or(false);
    let _ = capture.join();
    let mut ready_tracks: Vec<audio::MixTrack> = Vec::new();
    for (source, gain, path, handle) in audio_handles {
        let ok = matches!(handle.join(), Ok(Ok(())))
            && fs::metadata(&path).map(|meta| meta.len() > 44).unwrap_or(false);
        if ok {
            ready_tracks.push(audio::MixTrack { path, gain, source });
        } else {
            failed_capture |= source.bit();
            let _ = fs::remove_file(&path);
        }
    }
    if let Some(code) = failure {
        let _ = fs::remove_file(&video_path);
        let _ = fs::remove_file(&system_wav);
        let _ = fs::remove_file(&mic_wav);
        let _ = fs::remove_file(&output);
        return Err(code);
    }
    if !encoded && frames_written == 0 {
        let _ = fs::remove_file(&video_path);
        let _ = fs::remove_file(&system_wav);
        let _ = fs::remove_file(&mic_wav);
        return Ok(RecordOutcome::Cancelled);
    }
    if !encoded {
        let _ = fs::remove_file(&video_path);
        let _ = fs::remove_file(&system_wav);
        let _ = fs::remove_file(&mic_wav);
        return Err(ERROR_ENCODER);
    }
    if !video_path.is_file() || fs::metadata(&video_path).map_or(true, |m| m.len() == 0) {
        let _ = fs::remove_file(&video_path);
        let _ = fs::remove_file(&system_wav);
        let _ = fs::remove_file(&mic_wav);
        return Err(ERROR_ENCODER);
    }
    let mut audio_report = AudioOutcome::reported(0, 0);
    let mut finalized_with_audio = false;
    if audio_enabled {
        let available: u8 = ready_tracks
            .iter()
            .fold(0, |mask, track| mask | track.source.bit());
        audio_report = AudioOutcome::reported(0, capture_warning(failed_capture, available));
        if !ready_tracks.is_empty() {
            let _ = fs::remove_file(&output);
            if audio::mux(&ffmpeg, &video_path, &ready_tracks, &output) {
                audio_report.tracks = available;
                finalized_with_audio = true;
            } else if ready_tracks.len() > 1 {
                for track in &ready_tracks {
                    let _ = fs::remove_file(&output);
                    if audio::mux(&ffmpeg, &video_path, std::slice::from_ref(track), &output) {
                        audio_report.tracks = track.source.bit();
                        audio_report.warning = AUDIO_WARNING_MIX_FAILED;
                        finalized_with_audio = true;
                        break;
                    }
                }
                if !finalized_with_audio {
                    audio_report.tracks = 0;
                    audio_report.warning = AUDIO_WARNING_MUX_FAILED;
                }
            } else {
                audio_report.tracks = 0;
                audio_report.warning = AUDIO_WARNING_MUX_FAILED;
            }
        }
        for track in &ready_tracks {
            let _ = fs::remove_file(&track.path);
        }
        let _ = fs::remove_file(&system_wav);
        let _ = fs::remove_file(&mic_wav);
    }
    if finalized_with_audio {
        let _ = fs::remove_file(&video_path);
    } else if video_path != output {
        let _ = fs::remove_file(&output);
        if fs::rename(&video_path, &output).is_err() {
            let _ = fs::remove_file(&video_path);
            return Err(ERROR_ENCODER);
        }
    }
    Ok(match interrupt {
        Some(code) => RecordOutcome::SavedWithError(elapsed, code, audio_report),
        None => RecordOutcome::Saved(elapsed, audio_report),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_status_round_trips_and_preserves_nonzero_reply() {
        for (phase, secs, err) in [(PHASE_IDLE, 0, 0), (PHASE_STARTING, 59, 0), (PHASE_RECORDING, 3600, 0), (PHASE_PAUSED, 42, 0), (PHASE_STOPPING, 12, 0), (PHASE_ERROR, 77, ERROR_ENCODER)] {
            let status = Status {
                phase,
                elapsed_secs: secs,
                error_code: err,
                audio_tracks: AUDIO_TRACK_SYSTEM | AUDIO_TRACK_MIC,
                audio_warning: AUDIO_WARNING_MIX_FAILED,
                audio_known: true,
            };
            let packed = pack(&status);
            assert_ne!(packed, 0);
            assert_eq!(unpack(packed), status);
        }
        assert!(Status { phase: PHASE_STOPPING, ..Default::default() }.active());
        assert!(Status { phase: PHASE_PAUSED, ..Default::default() }.active());
        assert!(!Status { phase: PHASE_IDLE, ..Default::default() }.active());
        assert_eq!(unpack(0), Status::default());
    }

    #[test]
    fn audio_track_keys_and_capture_warnings_reflect_retained_tracks() {
        assert_eq!(
            audio_tracks_key(AUDIO_TRACK_SYSTEM | AUDIO_TRACK_MIC),
            "实际保留音轨：系统声音 + 麦克风"
        );
        assert_eq!(audio_tracks_key(AUDIO_TRACK_SYSTEM), "实际保留音轨：系统声音");
        assert_eq!(audio_tracks_key(AUDIO_TRACK_MIC), "实际保留音轨：麦克风");
        assert_eq!(audio_tracks_key(0), "实际保留音轨：无声");
        assert_eq!(capture_warning(0, 0), 0);
        assert_eq!(
            capture_warning(AUDIO_TRACK_MIC, AUDIO_TRACK_SYSTEM),
            AUDIO_WARNING_MIC_FAILED
        );
        assert_eq!(
            capture_warning(AUDIO_TRACK_SYSTEM, AUDIO_TRACK_MIC),
            AUDIO_WARNING_SYSTEM_FAILED
        );
        assert_eq!(
            capture_warning(AUDIO_TRACK_SYSTEM | AUDIO_TRACK_MIC, 0),
            AUDIO_WARNING_ALL_FAILED
        );
    }
}
