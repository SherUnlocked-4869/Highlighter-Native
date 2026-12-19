//! Host-owned screen, region and window recording with WGC, WASAPI and FFmpeg.
mod wgc;
mod audio;
pub use audio::MicCheck;
mod media;
pub use media::*;
mod projects;
pub use projects::*;
mod tracks;
pub use tracks::AudioRoute;
mod controls;
mod ink;
pub(crate) use controls::close as close_controls;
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
        atomic::{AtomicBool, AtomicI64, Ordering},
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
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::{EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowDisplayAffinity, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, MONITORINFOF_PRIMARY, PostMessageW, SW_SHOWNORMAL, WM_APP, WS_EX_TOOLWINDOW}},
};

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
pub const PHASE_SAVED: u8 = 7;
pub const PHASE_PARTIAL: u8 = 8;
pub const PHASE_CANCELLED: u8 = 9;
pub const PHASE_DISCARDED: u8 = 10;
pub const ERROR_CONTROLS: u8 = 14;
pub const ERROR_INDEX: u8 = 15;
pub const ERROR_SLOW: u8 = 16;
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
pub const ERROR_ENCODER_H264: u8 = 12;
pub const ERROR_ENCODER_AAC: u8 = 13;
pub const AUDIO_TRACK_SYSTEM: u8 = 1;
pub const AUDIO_TRACK_MIC: u8 = 2;
pub const AUDIO_WARNING_SYSTEM_FAILED: u8 = 1;
pub const AUDIO_WARNING_MIC_FAILED: u8 = 2;
pub const AUDIO_WARNING_ALL_FAILED: u8 = 3;
pub const AUDIO_WARNING_MIX_FAILED: u8 = 4;
pub const AUDIO_WARNING_MUX_FAILED: u8 = 5;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const VIDEO_PART_NAME: &str = "video.mp4.part";
const LEGACY_VIDEO_PART_NAME: &str = "video.part";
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
    pub name: String,
    pub scale_percent: u32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    pub handle: isize,
    pid: u32,
    class: String,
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
pub fn result_label(phase: u8) -> &'static str {
    match phase {
        PHASE_SAVED => "录制已保存",
        PHASE_PARTIAL => "录制中断，已保存部分视频",
        PHASE_ERROR => "录制失败",
        PHASE_DISCARDED => "录制已丢弃",
        PHASE_CANCELLED => "已取消录制",
        _ => "未录制",
    }
}
pub fn error_key(code: u8) -> &'static str {
    match code {
        ERROR_SLOW => "编码速度不足，已提前停止，请降低帧率或缩小录制范围",
        ERROR_CONTROLS => "无法安全显示录制控制条，已取消录制",
        ERROR_INDEX => "视频已保存，项目记录写入失败，请打开保存目录",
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
        ERROR_ENCODER_H264 => "FFmpeg 缺少 H.264（libx264）视频编码支持，请更换完整版 FFmpeg",
        ERROR_ENCODER_AAC => "FFmpeg 缺少 AAC 音频编码支持，请关闭声音录制或更换完整版 FFmpeg",
        _ => "录制失败",
    }
}
/// Pack phase, elapsed seconds and error code into the usize reply used by
/// the existing host command channel.
pub fn pack(status: &Status) -> usize {
    let phase = usize::from(status.phase.clamp(1, PHASE_DISCARDED));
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
    Display { monitor: usize, id: String, rect: [i32; 4] },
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
            Self::Display { .. } => "display",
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
    fn reset(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.accumulated = Duration::ZERO;
        state.active_since = Some(Instant::now());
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
    mic_muted: AtomicBool,
    system_muted: AtomicBool,
    system_after: AtomicI64,
    highlight: AtomicBool,
    clock: Arc<ActiveClock>,
    resume_after: AtomicI64,
    mic_after: AtomicI64,
    stop_writer: Mutex<Option<std::sync::mpsc::Sender<()>>>,
}
fn recorder() -> &'static Recorder {
    static RECORDER: OnceLock<Recorder> = OnceLock::new();
    RECORDER.get_or_init(|| Recorder {
        status: Mutex::new(Status { phase: PHASE_IDLE, ..Default::default() }),
        stop: Arc::new(AtomicBool::new(false)),
        paused: Arc::new(AtomicBool::new(false)),
        discard: Arc::new(AtomicBool::new(false)),
        worker: Mutex::new(None),
        mic_muted: AtomicBool::new(false),
        system_muted: AtomicBool::new(false),
        system_after: AtomicI64::new(0),
        highlight: AtomicBool::new(false),
        clock: Arc::new(ActiveClock::new()),
        resume_after: AtomicI64::new(0),
        mic_after: AtomicI64::new(0),
        stop_writer: Mutex::new(None),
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
        use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
        let (mut dpi, mut dy) = (96, 96);
        unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy) };
        out.push(MonitorInfo {
            id,
            name: String::new(),
            scale_percent: (dpi.clamp(96, 480) * 100 + 48) / 96,
            width: (info.monitorInfo.rcMonitor.right - info.monitorInfo.rcMonitor.left).max(0) as u32,
            height: (info.monitorInfo.rcMonitor.bottom - info.monitorInfo.rcMonitor.top).max(0) as u32,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    1
}
// Map the GDI source (the capture identity) to the monitor's EDID label.
// Remote sessions and drivers without a friendly name keep the numbered label.
fn display_names(monitors: &mut [MonitorInfo]) {
    use windows_sys::Win32::Devices::Display::*;
    let (mut count, mut modes) = (0, 0);
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut count, &mut modes) != 0
            || !(1..=128).contains(&count)
            || !(1..=512).contains(&modes)
        {
            return;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); count as usize];
        let mut buffer = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut count,
            paths.as_mut_ptr(),
            &mut modes,
            buffer.as_mut_ptr(),
            null_mut(),
        ) != 0
        {
            return;
        }
        for path in paths.into_iter().take(count as usize) {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: std::mem::size_of_val(&src) as u32,
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            };
            let mut dst = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            dst.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: std::mem::size_of_val(&dst) as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            };
            if DisplayConfigGetDeviceInfo(&mut src.header) != 0
                || DisplayConfigGetDeviceInfo(&mut dst.header) != 0
            {
                continue;
            }
            let id = String::from_utf16_lossy(&src.viewGdiDeviceName);
            if let Some(m) = monitors
                .iter_mut()
                .find(|m| m.id == id.trim_end_matches('\0'))
            {
                m.name = String::from_utf16_lossy(&dst.monitorFriendlyDeviceName)
                    .trim_end_matches('\0')
                    .trim()
                    .to_owned();
            }
        }
    }
}

/// Enumerate active physical displays, primary first.
pub fn monitors() -> Vec<MonitorInfo> {
    let mut result: Vec<MonitorInfo> = Vec::new();
    unsafe {
        EnumDisplayMonitors(null_mut(), null_mut(), Some(enum_monitor), (&mut result as *mut Vec<MonitorInfo>) as isize);
    }
    display_names(&mut result);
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
            pid,
            class,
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
pub fn windows() -> Result<Vec<WindowInfo>, &'static str> {
    let mut list = WindowList { out: Vec::new(), own_pid: unsafe { GetCurrentProcessId() } };
    let ok = unsafe { EnumWindows(Some(enum_window), (&mut list as *mut WindowList) as isize) };
    if ok == 0 && list.out.len() < 48 { return Err("无法读取窗口列表，请重试"); }
    Ok(list.out)
}

impl WindowInfo {
    pub fn same_target(&self, other: &Self) -> bool {
        self.handle == other.handle && self.pid == other.pid && self.class == other.class
    }
    pub fn available(&self) -> bool {
        window_target(self.handle).is_ok_and(|target| self.pid == target.pid && self.class == target.class)
    }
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
// A custom destination may contain unrelated videos. Only import names
// produced by output_file_path / recovered_file_name, never arbitrary videos.
fn visible_recording_name(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    if !ext.eq_ignore_ascii_case("mp4") && !ext.eq_ignore_ascii_case("webm") { return false; }
    let mut fields = stem.split('-');
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    if fields.next() != Some("录屏")
        || !fields.next().is_some_and(|s| s.len() == 8 && digits(s))
        || !fields.next().is_some_and(|s| s.len() == 6 && digits(s))
    {
        return false;
    }
    let mut suffix = fields.next();
    if suffix.is_some_and(digits) { suffix = fields.next(); }
    match suffix {
        None => true,
        Some("recovered") => fields.next().is_none_or(digits) && fields.next().is_none(),
        _ => false,
    }
}
fn recovered_file_name(stem: &str, suffix: u32, extension: &str) -> String {
    if suffix <= 1 {
        format!("{stem}-recovered.{extension}")
    } else {
        format!("{stem}-recovered-{suffix}.{extension}")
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
// Recovery copies the original video stream. Keep old VP8 sessions in WebM
// even if their metadata was never written or is incomplete.
fn session_video(dir: &Path) -> Option<(PathBuf, &'static str)> {
    for (name, extension) in [(VIDEO_PART_NAME, "mp4"), (LEGACY_VIDEO_PART_NAME, "webm")] {
        let path = dir.join(name);
        if path.metadata().is_ok_and(|m| m.is_file() && m.len() > 0) {
            return Some((path, extension));
        }
    }
    None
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
        if session_video(&path).is_some() {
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
fn unique_recovered_path(dir: &Path, stem: &str, extension: &str) -> PathBuf {
    let mut suffix = 1u32;
    let mut path = dir.join(recovered_file_name(stem, suffix, extension));
    while path.exists() {
        suffix += 1;
        path = dir.join(recovered_file_name(stem, suffix, extension));
    }
    path
}
// Keep in-progress muxes out of history. A different process can create
// the chosen filename while we're recording, so never replace it on publish.
fn publish_media(source: &Path, output: &Path) -> bool {
    let from: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<u16> = output.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        windows_sys::Win32::Storage::FileSystem::MoveFileExW(from.as_ptr(), to.as_ptr(), 0) != 0
    }
}
fn remux_video(ffmpeg: &Path, video: &Path, output: &Path) -> bool {
    let status = Command::new(ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-abort_on",
            "empty_output_stream",
            "-fflags",
            "+genpts",
            "-i",
        ])
        .arg(video)
        .args(["-map", "0:v:0", "-c:v", "copy"])
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    status.is_ok_and(|mut child| wait_encoder(&mut child, Duration::from_secs(120)))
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
    let Some((video, extension)) = session_video(session_dir) else {
        return false;
    };
    let Some(stem) = session_dir.file_name().map(|name| name.to_string_lossy().into_owned()) else {
        return false;
    };
    let destination = unique_recovered_path(output_dir, &stem, extension);
    let output = unique_recovered_path(session_dir, &stem, extension);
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
        if audio::mux(ffmpeg, &video, &tracks, &output) {
            ok = true;
            used_mask = all_mask;
        } else if tracks.len() > 1 {
            for track in &tracks {
                if audio::mux(ffmpeg, &video, std::slice::from_ref(track), &output) {
                    ok = true;
                    used_mask = track.source.bit();
                    break;
                }
            }
        }
    }
    if !ok {
        ok = remux_video(ffmpeg, &video, &output);
        used_mask = 0;
    }
    let published = ok && publish_media(&output, &destination);
    if published && used_mask != 0 {
        projects::retain_tracks(&destination, &tracks, used_mask);
    }
    for copy in &temporary {
        let _ = fs::remove_file(copy);
    }
    if !published {
        let _ = fs::remove_file(&output);
        return false;
    }
    let _ = fs::write(session_dir.join(RECOVERED_MARKER), destination.to_string_lossy().as_bytes());
    record_recovered_project(session_dir, &destination, tracks_from_mask(used_mask), &mode, width, height);
    true
}
// Requests are serialized on the host window thread. Return immediately and
// let the workbench read the result even if it was hidden during recovery.
pub const RECOVERY_BUSY: usize = 1;
pub const RECOVERY_DONE: usize = 2;
const RECOVERY_FAILED: usize = 3;
const RECOVERY_IDLE: usize = 4;
static RECOVERY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(RECOVERY_IDLE);

pub(crate) fn recovery_status() -> usize {
    RECOVERY.load(Ordering::Acquire)
}

pub(crate) fn begin_recovery() -> bool {
    if recovery_status() == RECOVERY_BUSY { return true; }
    if status().active() { return false; }
    RECOVERY.store(RECOVERY_BUSY, Ordering::Release);
    let worker = thread::Builder::new().name("highlighter-recover".into()).spawn(|| {
        let result = match recover() {
            Ok((saved, failed)) => RECOVERY_DONE | (saved.min(255) << 8) | (failed.min(255) << 16),
            Err(_) => RECOVERY_FAILED,
        };
        RECOVERY.store(result, Ordering::Release);
    });
    if worker.is_err() {
        RECOVERY.store(RECOVERY_FAILED, Ordering::Release);
        return false;
    }
    true
}

/// Recover interrupted session material into new MP4 or legacy WebM files without
/// overwriting the source material. Only the host calls this while idle.
fn recover() -> Result<(usize, usize), &'static str> {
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
    let ffmpeg = find_ffmpeg(None).map_err(error_key)?;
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
    let mut path = dir.join(format!("{stem}.mp4"));
    let mut suffix = 1u32;
    while path.exists() {
        path = dir.join(format!("{stem}-{suffix}.mp4"));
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
    let mut h264 = false;
    let mut aac = false;
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let Some(flags) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        if flags.len() != 6 || !flags.chars().all(|c| "VASFXBD.".contains(c)) {
            continue;
        }
        if flags.starts_with('V') && name == "libx264" {
            h264 = true;
        } else if flags.starts_with('A') && name == "aac" {
            aac = true;
        }
    }
    (h264, aac)
}
/// Read only one bounded stream while the worker enforces a process deadline.
/// FFmpeg's metadata-only invocation exits nonzero but still returns useful stderr.
fn media_output(command: &mut Command, stderr: bool, seconds: u64, limit: u64) -> Option<Vec<u8>> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(if stderr {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stderr(if stderr {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let stream: Option<Box<dyn Read + Send>> = if stderr {
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>)
    } else {
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>)
    };
    let reader = thread::Builder::new()
        .name("highlighter-media-read".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            stream?.take(limit + 1).read_to_end(&mut bytes).ok()?;
            (bytes.len() as u64 <= limit).then_some(bytes)
        });
    let Ok(reader) = reader else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let success = wait_encoder(&mut child, Duration::from_secs(seconds));
    let bytes = reader.join().ok()??;
    if !success && !stderr {
        return None;
    }
    Some(bytes)
}

fn ffmpeg_capabilities(path: &Path, option: &str) -> Option<Vec<u8>> {
    media_output(
        Command::new(path).args(["-hide_banner", option]),
        false,
        4,
        512 * 1024,
    )
}

fn probe_ffmpeg(path: &Path) -> Option<(bool, bool)> {
    let bytes = ffmpeg_capabilities(path, "-encoders")?;
    Some(parse_ffmpeg_encoders(&String::from_utf8_lossy(&bytes)))
}
/// Prefer an encoder beside the executable (or in its tools folder), then
/// fall back to PATH. Only new recordings require the MP4 encoders. Playback,
/// stream-copy recovery and independently checked exports can use other builds.
fn find_ffmpeg(settings: Option<&RecordingSettings>) -> Result<PathBuf, u8> {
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
    let mut error = ERROR_NO_ENCODER;
    for candidate in candidates {
        let Some((h264, aac)) = probe_ffmpeg(&candidate) else {
            continue;
        };
        if let Some(settings) = settings {
            if !h264 {
                if error == ERROR_NO_ENCODER {
                    error = ERROR_ENCODER_H264;
                }
                continue;
            }
            if (settings.audio_system || settings.audio_microphone) && !aac {
                error = ERROR_ENCODER_AAC;
                continue;
            }
        }
        return Ok(candidate);
    }
    Err(error)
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
    if recovery_status() == RECOVERY_BUSY { return Err("正在恢复录制，请稍候"); }
    {
        let status = rec.status.lock().map_err(|_| "录制状态不可用")?;
        if status.active() {
            return Err("已有录制正在进行");
        }
    }
    controls::close();
    if let Ok(mut worker) = rec.worker.lock() && let Some(previous) = worker.take() {
        let _ = previous.join();
    }
    Ok(())
}

fn reset_for_start(rec: &'static Recorder) {
    rec.stop.store(false, Ordering::Release);
    rec.paused.store(false, Ordering::Release);
    rec.discard.store(false, Ordering::Release);
    rec.mic_muted.store(false, Ordering::Release);
    rec.system_muted.store(false, Ordering::Release);
    rec.system_after.store(0, Ordering::Release);
    rec.resume_after.store(0, Ordering::Release);
    rec.mic_after.store(0, Ordering::Release);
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
    let mode = target.mode();
    rec.highlight.store(settings.cursor_highlight, Ordering::Release);
    if !controls::open(&target, &settings) {
        set_error(ERROR_CONTROLS);
        crate::tools::surface_notice(error_key(ERROR_CONTROLS));
        return Err(error_key(ERROR_CONTROLS));
    }
    let handle = thread::Builder::new()
        .name("highlighter-recording".into())
        .spawn(move || {
            let result = run_recording(&target, settings, output.clone(), ffmpeg);
            // Never hold the live controls' status mutex across disk or project-lock waits.
            let mut final_status = status();
            final_status.countdown_secs = 0;
            match result {
                Ok(RecordOutcome::Saved(elapsed, audio, width, height))
                | Ok(RecordOutcome::SavedWithError(elapsed, _, audio, width, height)) => {
                    let error = match result {
                        Ok(RecordOutcome::SavedWithError(_, code, ..)) => code,
                        _ => 0,
                    };
                    let indexed = projects::record_completed_project(
                        &output, elapsed, audio, error != 0, mode, width, height,
                    ).is_ok();
                    let linked = recording::set_last_output(&output);
                    final_status.phase = if error == 0 { PHASE_SAVED } else { PHASE_PARTIAL };
                    final_status.elapsed_secs = elapsed.as_secs().min(u64::from(u32::MAX)) as u32;
                    final_status.error_code = if indexed && linked { error } else { ERROR_INDEX };
                    apply_audio(&mut final_status, audio);
                }
                Ok(RecordOutcome::Cancelled) => {
                    let phase = if rec.discard.load(Ordering::Acquire) {
                        PHASE_DISCARDED
                    } else {
                        PHASE_CANCELLED
                    };
                    final_status = Status { phase, ..Default::default() };
                }
                Err(code) => {
                    final_status.phase = PHASE_ERROR;
                    final_status.error_code = code;
                    apply_audio(&mut final_status, AudioOutcome::default());
                }
            }
            if let Ok(mut current) = rec.status.lock() {
                *current = final_status;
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
    };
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
    let Some(rect) = monitor_area(monitor) else {
        set_error(ERROR_NO_MONITOR);
        return Err(error_key(ERROR_NO_MONITOR));
    };
    let id = settings.last_display_id.clone();
    let target = RunTarget::Display { monitor: monitor as usize, id, rect };
    spawn_worker(rec, target, settings, None, output)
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
    spawn_worker(rec, RunTarget::Window { target }, settings, None, output)
}

/// Check the one-shot selection, settings, output directory and encoder
/// before the screenshot window is hidden. No recorder state is changed.
pub(crate) fn prepare_region(
    target: RegionTarget,
    host: usize,
    token: usize,
) -> Result<RegionStart, &'static str> {
    if recovery_status() == RECOVERY_BUSY { return Err("正在恢复录制，请稍候"); }
    if status().active() {
        return Err("已有录制正在进行");
    }
    let plan = plan_region(&target)?;
    let settings = RecordingSettings::load();
    let dir = output_dir(&settings);
    if fs::create_dir_all(&dir).is_err() {
        return Err("无法创建录制保存目录");
    }
    let ffmpeg = find_ffmpeg(Some(&settings)).map_err(error_key)?;
    let output = output_file_path(&dir);
    Ok(RegionStart { target, plan, settings, ffmpeg, output, host, token })
}

/// Start a prepared region recording. The worker revalidates the display after
/// the countdown and before creating the WGC item.
pub(crate) fn start_region(prepared: RegionStart) -> Result<(), &'static str> {
    let rec = recorder();
    let RegionStart { target, plan, settings, ffmpeg, output, host, token } = prepared;
    begin_recording(rec)?;
    match plan_region(&target) {
        Ok(current) if current == plan => {}
        _ => return Err(REGION_EXPIRED),
    }
    reset_for_start(rec);
    spawn_worker(
        rec,
        RunTarget::Region { target, plan, host, token },
        settings,
        Some(ffmpeg),
        output,
    )
}
// WGC SystemRelativeTime and WASAPI packet QPC timestamps both use 100 ns.
fn timestamp() -> i64 {
    use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    let (mut ticks, mut rate) = (0, 0);
    unsafe {
        QueryPerformanceFrequency(&mut rate);
        QueryPerformanceCounter(&mut ticks);
    }
    (i128::from(ticks) * 10_000_000 / i128::from(rate.max(1))) as i64
}

fn request_stop(discard: bool) {
    let rec = recorder();
    let Ok(mut status) = rec.status.lock() else { return };
    if !matches!(status.phase, PHASE_STARTING | PHASE_RECORDING | PHASE_PAUSED) { return; }
    rec.discard.store(discard, Ordering::Release);
    status.phase = PHASE_STOPPING;
    rec.clock.pause();
    rec.stop.store(true, Ordering::Release);
    if let Ok(watch) = rec.stop_writer.lock() && let Some(tx) = watch.as_ref() {
        let _ = tx.send(());
    }
}

pub fn stop() { request_stop(false); }
pub fn discard() { request_stop(true); }
pub fn pause() {
    let rec = recorder();
    if let Ok(mut status) = rec.status.lock() {
        if status.phase == PHASE_RECORDING {
            rec.paused.store(true, Ordering::Release);
            rec.clock.pause();
            status.phase = PHASE_PAUSED;
        }
    }
}
pub fn resume() {
    let rec = recorder();
    if let Ok(mut status) = rec.status.lock() {
        if status.phase == PHASE_PAUSED && status.error_code != ERROR_WINDOW_MINIMIZED {
            rec.resume_after.store(timestamp(), Ordering::Release);
            rec.clock.resume();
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
            if let Err(message) = start() && status().error_code != ERROR_CONTROLS {
                crate::tools::surface_notice(message);
            }
        }
    }
}
pub fn show_bar() -> bool {
    status().active() && controls::reveal()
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
    ffmpeg: Option<PathBuf>,
) -> Result<RecordOutcome, u8> {
    let rec = recorder();
    let stop = rec.stop.clone();
    let ffmpeg = match ffmpeg {
        Some(path) => path,
        None => find_ffmpeg(Some(&settings))?,
    };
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
        RunTarget::Display { monitor, id, rect } => {
            let handle = *monitor as HMONITOR;
            if (!id.is_empty() && monitor_handle(id) != Some(handle)) || monitor_area(handle) != Some(*rect) {
                return Err(ERROR_NO_MONITOR);
            }
            (handle, None)
        }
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
                    Ok((bytes, width, height, stamp)) => {
                        if rec.paused.load(Ordering::Acquire)
                            || stamp < rec.resume_after.load(Ordering::Acquire)
                        {
                            continue;
                        }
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
        "ultra" => "18",
        "high" => "23",
        _ => "28",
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
    // Keep completed fragments recoverable even if the encoder never gets
    // EOF. Finalization copies H.264 packets into a regular MP4 without loss.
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
        "libx264".to_owned(),
        "-preset".to_owned(),
        "ultrafast".to_owned(),
        "-tune".to_owned(),
        "zerolatency".to_owned(),
        "-crf".to_owned(),
        crf.to_owned(),
        "-g".to_owned(),
        fps.saturating_mul(2).to_string(),
        "-pix_fmt".to_owned(),
        "yuv420p".to_owned(),
        "-movflags".to_owned(),
        "+frag_keyframe+empty_moov+default_base_moof".to_owned(),
        "-flush_packets".to_owned(),
        "1".to_owned(),
        "-f".to_owned(),
        "mp4".to_owned(),
    ];
    let mut command = Command::new(&ffmpeg);
    command
        .args(&args)
        .arg(&video_path)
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
    // A full stdin pipe can block write_all before wait_encoder is reached.
    // Sleep until an explicit stop, then bound that write. Dropping the sender
    // disarms the guard immediately during a normal shutdown.
    let child = Arc::new(Mutex::new(child));
    let watched = child.clone();
    let (signal, receiver) = std::sync::mpsc::channel();
    let watchdog = thread::Builder::new()
        .name("highlighter-record-stop".into())
        .spawn(move || {
            if receiver.recv().is_ok()
                && matches!(
                    receiver.recv_timeout(ENCODER_WAIT),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                )
                && let Ok(mut encoder) = watched.lock()
            {
                let _ = encoder.kill();
            }
        });
    let clock = rec.clock.clone();
    *rec.stop_writer.lock().unwrap_or_else(|e| e.into_inner()) = Some(signal);
    if let Ok(mut status) = rec.status.lock()
        && status.phase == PHASE_STARTING
    {
        if watchdog.is_err() {
            stop.store(true, Ordering::Release);
        } else {
            clock.reset();
            status.phase = PHASE_RECORDING;
            status.elapsed_secs = 0;
            status.error_code = 0;
        }
    }
    let paused = rec.paused.clone();
    let mut audio_handles: Vec<(
        audio::Source,
        u32,
        PathBuf,
        thread::JoinHandle<Result<(), String>>,
    )> = Vec::new();
    let mut failed_capture: u8 = 0;
    for (source, gain, device_id) in audio_requests {
        if stop.load(Ordering::Acquire) { break; }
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
    let mut highlighted = Vec::new();
    let mut last_report = Instant::now();
    let mut failure = watchdog.is_err().then_some(ERROR_ENCODER);
    let mut interrupt = None;
    let mut frames_written = 0u64;
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        if let Some(target) = &window_target {
            match window_problem(target, window_baseline) {
                Some(ERROR_WINDOW_MINIMIZED) => {
                    pause();
                    if let Ok(mut status) = rec.status.lock() && status.phase == PHASE_PAUSED {
                        status.error_code = ERROR_WINDOW_MINIMIZED;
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
            if last_report.elapsed() >= Duration::from_millis(200) {
                last_report = Instant::now();
                let secs = clock.elapsed().as_secs().min(u64::from(u32::MAX)) as u32;
                if let Ok(mut status) = rec.status.lock() {
                    if status.phase == PHASE_PAUSED {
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
        // Rawvideo has no per-frame timestamps. Keep its frame count aligned
        // with active audio time, including after short encoder stalls.
        let due = Duration::from_secs_f64(frames_written as f64 / f64::from(fps));
        let now = clock.elapsed();
        if due > now {
            thread::sleep((due - now).min(Duration::from_millis(10)));
            continue;
        }
        if now - due > Duration::from_secs(2) {
            interrupt = Some(ERROR_SLOW);
            stop.store(true, Ordering::Release);
            break;
        }
        let (lock, _) = &*slot;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(code) = guard.error {
            match window_target.as_ref().and_then(|target| {
                window_problem(target, window_baseline)
            }) {
                Some(ERROR_WINDOW_MINIMIZED) => {
                    pause();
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
            if paused.load(Ordering::Acquire) || stop.load(Ordering::Acquire) { continue; }
            let frame = if recorder().highlight.load(Ordering::Acquire)
                && let Some((x, y)) = cursor_space.position(width, height)
            {
                highlighted.clone_from(&guard.frame);
                draw_cursor_highlight(&mut highlighted, width, height, x, y);
                &highlighted
            } else {
                &guard.frame
            };
            if stdin.write_all(frame).is_err() {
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
    }
    let user_stop = rec
        .status
        .lock()
        .map(|status| status.phase == PHASE_STOPPING)
        .unwrap_or(false);
    let elapsed = clock.finish().min(Duration::from_secs_f64(frames_written as f64 / f64::from(fps)));
    if let Ok(mut status) = rec.status.lock() {
        status.elapsed_secs = elapsed.as_secs().min(u64::from(u32::MAX)) as u32;
        if status.phase != PHASE_ERROR {
            status.phase = PHASE_STOPPING;
        }
    }

    stop.store(true, Ordering::Release);
    drop(stdin);
    rec.stop_writer.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Ok(watchdog) = watchdog { let _ = watchdog.join(); }
    let encoded = wait_encoder(&mut child.lock().unwrap_or_else(|e| e.into_inner()), ENCODER_WAIT);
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
        return Err(code);
    }
    if frames_written == 0 {
        discard_session(&session_dir);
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
        return Err(if disk_failure { ERROR_DISK } else { ERROR_ENCODER });
    }
    if !video_path.is_file() || fs::metadata(&video_path).map_or(true, |m| m.len() == 0) {
        discard_session(&session_dir);
        return Err(if disk_failure { ERROR_DISK } else { ERROR_ENCODER });
    }
    let muxed = session_dir.join("completed.mp4");
    let mut audio_report = AudioOutcome::reported(0, 0);
    let mut finalized_with_audio = false;
    if audio_enabled {
        let available: u8 = ready_tracks
            .iter()
            .fold(0, |mask, track| mask | track.source.bit());
        audio_report = AudioOutcome::reported(0, capture_warning(failed_capture, available));
        if !ready_tracks.is_empty() {
            if audio::mux(&ffmpeg, &video_path, &ready_tracks, &muxed) {
                audio_report.tracks = available;
                finalized_with_audio = true;
            } else if ready_tracks.len() > 1 {
                for track in &ready_tracks {
                    if audio::mux(&ffmpeg, &video_path, std::slice::from_ref(track), &muxed) {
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
    let ready = if finalized_with_audio || remux_video(&ffmpeg, &video_path, &muxed) {
        &muxed
    } else {
        // Even with no space for a second copy, the finished fragmented
        // video is already a valid silent MP4.
        &video_path
    };
    if !publish_media(ready, &output) {
        if let Some(session) = preserve_session(&session_dir) {
            record_interrupted_project(&session, elapsed, tracks_from_mask(audio_report.tracks), target.mode(), width_u32, height_u32);
        }
        return Err(ERROR_DISK);
    }
    if finalized_with_audio {
        projects::retain_tracks(&output, &ready_tracks, audio_report.tracks);
    }
    discard_session(&session_dir);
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
        assert!(visible_recording_name("录屏-20261218-120000.mp4"));
        assert!(!visible_recording_name("录屏-20261218-120000-export.mp4"));
        assert!(!visible_recording_name("录屏-20261218-120000.part.mp4"));
        assert_eq!(
            recovered_file_name("录屏-20261218-120000", 1, "mp4"),
            "录屏-20261218-120000-recovered.mp4"
        );
        assert_eq!(
            recovered_file_name("录屏-20261218-120000", 2, "webm"),
            "录屏-20261218-120000-recovered-2.webm"
        );
        assert_eq!(
            error_key(ERROR_DISK),
            "无法写入录制文件（磁盘空间不足或路径不可写）"
        );
        assert!(ffmpeg_disk_failure("av_interleaved_write_frame(): No space left on device"));
        assert!(ffmpeg_disk_failure("Error writing trailer: Disk full"));
        assert!(!ffmpeg_disk_failure("Conversion failed!"));
        assert_eq!(parse_ffmpeg_encoders("Encoders:\n V....D libx264 H.264\n A....D aac AAC\n"), (true, true));
        assert_eq!(parse_ffmpeg_encoders(" V....D libx264rgb H.264"), (false, false));
        assert_eq!(parse_ffmpeg_encoders(" A....D aac AAC"), (false, true));
        assert_eq!(parse_ffmpeg_encoders(""), (false, false));
        assert_eq!(error_key(ERROR_ENCODER_H264), "FFmpeg 缺少 H.264（libx264）视频编码支持，请更换完整版 FFmpeg");
        assert_eq!(error_key(ERROR_ENCODER_AAC), "FFmpeg 缺少 AAC 音频编码支持，请关闭声音录制或更换完整版 FFmpeg");
    }
}
