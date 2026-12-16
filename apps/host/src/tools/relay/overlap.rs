//! One combined, non-activating secondary-display scenario. Drive the real
//! host message queue without a tray icon, capture request or global binding.
use super::*;
use std::io::{BufRead, BufReader};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2,
};

type Check<T> = Result<T, &'static str>;
const READY: *const u16 = w!("Highlighter · 共存输入就绪");
const PREVIEW: *const u16 = w!("Highlighter · 共存图片就绪");

struct Owner(HWND);

impl Owner {
    fn create() -> Check<Self> {
        unsafe extern "system" fn dispatch(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
            unsafe {
                match msg {
                    WM_HOTKEY if wp == surface::PIN_RECOVER => crate::callback(hwnd, msg, wp, lp),
                    RECEIPT | WM_TIMER => crate::callback(hwnd, msg, wp, lp),
                    _ => DefWindowProcW(hwnd, msg, wp, lp),
                }
            }
        }
        let hwnd = unsafe {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(dispatch),
                hInstance: GetModuleHandleW(null_mut()),
                lpszClassName: w!("Highlighter.Native.Test.Overlap"),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Err("register owner");
            }
            CreateWindowExW(
                WS_EX_NOACTIVATE,
                wc.lpszClassName,
                w!(""),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                wc.hInstance,
                null_mut(),
            )
        };
        if hwnd.is_null() {
            return Err("create owner");
        }
        STATE.with_borrow_mut(|state| {
            state.icon.hWnd = hwnd;
            state.tools = Some(Tools::default());
        });
        Ok(Self(hwnd))
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        let mut state = STATE.take();
        if let Some(mut tools) = state.tools.take() {
            tools.stop(self.0);
            // On error, dropping the child closes its private job.
            drop(tools);
        }
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

fn wait<T>(
    until: Instant,
    what: &'static str,
    mut ready: impl FnMut() -> Check<Option<T>>,
) -> Check<T> {
    while Instant::now() < until {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT || Instant::now() >= until {
                    return Err(what);
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some(result) = ready()? {
                return Ok(result);
            }
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 5, QS_ALLINPUT);
        }
    }
    Err(what)
}

fn owned(hwnd: HWND, pid: u32) -> bool {
    let mut actual = 0;
    unsafe { !hwnd.is_null() && GetWindowThreadProcessId(hwnd, &mut actual) != 0 && actual == pid }
}

fn passive(hwnd: HWND, pid: u32) -> Check<()> {
    let screen = secondary().ok_or("secondary disconnected")?;
    let mut rect = RECT::default();
    unsafe {
        if !owned(hwnd, pid)
            || IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
            || GetForegroundWindow() == hwnd
            || GetWindowRect(hwnd, &mut rect) == 0
            || !(screen.left..screen.right).contains(&((rect.left + rect.right) / 2))
            || !(screen.top..screen.bottom).contains(&((rect.top + rect.bottom) / 2))
        {
            return Err("unexpected surface visibility, placement or activation");
        }
    }
    Ok(())
}

fn panel_window(pid: u32, title: *const u16) -> Check<Option<HWND>> {
    if STATE.with_borrow(|s| {
        s.tools
            .as_ref()
            .and_then(|t| t.clipboard.as_ref())
            .is_none_or(UiChild::exited)
    }) {
        return Err("panel exited before ready");
    }
    let mut hwnd = null_mut();
    loop {
        hwnd = unsafe { FindWindowExW(null_mut(), hwnd, null_mut(), title) };
        if hwnd.is_null() {
            return Ok(None);
        }
        if owned(hwnd, pid) {
            passive(hwnd, pid)?;
            return Ok(Some(hwnd));
        }
    }
}

fn start_panel() -> Check<u32> {
    let flags = [
        "--secondary",
        "--clipboard",
        "--session-pipe",
        "--session-passive",
        "--overlap-panel",
    ];
    let mut child = child_path("highlighter-native.exe")
        .and_then(|exe| UiChild::spawn(&exe, &flags, true))
        .map_err(|_| "launch panel")?;
    let pid = child.id();
    let handles = Handles::take(&mut child).map_err(|_| "panel pipes")?;
    STATE.with_borrow_mut(|state| {
        let tools = state.tools.as_mut().unwrap();
        tools.clipboard = Some(child);
        tools.relay.panel = Some(Link::Fresh(handles));
    });
    Ok(pid)
}

fn start_bar() -> Check<(UiChild, HWND)> {
    let flags = ["--secondary", "--overlap-bar"];
    let mut child = child_path("selection-toolbar.exe")
        .and_then(|exe| UiChild::spawn(&exe, &flags, true))
        .map_err(|_| "launch bar")?;
    let mut response = String::new();
    let stdout = child.stdout.take().ok_or("bar stdout")?;
    BufReader::new(stdout.take(128))
        .read_line(&mut response)
        .map_err(|_| "bar ready")?;
    let fields = response.split_ascii_whitespace().collect::<Vec<_>>();
    let ["bar-ready", handle, draw, present] = fields.as_slice() else {
        return Err("bar acknowledgment");
    };
    let hwnd = handle.parse::<usize>().map_err(|_| "bar window")? as HWND;
    let draw = draw.parse::<u64>().map_err(|_| "bar draw time")?;
    let present = present.parse::<u64>().map_err(|_| "bar flush time")?;
    if child.exited() || draw > present {
        return Err("bar ready state");
    }
    passive(hwnd, child.id())?;
    println!("bar_draw_us={draw} bar_dwm_flush_us={present}");
    Ok((child, hwnd))
}

// Snapshot only the exact three owned processes. No desktop enumeration or
// inference of steady-state costs from a single observation.
fn counters(name: &str, process: HANDLE) -> Check<()> {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX2::default();
    let mut handles = 0;
    unsafe {
        if K32GetProcessMemoryInfo(
            process,
            (&raw mut memory).cast(),
            size_of_val(&memory) as u32,
        ) == 0
            || GetProcessHandleCount(process, &mut handles) == 0
            || WaitForSingleObject(process, 0) != WAIT_TIMEOUT
        {
            return Err("live process counters");
        }
        println!(
            "role={name} private_bytes={} private_ws={} handles={handles} gdi={} user={}",
            memory.PrivateUsage,
            memory.PrivateWorkingSetSize,
            GetGuiResources(process, GR_GDIOBJECTS),
            GetGuiResources(process, GR_USEROBJECTS)
        );
    }
    Ok(())
}

fn close(child: &UiChild, window: HWND) -> Check<()> {
    if child.exited()
        || !owned(window, child.id())
        || unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } == 0
        || !child.wait_ms(2500)
    {
        return Err("child shutdown");
    }
    Ok(())
}

pub fn overlap_probe() -> Check<()> {
    secondary().ok_or("no secondary")?;
    let host = Owner::create()?;
    let mut pins = surface::overlap::Pins::new(host.0)?;
    let (bar, bar_hwnd) = start_bar()?;
    let start = Instant::now();
    let deadline = start + Duration::from_secs(8);
    let pid = start_panel()?;
    let panel = wait(deadline, "input readiness", || panel_window(pid, READY))?;
    println!(
        "panel_spawn_to_query_observed_us={}",
        start.elapsed().as_micros()
    );
    let transfer = Instant::now();
    pins.submit()?;
    wait(deadline, "image receipt", || {
        if bar.exited() {
            return Err("bar exited during transfer");
        }
        let preview = panel_window(pid, PREVIEW)?;
        Ok((pins.acknowledged() && preview == Some(panel)).then_some(()))
    })?;
    println!(
        "pin_to_preview_and_receipt_us={}",
        transfer.elapsed().as_micros()
    );
    passive(bar_hwnd, bar.id())?;
    counters("host", unsafe { GetCurrentProcess() })?;
    counters("bar", bar.counters_handle())?;
    let panel_child = STATE
        .with_borrow_mut(|state| state.tools.as_mut()?.clipboard.take())
        .ok_or("panel owner")?;
    counters("panel", panel_child.counters_handle())?;
    pins.verify_and_release()?;
    passive(bar_hwnd, bar.id())?;
    passive(panel, pid)?;
    close(&bar, bar_hwnd)?;
    close(&panel_child, panel)?;
    drop(pins);
    if surface::recovery_active(host.0) {
        return Err("pin recovery still active");
    }
    println!("overlap=ok panel_closed=true bar_closed=true recovery_released=true");
    Ok(())
}
