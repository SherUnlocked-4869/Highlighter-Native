pub mod ai;
pub mod build_id;
mod chrome;
pub mod comparison;
pub mod home;
pub mod image_pin;
pub mod local_ocr;
pub mod local_search;
#[cfg(feature = "session-probe")]
mod isolated_edit;
mod preferences;
pub mod proxy;
pub mod recording;
mod setup_exit;
pub mod settings;
mod sha256;
mod file_identity;
mod fingerprint;
mod surface;
pub mod table;
pub mod todo;
pub mod update;
pub use surface::{
    gallery,
    qr::{QrCode, QrScan, decode_qr},
    split::write_block,
};

mod tools;
mod tray;
#[cfg(feature = "session-probe")]
pub use isolated_edit::IsolatedEdit;
#[cfg(feature = "session-probe")]
pub use tools::{overlap_probe, session_probe};
mod ui_process;
pub mod usage;
use platform_win::*;
use std::{
    cell::RefCell,
    io::{Read, Write},
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use ui_process::UiChild;
use todo::runtime::reminders;
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{LibraryLoader::*, Threading::*},
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const TRAY: u32 = WM_APP + 1;
const SHOW_TOOLS: u32 = WM_APP + 2;
const UI_IDLE: u32 = WM_APP + 20;
const UI_EXPLAIN: u32 = WM_APP + 55;
const UI_MAINTENANCE: u32 = WM_APP + 56;
const UI_UPDATE: u32 = WM_APP + 138;
// Only an event on a live home child's inherited pipe can authorize this
// read. The posted message has no payload and consumes the event only once.
static EXPLANATION: std::sync::Mutex<Option<(u32, u32, Instant)>> = std::sync::Mutex::new(None);
const REAP_TIMER: usize = 20;
const KEY: i32 = 1;
const RECOVER_PINS: usize = 9;
const RESTORE_ANSWER: usize = 101;
const STOP_PROXY: usize = 102;
const RECORDING_STOP_MENU: usize = 201;
const RECORDING_PAUSE_MENU: usize = 203;
const RECORDING_SHOW_BAR_MENU: usize = 204;
const TODO_QUICK_MENU: usize = 205;

// Host thread is the single arbiter for wake and expiry. Idle reports travel on
// the inherited pipe only. A posted message merely asks us to inspect it.
struct Warm {
    wakes: async_channel::Sender<()>,
    requested: u64,
    idle: Arc<AtomicU64>,
    deadline: Option<Instant>,
}
impl Warm {
    fn connect(hwnd: HWND, child: &mut UiChild, home_ui: bool) -> Option<Self> {
        let pipe = Arc::new(std::sync::Mutex::new(child.stdin.take()?));
        let replies = Arc::downgrade(&pipe);
        let mut events = child.stdout.take()?;
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            while rx.recv_blocking().is_ok() {
                let Ok(mut pipe) = pipe.lock() else { break };
                if pipe.write_all(b"A1").is_err() {
                    break;
                }
            }
        });
        let idle = Arc::new(AtomicU64::new(0));
        let latest = idle.clone();
        let pid = child.id();
        if home_ui {
            proxy::attach(pid);
        }
        let target = hwnd as usize;
        std::thread::spawn(move || {
            let mut data = [0u8; 8];
            while events.read_exact(&mut data).is_ok() {
                let event = u64::from_le_bytes(data);
                if home_ui && event & home::EXPLAIN_SIGNAL == proxy::SIGNAL {
                    let Some(pipe) = replies.upgrade() else { break };
                    let frame = proxy::receive(pid, event as u32);
                    let Ok(mut pipe) = pipe.lock() else { break };
                    if pipe.write_all(&frame).is_err() {
                        break;
                    }
                    continue;
                }
                if event & home::EXPLAIN_SIGNAL == settings::data::SIGNAL {
                    if !home_ui {
                        break;
                    }
                    let ticket = match settings::data::receive(pid, event as u32 as usize, &mut events) {
                        Ok(Some(ticket)) => ticket,
                        Ok(None) => continue,
                        Err(_) => break,
                    };
                    if unsafe { PostMessageW(target as HWND, UI_MAINTENANCE, ticket, 0) } == 0 {
                        settings::data::abandon(ticket);
                    }
                    continue;
                }
                let message = if event & home::EXPLAIN_SIGNAL == crate::update::SIGNAL {
                    if crate::update::receive(pid, event as u32 as usize, &mut events).is_err() {
                        break;
                    }
                    UI_UPDATE
                } else if event & home::EXPLAIN_SIGNAL == home::EXPLAIN_SIGNAL {
                    let Ok(mut request) = EXPLANATION.lock() else {
                        break;
                    };
                    *request = Some((pid, event as u32, Instant::now()));
                    UI_EXPLAIN
                } else {
                    latest.store(event, Ordering::Release);
                    UI_IDLE
                };
                if unsafe { PostMessageW(target as HWND, message, 0, 0) } == 0 {
                    break;
                }
            }
        });
        Some(Self {
            wakes: tx,
            requested: 1,
            idle,
            deadline: None,
        })
    }

    fn wake(&mut self) {
        // A full queue already has an unprocessed wake. Count delivered
        // commands rather than click events so the child uses the same id.
        if self.wakes.try_send(()).is_ok() {
            self.requested = self.requested.wrapping_add(1);
            self.deadline = None;
        }
    }

    fn arm(&mut self, now: Instant, grace: Duration) -> bool {
        if self.idle.load(Ordering::Acquire) != self.requested || self.deadline.is_some() {
            return false;
        }
        self.deadline = Some(now + grace);
        true
    }

    fn remaining(&self, now: Instant) -> Option<Duration> {
        if self.idle.load(Ordering::Acquire) != self.requested {
            return None;
        }
        self.deadline.map(|d| d.saturating_duration_since(now))
    }
}

#[test]
fn stale_close_and_late_timer_are_ignored() {
    let (wakes, rx) = async_channel::bounded(1);
    let mut warm = Warm {
        wakes,
        requested: 1,
        idle: Arc::new(AtomicU64::new(1)),
        deadline: None,
    };
    let t = Instant::now();
    let grace = Duration::from_secs(60);
    assert!(warm.arm(t, grace));
    assert!(!warm.arm(t, grace));
    warm.wake();
    warm.wake();
    assert_eq!(warm.requested, 2);
    assert_eq!(rx.len(), 1);
    assert!(!warm.arm(t, grace));
    assert_eq!(warm.remaining(t + grace), None);
    warm.idle.store(2, Ordering::Release);
    assert!(warm.arm(t + grace, grace));
    assert_eq!(warm.remaining(t + grace), Some(grace));
    assert_eq!(warm.remaining(t + grace + grace), Some(Duration::ZERO));
}

#[derive(Default)]
struct Host {
    icon: NOTIFYICONDATAW,
    click: tray::Click,
    registration: tray::Registration,
    instant_capture: bool,
    soak: bool,
    game_mode: bool,
    show_tray: bool,
    change: Option<settings::data::Change>,
    installer: Option<std::path::PathBuf>,
    setup_guard: Option<std::os::windows::io::OwnedHandle>,
    include_home: bool,
    home_route: usize,
    hide_picker: bool,
    fast_save: bool,
    restored: u32,
    hotkey: Option<bool>,
    tools: Option<tools::Tools>,
    child: Option<UiChild>,
    embedded: Option<async_channel::Sender<()>>,
    warm_signal: Option<Warm>,
    grace_ms: u32,
    retiring: Option<std::thread::JoinHandle<()>>,
    search: Option<UiChild>,
    layout: bool,
    warm: bool,
    trim_gpu: bool,
    no_transitions: bool,
    bench: bool,
}
impl Host {
    fn can_open_home(&self, has_secondary: impl FnOnce() -> bool) -> bool {
        !self.bench && (!self.layout || has_secondary())
    }

    fn home_args(&self) -> Vec<&'static str> {
        if !self.layout {
            return vec!["--home-ui"];
        }
        let mut args = vec!["--secondary"];
        if self.warm {
            args.push("--warm-ui");
            args.extend(self.trim_gpu.then_some("--trim-gpu"));
            args.extend(self.no_transitions.then_some("--no-transitions"));
            args.push("--verify-release");
        }
        args
    }

    fn schedule(&mut self, hwnd: HWND, now: Instant) {
        unsafe {
            KillTimer(hwnd, REAP_TIMER);
        }
        let Some(wait) = self.warm_signal.as_ref().and_then(|w| w.remaining(now)) else {
            return;
        };
        // A queued WM_TIMER can predate the current deadline. Only rearm
        // for the remainder. If Windows cannot allocate a timer, drop the
        // optional idle cache instead of keeping it forever.
        if !wait.is_zero()
            && unsafe { SetTimer(hwnd, REAP_TIMER, wait.as_millis().max(1) as u32, None) } != 0
        {
            return;
        }
        self.warm_signal.take();
        if let Some(child) = self.child.take() {
            self.retiring = Some(std::thread::spawn(move || close_child(child)));
        }
    }
}
thread_local! {static STATE:RefCell<Host>=RefCell::new(Host::default());}

#[test]
fn only_layout_probes_require_a_secondary_monitor() {
    for warm in [false, true] {
        let mut host = Host {
            warm,
            trim_gpu: true,
            no_transitions: true,
            ..Host::default()
        };
        assert!(host.can_open_home(|| panic!("normal startup queried secondary display")));
        assert_eq!(host.home_args(), ["--home-ui"]);
        host.layout = true;
        assert!(!host.can_open_home(|| false));
        assert!(host.can_open_home(|| true));
        assert_eq!(host.home_args()[0], "--secondary");
        assert_eq!(host.home_args().contains(&"--warm-ui"), warm);
        host.bench = true;
        assert!(!host.can_open_home(|| true));
    }
}

fn open_ui(hwnd: HWND) {
    STATE.with_borrow_mut(|s| {
        if !s.can_open_home(|| secondary().is_some()) {
            return;
        }
        if s.child.as_ref().is_some_and(|p| !p.exited()) {
            if let Some(warm) = &mut s.warm_signal {
                unsafe {
                    AllowSetForegroundWindow(s.child.as_ref().unwrap().id());
                }
                warm.wake();
                unsafe {
                    KillTimer(hwnd, REAP_TIMER);
                }
            }
            return;
        }
        if let Some(tx) = &s.embedded {
            let _ = tx.try_send(());
            return;
        }
        if let Ok(path) = std::env::current_exe() {
            let args = s.home_args();
            s.warm_signal = None;
            let program = path.with_file_name("highlighter-native.exe");
            s.child = UiChild::spawn(&program, &args, s.warm)
                .inspect_err(|error| eprintln!("Could not start owned UI: {error}"))
                .ok();
            if let Some(child) = &s.child {
                unsafe {
                    AllowSetForegroundWindow(child.id());
                }
            }
            if s.warm {
                let home_ui = s.tools.is_some();
                s.warm_signal = s
                    .child
                    .as_mut()
                    .and_then(|child| Warm::connect(hwnd, child, home_ui));
            }
        }
    })
}

fn caption(key: &str) -> Vec<u16> {
    wide(locale::tr(key))
}

fn menu(hwnd: HWND, anchor: Option<POINT>, keyboard: bool) -> isize {
    // Keep the host return code independent of the visible menu entries.
    let (status, game) = STATE.with_borrow(|s| (s.hotkey, s.game_mode));
    unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return 0;
        }
        let recording = crate::recording::status();
        let capture = caption(if surface::has_suspended() {
            "返回截图或贴图"
        } else {
            "区域截图"
        });
        let pins = surface::through_pins(hwnd);
        let mut pin_menu = m;
        let pauses = tools::pause::snapshot();
        let valid = AppendMenuW(m, if game { MF_GRAYED } else { MF_STRING }, 4, capture.as_ptr()) != 0
            && surface::modes::append(m, game)
            && image_pin::file::append(m, game)
            && tray::append_pins(m, &pins).is_some_and(|owner| {
                pin_menu = owner;
                true
            })
            && (!surface::recovery_active(hwnd)
                || AppendMenuW(
                    m,
                    MF_STRING,
                    RECOVER_PINS,
                    wide(&format!("{}\tCtrl+Shift+F10", locale::tr("退出全部贴图穿透"))).as_ptr(),
                ) != 0)
            && (!tools::has_answer()
                || AppendMenuW(m, MF_STRING, RESTORE_ANSWER, caption("恢复最近对话").as_ptr()) != 0)
            && STATE.with_borrow(|s| s.tools.as_ref().is_none_or(|tools| tools.append(m, game)))
            && AppendMenuW(
                m,
                if game { MF_GRAYED } else { MF_STRING },
                TODO_QUICK_MENU,
                wide(locale::pick("快记待办", "Quick add task", "快記待辦")).as_ptr(),
            ) != 0
            && reminders::append(m)
            && pauses.append(m)
            && match recording.phase {
                crate::recording::PHASE_STARTING => {
                    AppendMenuW(m, MF_STRING, RECORDING_STOP_MENU, caption("取消录制").as_ptr()) != 0
                }
                crate::recording::PHASE_RECORDING | crate::recording::PHASE_PAUSED => {
                    AppendMenuW(m, MF_STRING, RECORDING_STOP_MENU, caption("停止录制").as_ptr()) != 0
                }
                crate::recording::PHASE_STOPPING => {
                    AppendMenuW(m, MF_GRAYED, 0, caption("正在停止录制...").as_ptr()) != 0
                }
                _ => true,
            }
            && (!matches!(recording.phase, crate::recording::PHASE_RECORDING | crate::recording::PHASE_PAUSED)
                || AppendMenuW(
                    m,
                    if recording.error_code == crate::recording::ERROR_WINDOW_MINIMIZED { MF_GRAYED } else { MF_STRING },
                    RECORDING_PAUSE_MENU,
                    caption(if recording.phase == crate::recording::PHASE_PAUSED { "继续录制" } else { "暂停录制" }).as_ptr(),
                ) != 0)
            && (!matches!(
                recording.phase,
                crate::recording::PHASE_STARTING
                    | crate::recording::PHASE_RECORDING
                    | crate::recording::PHASE_PAUSED
            ) || AppendMenuW(
                m,
                MF_STRING,
                RECORDING_SHOW_BAR_MENU,
                caption("显示录屏控制条").as_ptr(),
            ) != 0)
            && match proxy::status() {
                proxy::Status::Running { .. } => AppendMenuW(
                    m, MF_STRING, STOP_PROXY, caption("停止翻译代理").as_ptr()
                ) != 0,
                proxy::Status::Error(reason) => AppendMenuW(m, MF_GRAYED, 0, caption(reason).as_ptr()) != 0,
                proxy::Status::Idle => true,
            }
            && AppendMenuW(
                m,
                if STATE.with_borrow(|s| s.include_home) {
                    MF_STRING
                } else {
                    MF_CHECKED
                },
                11,
                caption("截图时隐藏主界面").as_ptr(),
            ) != 0
            && AppendMenuW(
                m,
                if game { MF_CHECKED } else { MF_STRING },
                10,
                caption("游戏模式").as_ptr(),
            ) != 0
            && surface::export::status::label().is_none_or(|text| {
                AppendMenuW(m, MF_GRAYED, 0, text.as_ptr()) != 0
            })
            && AppendMenuW(m, MF_STRING, 1, caption("打开主界面").as_ptr()) != 0
            && AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null()) != 0
            && AppendMenuW(m, MF_STRING, 3, caption("退出").as_ptr()) != 0;
        let mut action = 0;
        let mut previous = None;
        let target = GetForegroundWindow();
        if let Some(point) = anchor.filter(|_| valid) {
            let (point, alignment) = tray::menu_position(point);
            previous = tools::Foreground::current();
            SetForegroundWindow(hwnd);
            surface::locate::begin(pin_menu, &pins);
            action = TrackPopupMenu(
                m,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_WORKAREA | alignment,
                point.x,
                point.y,
                0,
                hwnd,
                std::ptr::null(),
            );
            surface::locate::end();
            tray::return_focus(hwnd, keyboard, action);
            PostMessageW(hwnd, WM_NULL, 0, 0);
        }
        DestroyMenu(m);
        match action as usize {
            1 => open_ui(hwnd),
            4 => surface::open_at(hwnd, anchor),
            home::REGION_FULL | home::REGION_FOCUS | home::REGION_LONG | home::REGION_DELAY
                if !game =>
            {
                surface::modes::run(hwnd, action as usize, anchor, target);
            }
            10 => {
                home::set_game(hwnd, !game);
            }
            11 => preferences::capture_option(home::INCLUDE_HOME),
            TODO_QUICK_MENU if !game => {
                todo::runtime::open_quick(target);
            }
            reminders::MENU => reminders::open(hwnd, false),
            RECORDING_STOP_MENU => crate::recording::stop(),
            RECORDING_PAUSE_MENU => crate::recording::toggle_pause(),
            RECORDING_SHOW_BAR_MENU => {
                crate::recording::show_bar();
            }
            image_pin::file::COMMAND if !game => image_pin::file::open(hwnd),
            RECOVER_PINS => surface::recover_all(hwnd),
            RESTORE_ANSWER => tools::restore_answer(),
            STOP_PROXY => proxy::from_host(proxy::Action::Stop),
            n if pauses.handles(n) => pauses.apply(hwnd, n),
            n if n >= surface::locate::FIRST => {
                if let Some(&(id, pin, _, _)) = pins.get(n - surface::locate::FIRST) {
                    surface::recover_one(hwnd, pin, id);
                }
            }
            3 => {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            command @ (home::CLIPBOARD | home::AUTO_SELECTION) => tools::action(hwnd, command, previous),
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

fn tip_label(game: bool, soak: bool, instant: bool) -> &'static str {
    if game {
        "Highlighter · 游戏模式，双击打开主界面"
    } else if soak {
        "Highlighter Native · 托盘长测"
    } else if instant {
        "Highlighter · 单击立即截图，右键打开菜单"
    } else {
        "Highlighter · 单击截图，双击打开主界面"
    }
}

fn set_tip(icon: &mut NOTIFYICONDATAW, text: &str) {
    icon.szTip.fill(0);
    let mut used = 0;
    for ch in text.chars() {
        if used + ch.len_utf16() >= icon.szTip.len() {
            break;
        }
        used += ch.encode_utf16(&mut icon.szTip[used..]).len();
    }
}

fn refresh_tip() {
    let icon = STATE.with_borrow_mut(|state| {
        let before = state.icon.szTip;
        let mut tip = locale::tr(tip_label(
            state.game_mode,
            state.soak,
            state.instant_capture,
        ))
        .to_owned();
        if !state.game_mode && !state.soak {
            if let Some(tools) = &state.tools {
                tip.push('\n');
                tip.push_str(&tools.tray_summary(state.hotkey));
            } else if state.hotkey == Some(false) {
                tip = locale::tr("Highlighter Native · 快捷键注册失败").to_owned();
            }
        }
        set_tip(&mut state.icon, &tip);
        (state.show_tray && before != state.icon.szTip).then_some(state.icon)
    });
    if let Some(icon) = icon {
        tray::tip_changed(icon.hWnd);
    }
}

unsafe extern "system" fn callback(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        match msg {
            locale::CHANGED => {
                locale::reload();
                refresh_tip();
                surface::refresh_language();
            }
            PROBE => return menu(hwnd, None, false),
            todo::runtime::REQUEST | todo::runtime::TAKE => {
                return todo::runtime::receive(hwnd, wp as HWND, msg, lp as usize);
            }
            todo::runtime::FAILED => tools::surface_notice("待办窗口启动失败，请重试"),
            todo::runtime::CHANGED | WM_TIMECHANGE => reminders::refresh(hwnd),
            reminders::CHECKED => reminders::checked(hwnd),
            reminders::TEMP_EVENT => reminders::temporary(hwnd, wp, lp),
            WM_TIMER if wp == reminders::TIMER => reminders::tick(hwnd),
            WM_TIMER if wp == reminders::TEMP_TIMER => reminders::expire(hwnd),
            image_pin::file::READY => image_pin::file::finish(hwnd, wp as u32),
            surface::modes::FAILURE => surface::modes::failed(wp),
            image_pin::REQUEST | image_pin::EDIT_REQUEST | image_pin::OCR_REQUEST => {
                return image_pin::receive(hwnd, wp as HWND, lp as usize, msg) as isize;
            }
            surface::split::READY => surface::split::ready(hwnd, wp as u32, false),
            WM_TIMER if wp == surface::split::DEADLINE => surface::split::expired(hwnd),
            home::COMMAND => return home::dispatch(hwnd, wp, lp as HWND),
            UI_PID => {
                return STATE.with_borrow(|s| {
                    s.child
                        .as_ref()
                        .filter(|child| !child.exited())
                        .map(UiChild::id)
                        .unwrap_or_else(std::process::id) as _
                });
            }
            WM_MENUSELECT => surface::locate::select(wp, lp),
            TRAY => return tray::event(hwnd, wp, lp),
            WM_TIMER if wp == tray::TIMER => tray::fire(hwnd),
            WM_TIMER if wp == tray::RECOVER_TIMER => tray::tick(hwnd),
            REOPEN if wp == home::OPEN_MODELS => {
                home::open_route(hwnd, wp);
            }
            SHOW_TOOLS | REOPEN => open_ui(hwnd),
            setup_exit::REQUEST => return setup_exit::request(wp, lp),
            UI_MAINTENANCE => {
                if STATE.with(|s| s.try_borrow_mut().is_err()) {
                    settings::data::abandon(wp);
                } else if let Some(change) = settings::data::take(wp, || {
                    if setup_exit::check_edits().is_err() {
                        tools::surface_notice(settings::data::EDITING);
                        return false;
                    }
                    STATE.with_borrow(|s| s.change.is_none() && s.setup_guard.is_none() && s.installer.is_none())
                }) {
                    STATE.with_borrow_mut(|s| s.change = Some(change));
                    PostQuitMessage(0);
                }
            }
            UI_UPDATE => {
                if let Some(release) = crate::update::take() {
                    match STATE.with_borrow(setup_exit::reserve) {
                        Err(setup_exit::RECORDING) => tools::surface_notice("正在录制，已暂缓安装更新"),
                        Err(code) if code & 255 == 5 => setup_exit::show_edits(hwnd),
                        Err(_) => tools::surface_notice("正在处理数据或迁移，已暂缓安装更新"),
                        Ok(guard) => match crate::update::verify_release(&release) {
                            Ok(_) if setup_exit::check_edits().is_err() => setup_exit::show_edits(hwnd),
                            Ok(path) => {
                                STATE.with_borrow_mut(|s| {
                                    s.installer = Some(path);
                                    s.setup_guard = Some(guard);
                                });
                                PostQuitMessage(0);
                            }
                            Err(message) => tools::surface_notice(message),
                        }
                    }
                }
            }
            UI_EXPLAIN => {
                let request = EXPLANATION.lock().ok().and_then(|mut event| event.take());
                if let Some((pid, sequence, time)) = request
                    && time.elapsed() < Duration::from_secs(2)
                    && home::owns(pid)
                    && !STATE.with_borrow(|s| s.game_mode)
                {
                    tools::explain_clipboard(hwnd, sequence);
                }
            }
            UI_IDLE => {
                tools::recording(hwnd, false);
                let quit = STATE.with_borrow_mut(|s| {
                    let now = Instant::now();
                    if let Some(warm) = &mut s.warm_signal
                        && warm.arm(now, Duration::from_millis(s.grace_ms.into()))
                    {
                        if s.show_tray || s.tools.is_none() {
                            s.schedule(hwnd, now);
                        } else {
                            return true;
                        }
                    }
                    false
                });
                if quit {
                    if setup_exit::confirm_close(hwnd) {
                        PostQuitMessage(0);
                    } else {
                        open_ui(hwnd);
                    }
                }
            }
            WM_TIMER if wp == REAP_TIMER => {
                STATE.with_borrow_mut(|s| s.schedule(hwnd, Instant::now()))
            }
            surface::OCR_READY => surface::complete_ocr(),
            home::OCR_STATE_CHANGED => home::notify_ocr(),
            tools::ARRIVAL => tools::incoming(hwnd),
            tools::RECEIPT => tools::poll(hwnd),
            tools::GESTURE => tools::gesture_event(hwnd),
            WM_TIMER if wp == tools::gesture::RETRY => tools::gesture::system(hwnd, msg, wp),
            WM_WTSSESSION_CHANGE => {
                tools::gesture::system(hwnd, msg, wp);
                if matches!(wp, 5 | 8) {
                    reminders::refresh(hwnd);
                }
            }
            WM_POWERBROADCAST => {
                tools::gesture::system(hwnd, msg, wp);
                if matches!(wp as u32, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMECRITICAL | PBT_APMRESUMESUSPEND) {
                    reminders::refresh(hwnd);
                }
                return 1;
            }
            selection::TOOLBAR_READY => tools::toolbar_ready(wp as HWND),
            selection::TOOLBAR_PENDING => return tools::toolbar_pending(wp, lp) as isize,
            recording::REGION_EVENT => {
                return surface::region_record_event(wp, lp as usize) as isize;
            }
            tools::TOOLBAR_EXITED => tools::toolbar_exited(hwnd, wp),
            WM_TIMER if wp == tools::TRANSFER_TIMER => tools::poll(hwnd),
            WM_HOTKEY if wp != surface::PIN_RECOVER && STATE.with_borrow(|s| s.game_mode) => {}
            WM_HOTKEY
                if wp == KEY as usize
                    && tools::matches(lp, 0, VK_F1)
                    && STATE.with_borrow(|s| s.layout) =>
            {
                surface::open(hwnd, true)
            }
            WM_HOTKEY if wp != surface::PIN_RECOVER => tools::hotkey(hwnd, wp, lp),
            WM_HOTKEY
                if wp == surface::PIN_RECOVER
                    && tools::matches(lp, MOD_CONTROL | MOD_SHIFT, VK_F10) =>
            {
                surface::recover_all(hwnd)
            }
            WM_CLOSE => {
                if setup_exit::confirm_close(hwnd) {
                    PostQuitMessage(0);
                }
            }
            WM_DESTROY => PostQuitMessage(0),
            _ if msg >= 0xc000 && STATE.with_borrow(|s| msg == s.restored) => {
                tools::gesture::system(hwnd, msg, wp);
                tray::recover(hwnd);
                reminders::refresh(hwnd);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}

fn close_child(child: UiChild) {
    close_children(vec![child]);
}

fn close_children(mut children: Vec<UiChild>) {
    unsafe extern "system" fn close(hwnd: HWND, id: isize) -> i32 {
        unsafe {
            let mut pid = 0;
            if GetWindowThreadProcessId(hwnd, &mut pid) != 0
                && pid == id as u32
                && (IsWindowVisible(hwnd) != 0 || {
                    // The history window normally spends its lifetime hidden.
                    let mut title = [0u16; 64];
                    let len = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
                    len > 0
                        && title[..len as usize]
                            .iter()
                            .copied()
                            .eq("Highlighter · 剪贴板".encode_utf16())
                })
            {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        1
    }
    // Parallel editor windows share the same grace period. Closing a group
    // must not multiply the installer's exit wait by the editor count.
    for _ in 0..8 {
        children.retain(|child| !child.exited());
        if children.is_empty() {
            return;
        }
        for child in &children {
            unsafe {
                EnumWindows(Some(close), child.id() as _);
            }
        }
        if UiChild::wait_all(&children, 250) {
            return;
        }
    }
    UiChild::terminate_all(children);
}
fn application_icon() -> Option<HICON> {
    // Same resource as GPUI's window class, sized for the notification area.
    // Keep a private handle for the lifetime of the tray entry.
    unsafe {
        let module = GetModuleHandleW(null_mut());
        if module.is_null() {
            return None;
        }
        let icon = LoadImageW(
            module,
            1usize as *const u16,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        );
        (!icon.is_null()).then_some(icon)
    }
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
    if flag("--surface-edges") {
        surface::edges();
        return;
    }
    if flag("--surface-recovery") {
        surface::recovery();
        return;
    }
    let layout = flag("--layout-probe");
    let show_home = !bench && !layout && !flag("--test-hotkey") && !flag("--start-to-tray");
    let class = if layout {
        LAYOUT_HOST
    } else if bench {
        TEST_HOST
    } else {
        HOST
    };
    let name = if layout && flag("--expiry-probe") {
        w!("Local\\Highlighter.Native.A.Boundary")
    } else if layout {
        w!("Local\\Highlighter.Native.A.Layout")
    } else if soak && flag("--smoke") {
        w!("Local\\Highlighter.Native.A.SoakSmoke")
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
            if show_home {
                // A second shortcut can arrive between mutex creation and CreateWindowExW.
                for _ in 0..40 {
                    let first = FindWindowW(class, null_mut());
                    let mut pid = 0;
                    if !first.is_null() && GetWindowThreadProcessId(first, &mut pid) != 0 {
                        AllowSetForegroundWindow(pid);
                        PostMessageW(first, REOPEN, 0, 0);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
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
        let real_tray = !bench && !layout && !flag("--test-hotkey");
        let key = if flag("--test-hotkey") {
            Some((MOD_CONTROL | MOD_SHIFT, VK_F11))
        } else if flag("--f1") && real_tray {
            Some((0, VK_F1))
        } else {
            None
        };
        let hotkey =
            key.map(|(mods, key)| RegisterHotKey(hwnd, KEY, mods | MOD_NOREPEAT, key.into()) != 0);
        let custom_icon = real_tray.then(application_icon).flatten();
        let mut icon = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: TRAY,
            hIcon: custom_icon.unwrap_or_else(|| LoadIconW(null_mut(), IDI_APPLICATION)),
            ..Default::default()
        };
        let instant_capture = real_tray && settings::enabled(settings::TRAY_INSTANT);
        let game = real_tray && settings::enabled(settings::GAME);
        let tip = if !real_tray && hotkey == Some(false) {
            "Highlighter Native · 快捷键注册失败"
        } else {
            tip_label(game, soak, instant_capture)
        };
        set_tip(&mut icon, locale::tr(tip));
        let restored = RegisterWindowMessageW(w!("TaskbarCreated"));
        STATE.set(Host {
            icon,
            click: tray::Click::default(),
            registration: tray::Registration::default(),
            instant_capture,
            soak,
            game_mode: false,
            change: None,
            installer: None,
            setup_guard: None,
            show_tray: !real_tray || settings::enabled(settings::TRAY),
            include_home: false,
            home_route: if show_home { settings::data::startup_route() } else { 0 },
            hide_picker: false,
            fast_save: false,
            restored,
            hotkey,
            tools: real_tray.then(tools::Tools::default),
            child: None,
            embedded,
            warm: real_tray || flag("--warm"),
            trim_gpu: flag("--trim-gpu"),
            no_transitions: flag("--no-transitions"),
            grace_ms: if real_tray {
                5000
            } else if layout && flag("--expiry-probe") {
                350
            } else {
                60_000
            },
            warm_signal: None,
            search: None,
            layout,
            retiring: None,
            bench,
        });
        let installed = tray::start(hwnd);
        if !installed && !real_tray {
            std::process::exit(5)
        }
        if real_tray {
            preferences::restore(hwnd);
            proxy::startup();
            local_ocr::refresh(hwnd);
            if game {
                tools::game_mode(hwnd, true);
            } else {
                refresh_tip();
            }
            reminders::start(hwnd);
            settings::log("start");
        }
        if show_home || (real_tray && !installed) {
            PostMessageW(hwnd, REOPEN, 0, 0);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if surface::long::keys(&msg) {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        surface::cancel_region_probe();
        let pending_reminders = real_tray.then(|| reminders::stop(hwnd)).flatten();
        if real_tray {
            proxy::shutdown();
            settings::log("exit");
        }
        recording::close_controls();
        KillTimer(hwnd, tray::RECOVER_TIMER);
        let mut state = STATE.take();
        if state.tools.is_none() && state.hotkey == Some(true) {
            UnregisterHotKey(hwnd, KEY);
        }
        if let Some(tools) = state.tools.as_mut() {
            tools.stop(hwnd);
        }
        Shell_NotifyIconW(NIM_DELETE, &state.icon);
        RemovePropW(hwnd, local_search::PANEL_MONITOR);
        if let Some(icon) = custom_icon {
            DestroyIcon(icon);
        }
        DestroyWindow(hwnd);
        state.warm_signal.take();
        if let Some(tools) = state.tools.take() {
            tools.close();
        }
        if let Some(child) = state.child.take() {
            close_child(child);
        }
        if let Some(child) = state.search.take() {
            child.terminate();
        }
        todo::runtime::shutdown();
        if let Some(retiring) = state.retiring.take() {
            let _ = retiring.join();
        }
        recording::shutdown();
        local_search::shutdown();
        surface::finish_export();
        gallery::finish();
        // Home may have held the operation guard during a backup or restart.
        // Retry before publishing any new root or restored task library.
        if let Some(receipts) = pending_reminders {
            receipts.flush(state.setup_guard.as_ref());
        }
        let installer = state.installer.take();
        let restart = state.change.take().map(settings::data::finish);
        CloseHandle(lock);
        if let Some(path) = installer
            && !update::launch_installer(&path)
        {
            let message = wide(&platform_win::tr_format!(
                "无法启动更新安装程序，请手动运行：\n{path}",
                "Could not start the update installer. Run it manually:\n{path}",
                "無法啟動更新安裝程式，請手動執行：\n{path}",
                path = path.display()
            ));
            MessageBoxW(
                null_mut(),
                message.as_ptr(),
                caption("Highlighter Native").as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
        if let Some(result) = restart {
            use std::os::windows::process::CommandExt;
            if std::env::current_exe()
                .and_then(|path| {
                    std::process::Command::new(path)
                        .arg(result)
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn()
                })
                .is_err()
            {
                MessageBoxW(
                    null_mut(),
                    caption("请从开始菜单重新打开 Highlighter Native。").as_ptr(),
                    w!("Highlighter Native"),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }
}
