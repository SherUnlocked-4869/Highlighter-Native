//! First product recording slice: capture one selected physical monitor with
//! Windows Graphics Capture and encode it as video-only WebM through FFmpeg.
//! The recorder runs only in the resident host; UI processes ask for start/stop/status.
mod wgc;
mod audio;
mod projects;
pub use projects::*;
use crate::{
    STATE,
    home::{RECORD_DISCARD, RECORD_STATUS, RECORD_STOP, RECORD_TOGGLE_PAUSE},
    ui_process::UiChild,
};
use crate::settings::recording::{self, RecordingSettings};
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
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
pub const ERROR_DISK: u8 = 11;
pub const ERROR_ENCODER_VPX: u8 = 12;
pub const ERROR_ENCODER_VORBIS: u8 = 13;
pub const AUDIO_TRACK_SYSTEM: u8 = 1;
pub const AUDIO_TRACK_MIC: u8 = 2;
pub const AUDIO_WARNING_SYSTEM_FAILED: u8 = 1;
pub const AUDIO_WARNING_MIC_FAILED: u8 = 2;
pub const AUDIO_WARNING_ALL_FAILED: u8 = 3;
pub const AUDIO_WARNING_MIX_FAILED: u8 = 4;
pub const AUDIO_WARNING_MUX_FAILED: u8 = 5;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const VIDEO_PART_NAME: &str = "video.part";
const META_NAME: &str = "meta.txt";
const RECOVERED_MARKER: &str = "recovered.txt";
const RECORDING_TMP_DIR: &str = ".recording";
const RECOVERY_DIR: &str = ".recovery";
const ENCODER_WAIT: Duration = Duration::from_secs(5);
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
pub struct MicrophoneInfo {
    pub id: String,
    pub name: String,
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
    pub countdown_secs: u8,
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
        ERROR_NO_ENCODER => "未找到可用的 FFmpeg 编码组件（请安装完整版并加入 PATH，或将 ffmpeg.exe 放在程序目录）",
        ERROR_OUTPUT => "无法创建录制保存目录",
        ERROR_CAPTURE => "屏幕捕获启动或读取失败",
        ERROR_ENCODER => "FFmpeg 编码进程异常退出，录制文件可能不完整",
        ERROR_REGION => "区域录制选区已失效，请重新框选",
        ERROR_WINDOW_CLOSED => "录制窗口已关闭或不可见，录制已结束",
        ERROR_WINDOW_MINIMIZED => "录制窗口已最小化；请还原窗口后继续录制或重新开始",
        ERROR_WINDOW_RESIZED => "录制窗口尺寸已变化，录制已结束",
        ERROR_WINDOW_BLOCKED => "所选窗口无法捕获（可能已禁止捕获或受保护）",
        ERROR_DISK => "无法写入录制文件（磁盘空间不足或路径不可写）",
        ERROR_ENCODER_VPX => "FFmpeg 缺少 VP8（libvpx）视频编码支持，请更换完整版 FFmpeg",
        ERROR_ENCODER_VORBIS => "FFmpeg 缺少 Vorbis（libvorbis）音频编码支持，请关闭声音录制或更换完整版 FFmpeg",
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
    let countdown = usize::from(status.countdown_secs.min(99));
    phase
        | (elapsed << 8)
        | (error << 40)
        | (tracks << 48)
        | (warning << 50)
        | (known << 54)
        | (countdown << 55)
}
pub fn unpack(value: usize) -> Status {
    Status {
        phase: (value & 0xff) as u8,
        elapsed_secs: ((value >> 8) & 0xffff_ffff) as u32,
        error_code: ((value >> 40) & 0xff) as u8,
        audio_tracks: ((value >> 48) & 3) as u8,
        audio_warning: ((value >> 50) & 15) as u8,
        audio_known: ((value >> 54) & 1) != 0,
        countdown_secs: ((value >> 55) & 0xff) as u8,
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
struct Encoder {
    path: PathBuf,
    vorbis: bool,
}
pub(crate) struct RegionStart {
    target: RegionTarget,
    plan: RegionPlan,
    settings: RecordingSettings,
    ffmpeg: Encoder,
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
    fn mode(&self) -> &'static str {
        match self {
            Self::Display(_) => "display",
            Self::Region { .. } => "region",
            Self::Window { .. } => "window",
        }
    }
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
    discard: Arc<AtomicBool>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
    bar_region: Mutex<Option<[i32; 4]>>,
}
fn recorder() -> &'static Recorder {
    static RECORDER: OnceLock<Recorder> = OnceLock::new();
    RECORDER.get_or_init(|| Recorder {
        status: Mutex::new(Status { phase: PHASE_IDLE, ..Default::default() }),
        stop: Arc::new(AtomicBool::new(false)),
        paused: Arc::new(AtomicBool::new(false)),
        discard: Arc::new(AtomicBool::new(false)),
        worker: Mutex::new(None),
        bar_region: Mutex::new(None),
    })
}
/// Input devices for the recording workbench's microphone selector.
pub fn microphones() -> Vec<MicrophoneInfo> {
    audio::list_microphones()
        .into_iter()
        .map(|(id, name)| MicrophoneInfo { id, name })
        .collect()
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
            if !visible_recording_name(&name) {
                return None;
            }
            Some((meta.modified().ok()?, RecordedFile { path, name, size: meta.len() }))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.name.cmp(&a.1.name)));
    files.into_iter().take(limit.min(20)).map(|(_, file)| file).collect()
}
fn exported_recording_name(name: &str) -> bool {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let Some((_, suffix)) = stem.rsplit_once("-export") else {
        return false;
    };
    suffix.is_empty()
        || suffix
            .strip_prefix('-')
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}
fn visible_recording_name(name: &str) -> bool {
    !(name.starts_with('.')
        || name.contains(".part")
        || name.contains(".video.")
        || name.contains(".system.")
        || name.contains(".mic.")
        || exported_recording_name(name))
}
fn recovered_file_name(stem: &str, suffix: u32) -> String {
    if suffix <= 1 {
        format!("{stem}-recovered.webm")
    } else {
        format!("{stem}-recovered-{suffix}.webm")
    }
}
fn session_directory(output: &Path) -> Option<PathBuf> {
    let dir = output.parent()?;
    let root = dir.join(RECORDING_TMP_DIR);
    fs::create_dir_all(&root).ok()?;
    let stem = output
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "recording".to_owned());
    let mut path = root.join(&stem);
    let mut suffix = 1u32;
    while path.exists() {
        path = root.join(format!("{stem}-{suffix}"));
        suffix += 1;
    }
    fs::create_dir(&path).ok()?;
    Some(path)
}
fn discard_session(session_dir: &Path) {
    let _ = fs::remove_dir_all(session_dir);
}
fn preserve_session(session_dir: &Path) -> Option<PathBuf> {
    let root = session_dir.parent().and_then(Path::parent)?;
    let target_root = root.join(RECOVERY_DIR);
    if fs::create_dir_all(&target_root).is_err() {
        return None;
    }
    let name = session_dir.file_name()?;
    let mut target = target_root.join(name);
    let mut suffix = 1u32;
    while target.exists() {
        target = target_root.join(format!("{}-{suffix}", name.to_string_lossy()));
        suffix += 1;
    }
    fs::rename(session_dir, &target).ok().map(|_| target)
}
fn read_session_info(session_dir: &Path) -> (u32, u32, String, u32, u32) {
    let mut system = 100u32;
    let mut microphone = 100u32;
    let mut mode = String::new();
    let mut width = 0u32;
    let mut height = 0u32;
    if let Ok(text) = fs::read_to_string(session_dir.join(META_NAME)) {
        for line in text.lines() {
            if let Some(value) = line
                .strip_prefix("system_gain=")
                .and_then(|value| value.trim().parse::<u32>().ok())
            {
                system = value.clamp(1, 200);
            } else if let Some(value) = line
                .strip_prefix("microphone_gain=")
                .and_then(|value| value.trim().parse::<u32>().ok())
            {
                microphone = value.clamp(1, 200);
            } else if let Some(value) = line.strip_prefix("mode=") {
                let value = value.trim();
                if crate::settings::recording::MODES.contains(&value) {
                    mode = value.to_owned();
                }
            } else if let Some(value) = line
                .strip_prefix("width=")
                .and_then(|value| value.trim().parse::<u32>().ok())
            {
                width = value;
            } else if let Some(value) = line
                .strip_prefix("height=")
                .and_then(|value| value.trim().parse::<u32>().ok())
            {
                height = value;
            }
        }
    }
    (system, microphone, mode, width, height)
}
fn pending_sessions_in(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut sessions = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if !path.is_dir() || path.join(RECOVERED_MARKER).is_file() {
            continue;
        }
        let video = path.join(VIDEO_PART_NAME);
        if fs::metadata(&video)
            .map(|meta| meta.is_file() && meta.len() > 0)
            .unwrap_or(false)
        {
            sessions.push(path);
        }
    }
    sessions.sort();
    sessions
}
/// Number of interrupted recording sessions that still await recovery. The
/// workbench only calls this while no recording is active so `.recording`
/// holds stale material only.
pub fn recovery_pending(settings: &RecordingSettings) -> usize {
    let dir = output_dir(settings);
    pending_sessions_in(&dir.join(RECOVERY_DIR)).len()
        + pending_sessions_in(&dir.join(RECORDING_TMP_DIR)).len()
}
fn unique_recovered_path(dir: &Path, stem: &str) -> PathBuf {
    let mut suffix = 1u32;
    let mut path = dir.join(recovered_file_name(stem, suffix));
    while path.exists() {
        suffix += 1;
        path = dir.join(recovered_file_name(stem, suffix));
    }
    path
}
fn remux_video(ffmpeg: &Path, video: &Path, output: &Path) -> bool {
    let status = Command::new(ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-fflags",
            "+genpts",
            "-i",
        ])
        .arg(video)
        .args(["-map", "0:v:0", "-c:v", "copy", "-f", "webm"])
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    status.map(|status| status.success()).unwrap_or(false)
        && output.metadata().map(|meta| meta.len() > 0).unwrap_or(false)
}
/// A WAV header written before a crash still has zero RIFF/data sizes. Use
/// the original file when its sizes are valid, otherwise copy it inside the
/// session folder with repaired sizes so the source material stays untouched.
fn prepare_recoverable_wav(session_dir: &Path, source: &Path) -> Option<(PathBuf, bool)> {
    let mut file = fs::File::open(source).ok()?;
    let file_len = file.metadata().ok()?.len();
    if file_len <= 44 {
        return None;
    }
    let mut header = vec![0u8; file_len.min(4096) as usize];
    file.read_exact(&mut header).ok()?;
    if header.len() < 12 || &header[..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    let mut data_size_pos = None;
    let mut data_start = None;
    while pos + 8 <= header.len() {
        let id = &header[pos..pos + 4];
        let size = u32::from_le_bytes(header[pos + 4..pos + 8].try_into().ok()?) as usize;
        if id == b"data" {
            data_size_pos = Some((pos + 4) as u64);
            data_start = Some((pos + 8) as u64);
            break;
        }
        let next = pos.checked_add(8)?.checked_add(size)?.checked_add(size & 1)?;
        if next <= pos || next > header.len() {
            break;
        }
        pos = next;
    }
    let data_size_pos = data_size_pos?;
    let data_start = data_start?;
    let file_len = u64::from(file_len);
    if file_len <= data_start {
        return None;
    }
    let actual_data = (file_len - data_start).min(u64::from(u32::MAX)) as u32;
    let actual_riff = file_len.saturating_sub(8).min(u64::from(u32::MAX)) as u32;
    let stored_riff = u32::from_le_bytes(header[4..8].try_into().ok()?);
    let stored_data =
        u32::from_le_bytes(header[data_size_pos as usize..data_size_pos as usize + 4].try_into().ok()?);
    if stored_riff == actual_riff && stored_data == actual_data {
        return Some((source.to_path_buf(), false));
    }
    let name = source.file_name()?;
    let copy_path = session_dir.join(format!("recover-{}", name.to_string_lossy()));
    fs::copy(source, &copy_path).ok()?;
    let mut out = fs::OpenOptions::new().write(true).open(&copy_path).ok()?;
    out.seek(SeekFrom::Start(4)).ok()?;
    out.write_all(&actual_riff.to_le_bytes()).ok()?;
    out.seek(SeekFrom::Start(data_size_pos)).ok()?;
    out.write_all(&actual_data.to_le_bytes()).ok()?;
    out.flush().ok()?;
    drop(out);
    Some((copy_path, true))
}
fn recover_session(ffmpeg: &Path, session_dir: &Path, output_dir: &Path) -> bool {
    let video = session_dir.join(VIDEO_PART_NAME);
    if !video.is_file() || fs::metadata(&video).map(|meta| meta.len() == 0).unwrap_or(true) {
        return false;
    }
    let Some(stem) = session_dir.file_name().map(|name| name.to_string_lossy().into_owned()) else {
        return false;
    };
    let output = unique_recovered_path(output_dir, &stem);
    let (system_gain, microphone_gain, mode, width, height) = read_session_info(session_dir);
    let mut tracks: Vec<audio::MixTrack> = Vec::new();
    let mut temporary = Vec::new();
    for (name, gain, source) in [
        ("system.audio.wav", system_gain, audio::Source::System),
        ("mic.audio.wav", microphone_gain, audio::Source::Microphone),
    ] {
        let path = session_dir.join(name);
        if fs::metadata(&path)
            .map(|meta| meta.is_file() && meta.len() > 44)
            .unwrap_or(false)
            && let Some((ready, is_copy)) = prepare_recoverable_wav(session_dir, &path)
        {
            if is_copy {
                temporary.push(ready.clone());
            }
            tracks.push(audio::MixTrack { path: ready, gain, source });
        }
    }
    let mut ok = false;
    let mut used_mask = 0u8;
    if !tracks.is_empty() {
        let all_mask = tracks.iter().fold(0u8, |mask, track| mask | track.source.bit());
        let _ = fs::remove_file(&output);
        if audio::mux(ffmpeg, &video, &tracks, &output) {
            ok = true;
            used_mask = all_mask;
        } else if tracks.len() > 1 {
            for track in &tracks {
                let _ = fs::remove_file(&output);
                if audio::mux(ffmpeg, &video, std::slice::from_ref(track), &output) {
                    ok = true;
                    used_mask = track.source.bit();
                    break;
                }
            }
        }
    }
    if used_mask != 0 {
        projects::retain_tracks(&output, &tracks, used_mask);
    }
    for copy in &temporary {
        let _ = fs::remove_file(copy);
    }
    if !ok {
        let _ = fs::remove_file(&output);
        ok = remux_video(ffmpeg, &video, &output);
        used_mask = 0;
    }
    if !ok {
        let _ = fs::remove_file(&output);
        return false;
    }
    let _ = fs::write(session_dir.join(RECOVERED_MARKER), output.to_string_lossy().as_bytes());
    record_recovered_project(session_dir, &output, tracks_from_mask(used_mask), &mode, width, height);
    true
}
/// Recover interrupted session material into new WebM files without
/// overwriting the source material. Only the host calls this while idle.
pub fn recover() -> Result<(usize, usize), &'static str> {
    if status().active() {
        return Err("已有录制正在进行");
    }
    let settings = RecordingSettings::load();
    let dir = output_dir(&settings);
    let mut sessions = pending_sessions_in(&dir.join(RECOVERY_DIR));
    sessions.extend(pending_sessions_in(&dir.join(RECORDING_TMP_DIR)));
    if sessions.is_empty() {
        return Ok((0, 0));
    }
    let ffmpeg = find_ffmpeg().map_err(error_key)?.path;
    let mut recovered = 0usize;
    let mut failed = 0usize;
    for session in sessions {
        if recover_session(&ffmpeg, &session, &dir) {
            recovered += 1;
        } else {
            failed += 1;
        }
    }
    Ok((recovered, failed))
}
fn ffmpeg_disk_failure(stderr: &str) -> bool {
    let text = stderr.to_ascii_lowercase();
    [
        "no space left",
        "disk full",
        "not enough space",
        "quota exceeded",
        "磁盘空间不足",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}
fn wait_encoder(child: &mut std::process::Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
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
fn parse_ffmpeg_encoders(output: &str) -> (bool, bool) {
    let mut vpx = false;
    let mut vorbis = false;
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let Some(flags) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        if flags.len() != 6 || !flags.chars().all(|c| "VASFXBD.".contains(c)) {
            continue;
        }
        if name == "libvpx" {
            vpx = true;
        } else if name == "libvorbis" {
            vorbis = true;
        }
    }
    (vpx, vorbis)
}
fn probe_ffmpeg(path: &Path) -> Option<(bool, bool)> {
    let output = Command::new(path)
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(parse_ffmpeg_encoders(&String::from_utf8_lossy(&output.stdout)))
}
/// Prefer an encoder beside the executable (or in its tools folder), then
/// fall back to PATH. Every candidate must provide the libvpx encoder; the
/// libvorbis capability is reported so audio requests get a specific error.
fn find_ffmpeg() -> Result<Encoder, u8> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for candidate in [dir.join("ffmpeg.exe"), dir.join("tools").join("ffmpeg.exe")] {
            if candidate.is_file() {
                candidates.push(candidate);
            }
        }
    }
    candidates.push(PathBuf::from("ffmpeg"));
    let mut vpx_missing = false;
    for candidate in candidates {
        let Some((vpx, vorbis)) = probe_ffmpeg(&candidate) else {
            continue;
        };
        if vpx {
            return Ok(Encoder { path: candidate, vorbis });
        }
        vpx_missing = true;
    }
    Err(if vpx_missing { ERROR_ENCODER_VPX } else { ERROR_NO_ENCODER })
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
    rec.discard.store(false, Ordering::Release);
    if let Ok(mut status) = rec.status.lock() {
        *status = Status { phase: PHASE_STARTING, ..Default::default() };
    }
}

fn spawn_worker(
    rec: &'static Recorder,
    target: RunTarget,
    settings: RecordingSettings,
    ffmpeg: Option<Encoder>,
    output: PathBuf,
) -> Result<(), &'static str> {
    let mode = target.mode();
    let handle = thread::Builder::new()
        .name("highlighter-recording".into())
        .spawn(move || {
            let result = run_recording(&target, settings, output.clone(), ffmpeg);
            if let Ok(mut status) = rec.status.lock() {
                status.countdown_secs = 0;
                match result {
                    Ok(RecordOutcome::Saved(elapsed, audio, width, height)) => {
                        status.phase = PHASE_IDLE;
                        status.elapsed_secs = elapsed.as_secs().min(u64::from(u32::MAX)) as u32;
                        status.error_code = 0;
                        apply_audio(&mut status, audio);
                        recording::set_last_output(&output);
                        projects::record_completed_project(
                            &output, elapsed, audio, false, mode, width, height,
                        );
                    }
                    Ok(RecordOutcome::SavedWithError(elapsed, code, audio, width, height)) => {
                        status.phase = PHASE_ERROR;
                        status.elapsed_secs = elapsed.as_secs().min(u64::from(u32::MAX)) as u32;
                        status.error_code = code;
                        apply_audio(&mut status, audio);
                        recording::set_last_output(&output);
                        projects::record_completed_project(
                            &output, elapsed, audio, true, mode, width, height,
                        );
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
    let ffmpeg = find_ffmpeg().map_err(error_key)?;
    if (settings.audio_system || settings.audio_microphone) && !ffmpeg.vorbis {
        return Err(error_key(ERROR_ENCODER_VORBIS));
    }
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
/// Abort the active session and delete its partial material without saving a
/// recording file or touching the last successful output path.
pub fn discard() {
    let rec = recorder();
    if let Ok(mut status) = rec.status.lock() {
        if status.active() {
            rec.discard.store(true, Ordering::Release);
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
        RECORD_DISCARD => {
            discard();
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

#[derive(Clone, Copy)]
enum CursorSpace {
    Fixed { origin_x: i32, origin_y: i32, width: i32, height: i32 },
    Window(HWND),
}
impl CursorSpace {
    fn position(self, frame_width: usize, frame_height: usize) -> Option<(f32, f32)> {
        if frame_width == 0 || frame_height == 0 {
            return None;
        }
        let mut point = windows_sys::Win32::Foundation::POINT::default();
        if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point) } == 0 {
            return None;
        }
        let (left, top, width, height) = match self {
            Self::Fixed { origin_x, origin_y, width, height } => (origin_x, origin_y, width, height),
            Self::Window(hwnd) => {
                let [left, top, right, bottom] = window_frame(hwnd)?;
                (left, top, (right - left).max(1), (bottom - top).max(1))
            }
        };
        if width <= 0 || height <= 0 || point.x < left || point.y < top
            || point.x >= left.saturating_add(width) || point.y >= top.saturating_add(height)
        {
            return None;
        }
        Some((
            (point.x - left) as f32 * frame_width as f32 / width as f32,
            (point.y - top) as f32 * frame_height as f32 / height as f32,
        ))
    }
}

fn monitor_area(monitor: HMONITOR) -> Option<[i32; 4]> {
    let mut info = MONITORINFO::default();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    Some([info.rcMonitor.left, info.rcMonitor.top, info.rcMonitor.right, info.rcMonitor.bottom])
}

fn draw_cursor_highlight(frame: &mut [u8], width: usize, height: usize, cx: f32, cy: f32) {
    if width == 0 || height == 0 || frame.len() < width.saturating_mul(height).saturating_mul(4) {
        return;
    }
    let outer = 22.0_f32;
    let ring_outer = 19.0_f32;
    let ring_inner = 15.0_f32;
    let dot = 3.0_f32;
    let x0 = (cx - outer).floor().max(0.0) as usize;
    let y0 = (cy - outer).floor().max(0.0) as usize;
    let x1 = ((cx + outer).ceil() + 1.0).min(width as f32).max(0.0) as usize;
    let y1 = ((cy + outer).ceil() + 1.0).min(height as f32).max(0.0) as usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let distance = (dx * dx + dy * dy).sqrt();
            let alpha: f32 = if distance <= dot {
                0.85
            } else if distance >= ring_inner && distance <= ring_outer {
                0.80
            } else if distance > ring_outer && distance <= outer {
                0.22
            } else {
                continue;
            };
            let index = (y * width + x) * 4;
            let [b, g, r] = [frame[index], frame[index + 1], frame[index + 2]];
            let weight = (alpha.clamp(0.0, 1.0) * 1000.0).round() as u32;
            let blend = |dst: u8, src: u8| -> u8 {
                ((u32::from(dst) * (1000 - weight) + u32::from(src) * weight) / 1000) as u8
            };
            frame[index] = blend(b, 0);
            frame[index + 1] = blend(g, 210);
            frame[index + 2] = blend(r, 255);
            frame[index + 3] = 255;
        }
    }
}

enum RecordOutcome {
    Saved(Duration, AudioOutcome, u32, u32),
    SavedWithError(Duration, u8, AudioOutcome, u32, u32),
    Cancelled,
}
fn run_recording(
    target: &RunTarget,
    settings: RecordingSettings,
    output: PathBuf,
    ffmpeg: Option<Encoder>,
) -> Result<RecordOutcome, u8> {
    let rec = recorder();
    let stop = rec.stop.clone();
    let encoder = match ffmpeg {
        Some(encoder) => encoder,
        None => find_ffmpeg()?,
    };
    if (settings.audio_system || settings.audio_microphone) && !encoder.vorbis {
        return Err(ERROR_ENCODER_VORBIS);
    }
    let ffmpeg = encoder.path;
    // Countdown is interruptible by the Stop button and never creates a file.
    for remaining in (1..=settings.countdown).rev() {
        if let Ok(mut status) = rec.status.lock() {
            status.countdown_secs = remaining.min(99) as u8;
        }
        let until = Instant::now() + Duration::from_secs(1);
        while Instant::now() < until {
            if stop.load(Ordering::Acquire) {
                return Ok(RecordOutcome::Cancelled);
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
    if let Ok(mut status) = rec.status.lock() {
        status.countdown_secs = 0;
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
    let cursor_space = if let Some(target) = &window_target {
        CursorSpace::Window(target.hwnd as HWND)
    } else if let Some(plan) = &region {
        match target {
            RunTarget::Region { target, .. } => CursorSpace::Fixed {
                origin_x: target.monitor_rect[0] + plan.left as i32,
                origin_y: target.monitor_rect[1] + plan.top as i32,
                width: plan.width as i32,
                height: plan.height as i32,
            },
            _ => CursorSpace::Fixed { origin_x: 0, origin_y: 0, width: 0, height: 0 },
        }
    } else if let Some(rect) = monitor_area(monitor as HMONITOR) {
        CursorSpace::Fixed {
            origin_x: rect[0],
            origin_y: rect[1],
            width: rect[2] - rect[0],
            height: rect[3] - rect[1],
        }
    } else {
        CursorSpace::Fixed { origin_x: 0, origin_y: 0, width: 0, height: 0 }
    };
    let cursor_highlight = settings.cursor_highlight;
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
                match source.next_frame(&capture_stop) {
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
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => break,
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
    let (width_u32, height_u32) = (
        u32::try_from(width).unwrap_or(0),
        u32::try_from(height).unwrap_or(0),
    );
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
    let session_dir = match session_directory(&output) {
        Some(dir) => dir,
        None => {
            stop.store(true, Ordering::Release);
            let _ = capture.join();
            return Err(ERROR_DISK);
        }
    };
    let _ = fs::write(
        session_dir.join(META_NAME),
        format!(
            "system_gain={}\nmicrophone_gain={}\nmode={}\nwidth={}\nheight={}\n",
            settings.audio_system_gain,
            settings.audio_microphone_gain,
            target.mode(),
            width_u32,
            height_u32
        ),
    );
    let audio_requests: Vec<(audio::Source, u32, String)> = {
        let mut requests = Vec::new();
        if settings.audio_system {
            requests.push((audio::Source::System, settings.audio_system_gain, String::new()));
        }
        if settings.audio_microphone {
            requests.push((
                audio::Source::Microphone,
                settings.audio_microphone_gain,
                settings.audio_microphone_device_id.clone(),
            ));
        }
        requests
    };
    let audio_enabled = !audio_requests.is_empty();
    let system_wav = session_dir.join("system.audio.wav");
    let mic_wav = session_dir.join("mic.audio.wav");
    let video_path = session_dir.join(VIDEO_PART_NAME);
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
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) => {
            stop.store(true, Ordering::Release);
            let _ = capture.join();
            discard_session(&session_dir);
            return Err(ERROR_NO_ENCODER);
        }
    };
    let Some(mut stdin) = child.stdin.take() else {
        stop.store(true, Ordering::Release);
        let _ = child.kill();
        let _ = child.wait();
        let _ = capture.join();
        let _ = fs::remove_file(&output);
        discard_session(&session_dir);
        return Err(ERROR_ENCODER);
    };
    let stderr_thread = child.stderr.take().and_then(|mut stderr| {
        thread::Builder::new()
            .name("highlighter-ffmpeg-stderr".into())
            .spawn(move || {
                let mut tail = Vec::new();
                let mut chunk = [0u8; 1024];
                loop {
                    match stderr.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => {
                            tail.extend_from_slice(&chunk[..count]);
                            if tail.len() > 8192 {
                                let drop = tail.len() - 8192;
                                tail.drain(..drop);
                            }
                        }
                    }
                }
                String::from_utf8_lossy(&tail).into_owned()
            })
            .ok()
    });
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
    for (source, gain, device_id) in audio_requests {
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
            .spawn(move || {
                audio::capture(
                    &path_for_thread,
                    source,
                    &device_id,
                    stop_audio,
                    paused_audio,
                    clock_audio,
                )
            })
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
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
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
            if cursor_highlight
                && let Some((cx, cy)) = cursor_space.position(width, height)
            {
                draw_cursor_highlight(
                    &mut guard.frame,
                    width as usize,
                    height as usize,
                    cx,
                    cy,
                );
            }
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
    let user_stop = rec
        .status
        .lock()
        .map(|status| status.phase == PHASE_STOPPING)
        .unwrap_or(false);
    let elapsed = clock.finish();
    if let Ok(mut status) = rec.status.lock() {
        status.elapsed_secs = elapsed.as_secs().min(u64::from(u32::MAX)) as u32;
        if status.phase != PHASE_ERROR {
            status.phase = PHASE_STOPPING;
        }
    }

    stop.store(true, Ordering::Release);
    drop(stdin);
    let encoded = wait_encoder(&mut child, ENCODER_WAIT);
    let encoder_error = stderr_thread
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let disk_failure = ffmpeg_disk_failure(&encoder_error);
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
    if rec.discard.load(Ordering::Acquire) {
        let _ = fs::remove_file(&output);
        discard_session(&session_dir);
        return Ok(RecordOutcome::Cancelled);
    }
    if let Some(code) = failure {
        let code = if code == ERROR_ENCODER && disk_failure { ERROR_DISK } else { code };
        if frames_written > 0 {
            if let Some(session) = preserve_session(&session_dir) {
                let mask = ready_tracks
                    .iter()
                    .fold(0u8, |mask, track| mask | track.source.bit());
                record_interrupted_project(&session, elapsed, tracks_from_mask(mask), target.mode(), width_u32, height_u32);
            }
        } else {
            discard_session(&session_dir);
        }
        let _ = fs::remove_file(&output);
        return Err(code);
    }
    if frames_written == 0 {
        discard_session(&session_dir);
        let _ = fs::remove_file(&output);
        if let Some(code) = interrupt {
            return Err(code);
        }
        if disk_failure {
            return Err(ERROR_DISK);
        }
        if !encoded && !user_stop {
            return Err(ERROR_ENCODER);
        }
        return Ok(RecordOutcome::Cancelled);
    }
    if !encoded {
        if let Some(session) = preserve_session(&session_dir) {
            let mask = ready_tracks
                .iter()
                .fold(0u8, |mask, track| mask | track.source.bit());
            record_interrupted_project(&session, elapsed, tracks_from_mask(mask), target.mode(), width_u32, height_u32);
        }
        let _ = fs::remove_file(&output);
        return Err(if disk_failure { ERROR_DISK } else { ERROR_ENCODER });
    }
    if !video_path.is_file() || fs::metadata(&video_path).map_or(true, |m| m.len() == 0) {
        discard_session(&session_dir);
        let _ = fs::remove_file(&output);
        return Err(if disk_failure { ERROR_DISK } else { ERROR_ENCODER });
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
    }
    if finalized_with_audio {
        projects::retain_tracks(&output, &ready_tracks, audio_report.tracks);
        discard_session(&session_dir);
    } else {
        let _ = fs::remove_file(&output);
        if fs::rename(&video_path, &output).is_err() {
            if let Some(session) = preserve_session(&session_dir) {
                record_interrupted_project(&session, elapsed, tracks_from_mask(audio_report.tracks), target.mode(), width_u32, height_u32);
            }
            return Err(ERROR_DISK);
        }
        discard_session(&session_dir);
    }
    Ok(match interrupt {
        Some(code) => RecordOutcome::SavedWithError(
            elapsed,
            code,
            audio_report,
            width_u32,
            height_u32,
        ),
        None => RecordOutcome::Saved(elapsed, audio_report, width_u32, height_u32),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_highlight_marks_ring_and_clips_edges() {
        let mut frame = vec![10u8; 64 * 64 * 4];
        draw_cursor_highlight(&mut frame, 64, 64, 32.0, 32.0);
        let center = (32 * 64 + 32) * 4;
        assert!(frame[center + 2] > 10);
        let ring = (32 * 64 + 48) * 4;
        assert!(frame[ring + 1] > 10);
        let corner = (0 * 64 + 0) * 4;
        assert_eq!(&frame[corner..corner + 4], &[10, 10, 10, 10]);
        draw_cursor_highlight(&mut frame, 64, 64, -100.0, 140.0);
        let mut tiny = vec![0u8; 8];
        draw_cursor_highlight(&mut tiny, 1, 1, 0.0, 0.0);
    }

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
                countdown_secs: 0,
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

    #[test]
    fn recording_temp_names_and_recovered_names_stay_out_of_recent_list() {
        assert!(visible_recording_name("录屏-20261218-120000.webm"));
        assert!(!visible_recording_name(".hidden.webm"));
        assert!(!visible_recording_name("录屏-20261218-120000.video.webm"));
        assert!(!visible_recording_name("录屏-20261218-120000.part.webm"));
        assert_eq!(
            recovered_file_name("录屏-20261218-120000", 1),
            "录屏-20261218-120000-recovered.webm"
        );
        assert_eq!(
            recovered_file_name("录屏-20261218-120000", 2),
            "录屏-20261218-120000-recovered-2.webm"
        );
        assert_eq!(
            error_key(ERROR_DISK),
            "无法写入录制文件（磁盘空间不足或路径不可写）"
        );
        assert!(ffmpeg_disk_failure("av_interleaved_write_frame(): No space left on device"));
        assert!(ffmpeg_disk_failure("Error writing trailer: Disk full"));
        assert!(!ffmpeg_disk_failure("Conversion failed!"));
        assert_eq!(parse_ffmpeg_encoders("Encoders:\n V....D libvpx libvpx VP8 (codec vp8)\n A....D libvorbis libvorbis (codec vorbis)\n"), (true, true));
        assert_eq!(parse_ffmpeg_encoders(" V....D libvpx-vp9 libvpx VP9 (codec vp9)"), (false, false));
        assert_eq!(parse_ffmpeg_encoders(" A....D libvorbis libvorbis (codec vorbis)"), (false, true));
        assert_eq!(parse_ffmpeg_encoders(""), (false, false));
        assert_eq!(error_key(ERROR_ENCODER_VPX), "FFmpeg 缺少 VP8（libvpx）视频编码支持，请更换完整版 FFmpeg");
        assert_eq!(error_key(ERROR_ENCODER_VORBIS), "FFmpeg 缺少 Vorbis（libvorbis）音频编码支持，请关闭声音录制或更换完整版 FFmpeg");
    }
}
