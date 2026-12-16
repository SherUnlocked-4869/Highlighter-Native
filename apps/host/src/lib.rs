mod surface;
use platform_win::*;
use std::{
    cell::RefCell,
    io::Write,
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    ptr::null_mut,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{LibraryLoader::*, Threading::*},
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const TRAY: u32 = WM_APP + 1;
const KEY: i32 = 1;
#[derive(Default)]
struct Host {
    icon: NOTIFYICONDATAW,
    restored: u32,
    hotkey: Option<bool>,
    child: Option<Child>,
    embedded: Option<async_channel::Sender<()>>,
    warm_signal: Option<async_channel::Sender<()>>,
    warm: bool,
    bench: bool,
}
thread_local! {static STATE:RefCell<Host>=RefCell::new(Host::default());}

fn open_ui() {
    if secondary().is_none() {
        return;
    }
    STATE.with_borrow_mut(|s| {
        if s.bench {
            return;
        }
        if s.child
            .as_mut()
            .is_some_and(|p| !matches!(p.try_wait(), Ok(Some(_))))
        {
            if let Some(tx) = &s.warm_signal {
                let _ = tx.try_send(());
            }
            return;
        }
        if let Some(tx) = &s.embedded {
            let _ = tx.try_send(());
            return;
        }
        if let Ok(path) = std::env::current_exe() {
            let mut cmd = Command::new(path.with_file_name("highlighter-native.exe"));
            cmd.arg("--secondary").creation_flags(CREATE_NO_WINDOW);
            s.warm_signal = None;
            if s.warm {
                cmd.arg("--warm-ui").stdin(Stdio::piped());
            }
            s.child = cmd.spawn().ok();
            if let Some(mut pipe) = s.child.as_mut().and_then(|p| p.stdin.take()) {
                // Private, inherited, one-way wakeup only. EOF ends the UI along with its owner.
                let (tx, rx) = async_channel::bounded(1);
                s.warm_signal = Some(tx);
                std::thread::spawn(move || {
                    while rx.recv_blocking().is_ok() {
                        if pipe.write_all(b"A1").is_err() {
                            break;
                        }
                    }
                });
            }
        }
    })
}

fn menu(hwnd: HWND, show: bool) -> isize {
    let status = STATE.with_borrow(|s| s.hotkey);
    let label = match status {
        None => w!("未注册全局快捷键"),
        Some(true) => w!("快捷键已就绪"),
        Some(false) => w!("快捷键冲突，注册失败"),
    };
    unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return 0;
        }
        let valid = AppendMenuW(m, MF_STRING, 1, w!("在副屏打开 Highlighter")) != 0
            && AppendMenuW(m, MF_STRING, 4, w!("副屏截图与贴图")) != 0
            && AppendMenuW(m, MF_GRAYED, 2, label) != 0
            && AppendMenuW(m, MF_STRING, 3, w!("退出")) != 0;
        let mut action = 0;
        if valid
            && show
            && let Some(screen) = secondary()
        {
            let mut point = POINT::default();
            GetCursorPos(&mut point);
            if point.x < screen.left
                || point.x >= screen.right
                || point.y < screen.top
                || point.y >= screen.bottom
            {
                point.x = (screen.left + screen.right) / 2;
                point.y = (screen.top + screen.bottom) / 2;
            }
            SetForegroundWindow(hwnd);
            action = TrackPopupMenu(
                m,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                hwnd,
                std::ptr::null(),
            );
            PostMessageW(hwnd, WM_NULL, 0, 0);
        }
        DestroyMenu(m);
        match action {
            1 => open_ui(),
            4 => surface::open(hwnd, false),
            3 => {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            _ => {}
        }
        if !valid {
            0
        } else {
            match status {
                None => 1,
                Some(true) => 2,
                Some(false) => 3,
            }
        }
    }
}

unsafe extern "system" fn callback(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        match msg {
            PROBE => return menu(hwnd, false),
            UI_PID => {
                return STATE.with_borrow(|s| {
                    s.child
                        .as_ref()
                        .map(Child::id)
                        .unwrap_or_else(std::process::id) as _
                });
            }
            TRAY if lp as u32 == WM_RBUTTONUP => return menu(hwnd, true),
            TRAY if lp as u32 == WM_LBUTTONDBLCLK => open_ui(),
            REOPEN => open_ui(),
            WM_HOTKEY if !STATE.with_borrow(|s| s.bench) => surface::open(hwnd, false),
            WM_CLOSE | WM_DESTROY => PostQuitMessage(0),
            _ if msg >= 0xc000 && STATE.with_borrow(|s| msg == s.restored) => {
                let icon = STATE.with_borrow(|s| s.icon);
                Shell_NotifyIconW(NIM_ADD, &icon);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}

fn close_child(mut child: Child) {
    unsafe extern "system" fn close(hwnd: HWND, id: isize) -> i32 {
        unsafe {
            let mut pid = 0;
            if GetWindowThreadProcessId(hwnd, &mut pid) != 0
                && pid == id as u32
                && IsWindowVisible(hwnd) != 0
            {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        1
    }
    for i in 0..40 {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        if i % 5 == 0 {
            unsafe {
                EnumWindows(Some(close), child.id() as _);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // Only the owned disposable lab window has no persistent edits.
    let _ = child.kill();
    let _ = child.wait();
}
pub fn run(embedded: Option<async_channel::Sender<()>>) {
    if initialize().is_err() {
        std::process::exit(1)
    }
    let flag = |name: &str| std::env::args_os().any(|a| a == name);
    let lifecycle = flag("--lifecycle");
    let soak = flag("--soak") && flag("--bench");
    let bench = flag("--bench") || lifecycle;
    if flag("--surface-smoke") || flag("--surface-stress") {
        println!("iteration,capture_to_update_us,pin_to_update_us,gdi_objects,user_objects");
        for index in 0..if flag("--surface-stress") { 100 } else { 1 } {
            surface::smoke(index);
        }
        return;
    }
    if flag("--pin-lab") {
        surface::pin_lab();
        return;
    }
    if flag("--surface-recovery") {
        surface::recovery();
        return;
    }
    let layout = flag("--layout-probe");
    let class = if layout {
        LAYOUT_HOST
    } else if bench {
        TEST_HOST
    } else {
        HOST
    };
    let name = if layout {
        w!("Local\\Highlighter.Native.A.Layout")
    } else if soak {
        w!("Local\\Highlighter.Native.A.Soak")
    } else if lifecycle {
        w!("Local\\Highlighter.Native.A.Lifecycle")
    } else if bench {
        w!("Local\\Highlighter.Native.A.Bench")
    } else {
        w!("Local\\Highlighter.Native.A.Host")
    };
    unsafe {
        let lock = CreateMutexW(null_mut(), 0, name);
        if lock.is_null() {
            std::process::exit(2)
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let first = FindWindowW(class, null_mut());
            if !bench && !layout && !first.is_null() {
                PostMessageW(first, REOPEN, 0, 0);
            }
            CloseHandle(lock);
            return;
        }
        let instance = GetModuleHandleW(null_mut());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(callback),
            lpszClassName: class,
            hInstance: instance,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            std::process::exit(3)
        }
        let hwnd = CreateWindowExW(
            0,
            class,
            class,
            WS_OVERLAPPED,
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
            std::process::exit(4)
        }
        let key = if flag("--test-hotkey") {
            Some((MOD_CONTROL | MOD_SHIFT, VK_F11))
        } else if flag("--f1") && !bench {
            Some((0, VK_F1))
        } else {
            None
        };
        let hotkey =
            key.map(|(mods, key)| RegisterHotKey(hwnd, KEY, mods | MOD_NOREPEAT, key.into()) != 0);
        let mut icon = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: LoadIconW(null_mut(), IDI_APPLICATION),
            ..Default::default()
        };
        let tip = wide(if hotkey == Some(false) {
            "Highlighter Native · 快捷键注册失败"
        } else if soak {
            "Highlighter Native · 托盘长测"
        } else {
            "Highlighter Native · A"
        });
        icon.szTip[..tip.len()].copy_from_slice(&tip);
        let restored = RegisterWindowMessageW(w!("TaskbarCreated"));
        STATE.set(Host {
            icon,
            restored,
            hotkey,
            child: None,
            embedded,
            warm: flag("--warm"),
            warm_signal: None,
            bench,
        });
        if Shell_NotifyIconW(NIM_ADD, &icon) == 0 {
            std::process::exit(5)
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if hotkey == Some(true) {
            UnregisterHotKey(hwnd, KEY);
        }
        Shell_NotifyIconW(NIM_DELETE, &icon);
        DestroyWindow(hwnd);
        let mut state = STATE.take();
        state.warm_signal.take();
        if let Some(child) = state.child.take() {
            close_child(child);
        }
        CloseHandle(lock);
    }
}
