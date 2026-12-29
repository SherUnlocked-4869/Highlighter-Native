//! User-controlled scrolling capture. No window, desktop DC, worker or
//! sampling timer exists until the user enters this mode.
use super::*;
use std::sync::Arc;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use worker::{Reply, Request};
pub(super) use worker::saving;

mod matcher;
mod overlay;
mod panel;
mod source;
mod store;
mod worker;

const READY: u32 = WM_APP + 97;
const ADJUST_DONE: u32 = WM_APP + 98;
const TRIM: u32 = WM_APP + 99;
const FRAME: usize = 1;
const CLASS_NAME: *const u16 = w!("Highlighter.Native.LongCapture");
#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Close,
    Drag,
    SkipHistory,
    Vertical,
    Horizontal,
    Adjust,
    Toggle,
    Undo,
    Pin,
    Save,
    Fast,
    Copy,
}
struct Preview {
    width: i32,
    height: i32,
    bgra: Vec<u8>,
}
struct State {
    hwnd: HWND,
    theme: platform_win::appearance::ToolbarTheme,
    region: bool,
    hidden_home: Option<crate::home::HiddenHome>,
    overlay: HWND,
    link: worker::Link,
    source: Option<Arc<source::Permit>>,
    preparing: Option<Arc<()>>,
    adjusted: bool,
    running: bool,
    horizontal: bool,
    skip_history: bool,
    adjusting: bool,
    busy: bool,
    sampling: bool,
    hover: Option<Button>,
    pressed: Option<Button>,
    status: String,
    confidence: u8,
    count: usize,
    revision: u64,
    width: usize,
    height: usize,
    preview: Option<Preview>,
    seam: Option<usize>,
    copy_start: Option<(u32, HWND)>,
}
thread_local! {static ACTIVE:RefCell<Option<State>>=const{RefCell::new(None)};}

fn copyable(w: usize, h: usize) -> bool {
    w > 0 && h > 0 && w.max(h) <= 65535 && w * h <= 80_000_000
}

// Successful output closes the controller. Until then a non-empty roll is
// the only copy the user may have, even while sampling is paused.
pub(super) fn pending() -> Option<(Option<u64>, bool)> {
    ACTIVE.with(|slot| {
        let state = slot.try_borrow().ok()?;
        let (revision, busy) = state.as_ref().map_or((None, false), |s| {
            pending_roll(s.revision, s.count, s.sampling, s.busy)
        });
        Some((revision, saving() || busy))
    })
}

fn pending_roll(revision: u64, count: usize, sampling: bool, busy: bool) -> (Option<u64>, bool) {
    ((count != 0 || sampling).then_some(revision), busy)
}

#[test]
fn paused_capture_and_in_flight_first_frame_are_not_empty() {
    assert_eq!(pending_roll(1, 0, false, false), (None, false));
    assert_eq!(pending_roll(1, 0, true, false), (Some(1), false));
    assert_eq!(pending_roll(2, 1, false, false), (Some(2), false));
    assert_eq!(pending_roll(3, 4, false, true), (Some(3), true));
}

impl State {
    fn enabled(&self, b: Button) -> bool {
        match b {
            Button::Drag | Button::Close => true,
            _ if self.busy || self.preparing.is_some() => false,
            Button::SkipHistory => true,
            Button::Vertical | Button::Horizontal => {
                self.count == 0 && !self.running && !self.sampling
            }
            Button::Adjust => !self.running && !self.sampling,
            Button::Toggle => self.running || !self.sampling,
            Button::Undo => self.seam.is_some() && !self.running && !self.adjusting && !self.sampling,
            Button::Copy => copyable(self.width, self.height),
            Button::Pin => {
                copyable(self.width, self.height) && self.width * self.height <= 33_554_432
            }
            Button::Fast | Button::Save => self.count > 0,
        }
    }
    fn request(&mut self, r: Request) -> bool {
        if self.link.tx.try_send(r).is_ok() {
            return true;
        }
        self.running = false;
        self.busy = false;
        self.status = "长截图处理任务暂不可用，请稍后重试".into();
        false
    }
    fn pause(&mut self) {
        self.preparing = None;
        if let Some(source) = &self.source {
            source.stop();
        }
        if self.running {
            self.running = false;
            unsafe {
                KillTimer(self.hwnd, FRAME);
            }
            let _ = self.link.tx.try_send(Request::Release);
            self.status = "已暂停".into();
        }
    }
}

fn change<T>(hwnd: HWND, f: impl FnOnce(&mut State) -> T) -> Option<T> {
    ACTIVE.with(|slot| {
        let mut state = slot.try_borrow_mut().ok()?;
        let s = state.as_mut().filter(|s| s.hwnd == hwnd)?;
        Some(f(s))
    })
}
pub(super) fn refresh_language() {
    let windows = ACTIVE.with(|slot| {
        let state = slot.try_borrow().ok()?;
        state.as_ref().map(|s| (s.hwnd, s.overlay))
    });
    if let Some((hwnd, overlay)) = windows {
        overlay::refresh_language(overlay);
        refresh(hwnd);
    }
}

fn refresh(hwnd: HWND) {
    let config = ACTIVE.with_borrow(|slot| {
        let s = slot.as_ref().filter(|s| s.hwnd == hwnd)?;
        panel::controls(hwnd, s);
        Some((s.overlay, s.adjusting, s.running, s.horizontal, s.count > 0))
    });
    if let Some((overlay, edit, run, axis, content)) = config {
        overlay::configure(overlay, edit, run, axis, content);
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
}
fn capture(hwnd: HWND) {
    unsafe {
        KillTimer(hwnd, FRAME);
    }
    let Some(overlay) = change(hwnd, |s| s.overlay) else {
        return;
    };
    let area = overlay::area(overlay);
    if change(hwnd, |s| {
        if !s.running || s.sampling || s.busy {
            return true;
        }
        if s.hidden_home
            .as_ref()
            .is_some_and(crate::home::HiddenHome::visible)
        {
            s.pause();
            s.status = "主界面已重新显示，长截图已暂停".into();
            return false;
        }
        if let Some(source) = s.source.as_ref().filter(|p| area == Some(p.area())) {
            s.sampling = s.request(Request::Capture(source.clone(), s.horizontal));
            s.sampling
        } else {
            s.pause();
            s.status = "选区已变化，请重新调整截图区域".into();
            false
        }
    }) == Some(false)
    {
        refresh(hwnd);
    }
}
fn trims(hwnd: HWND) -> Option<[usize; 2]> {
    let read = |id| {
        let mut text = [0u16; 16];
        let n = unsafe { GetDlgItemTextW(hwnd, id, text.as_mut_ptr(), text.len() as i32) };
        if n == 0 {
            return Some(0);
        }
        String::from_utf16(&text[..n as usize])
            .ok()?
            .parse::<usize>()
            .ok()
    };
    Some([read(71)?, read(72)?])
}
fn trim(hwnd: HWND) {
    let values = trims(hwnd);
    change(hwnd, |s| {
        if s.busy || s.running || s.count == 0 {
            return;
        }
        if let Some(values) = values {
            s.request(Request::Trim(values));
        } else {
            s.status = "请输入有效的裁剪像素数".into();
        }
    });
    refresh(hwnd);
}

fn act(hwnd: HWND, b: Button) {
    if change(hwnd, |s| s.enabled(b)) != Some(true) {
        return;
    }
    match b {
        Button::Close => {
            unsafe {
                DestroyWindow(hwnd);
            }
            return;
        }
        Button::Drag => {
            unsafe {
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
            }
            return;
        }
        Button::SkipHistory => {
            change(hwnd, |s| s.skip_history = !s.skip_history);
        }
        Button::Vertical | Button::Horizontal => {
            change(hwnd, |s| s.horizontal = b == Button::Horizontal);
        }
        Button::Adjust => {
            change(hwnd, |s| {
                s.adjusting = !s.adjusting;
                s.adjusted |= s.adjusting;
                s.status = if !s.adjusting {
                    "选区调整完成"
                } else if s.count == 0 {
                    "可移动或缩放截图区域"
                } else {
                    "沿拼接方向拖动选区"
                }
                .into();
            });
        }
        Button::Undo => {
            change(hwnd, |s| {
                if s.request(Request::Undo) {
                    s.busy = true;
                    s.status = "正在撤回拼接…".into();
                }
            });
        }
        Button::Toggle => {
            if change(hwnd, |s| s.running) == Some(true) {
                change(hwnd, State::pause);
                refresh(hwnd);
            } else {
                source::start(hwnd);
            }
            return;
        }
        Button::Copy | Button::Pin | Button::Save | Button::Fast => {
            let Some(values) = trims(hwnd) else {
                return;
            };
            change(hwnd, |s| {
                s.pause();
                s.adjusting = false;
                s.busy = true;
                s.copy_start = (b == Button::Copy)
                    .then(|| unsafe { (GetClipboardSequenceNumber(), GetClipboardOwner()) });
                s.status = match b {
                    Button::Copy => "正在复制长截图",
                    Button::Pin => "正在创建贴图",
                    _ => "正在生成长截图",
                }
                .into();
            });
            refresh(hwnd);
            let choose = b == Button::Save
                || (b == Button::Fast && matches!(crate::settings::output::preferred(), Ok(None)));
            let path = if choose {
                match export::file::choose_named(hwnd, "png", true) {
                    Ok(Some(path)) => Some(path),
                    other => {
                        change(hwnd, |s| {
                            s.busy = false;
                            s.status = other.err().unwrap_or("已取消保存").into();
                        });
                        refresh(hwnd);
                        return;
                    }
                }
            } else {
                None
            };
            change(hwnd, |s| {
                let ticket = matches!(b, Button::Save | Button::Fast).then(worker::Saving::start);
                s.request(Request::Export(b, values, path, s.skip_history, ticket));
            });
        }
    }
    refresh(hwnd);
}

fn ready(hwnd: HWND) {
    let Some(Some(reply)) = change(hwnd, |s| s.link.rx.try_recv().ok()) else {
        return;
    };
    match reply {
        Reply::Update {
            width,
            height,
            count,
            preview,
            seam,
            restored_trim,
            status,
            confidence,
            delay,
        } => {
            let changes = change(hwnd, |s| {
                let changed = s.count != count || preview.is_some();
                if changed {
                    s.revision = drafts::next_id();
                }
                s.width = width;
                s.height = height;
                s.count = count;
                s.seam = seam;
                if restored_trim.is_some() { s.busy = false; }
                if let Some(p) = preview {
                    s.preview = Some(p);
                }
                if delay.is_some() {
                    s.sampling = false;
                }
                if !s.busy && (s.running || delay.is_none()) {
                    s.confidence = confidence;
                    let message = if !copyable(width, height) {
                        "超过复制和贴图上限，仅可保存为文件"
                    } else if width * height > 33_554_432 {
                        "超过贴图上限，可复制或保存"
                    } else {
                        status
                    };
                    if !changed && s.status == message && delay.is_some() {
                        if let Some(ms) = delay
                            && unsafe { SetTimer(hwnd, FRAME, ms, None) } != 0
                        {
                            return false;
                        }
                    }
                    s.status = message.into();
                }
                if s.running
                    && let Some(ms) = delay
                    && unsafe { SetTimer(hwnd, FRAME, ms, None) } == 0
                {
                    s.pause();
                    s.status = "无法继续采集，已暂停".into();
                }
                true
            });
            if let Some(values)=restored_trim {
                // Do not hold ACTIVE across synchronous EDIT notifications.
                for (id,value) in [71,72].into_iter().zip(values) {
                    unsafe { SetDlgItemTextW(hwnd,id,wide(&value.to_string()).as_ptr()); }
                }
            }
            if changes == Some(false) {
                return;
            }
        }
        Reply::TrimError(message) => {
            change(hwnd,|s| {
                if !s.busy && !s.running { s.status = message.into(); }
            });
        }
        Reply::Blocked(message) => {
            change(hwnd, |s| {
                s.sampling = false;
                // A cancelled read may drain before a queued export.
                if s.running {
                    s.pause();
                    s.confidence = 0;
                    s.status = message.into();
                }
            });
        }
        Reply::Error(message) => {
            change(hwnd, |s| {
                s.pause();
                s.sampling = false;
                s.busy = false;
                s.status = message.into();
            });
        }
        Reply::Saved(warning) => {
            unsafe {
                if let Some(reason) = warning {
                    MessageBoxW(hwnd, wide(tr(reason)).as_ptr(), wide(tr("长截图")).as_ptr(), MB_OK | MB_ICONWARNING);
                }
                DestroyWindow(hwnd);
            }
            return;
        }
        Reply::Output(action, w, h, bytes, skip_history) => {
            let result = if action == Button::Pin {
                let owner = crate::STATE.with_borrow(|s| s.icon.hWnd);
                let origin =
                    change(hwnd, |s| (s.overlay, s.horizontal)).and_then(|(window, horizontal)| {
                        overlay::area(window).map(|a| (a, horizontal, skip_history))
                    });
                origin
                    .is_some_and(|origin| {
                        pin_pixels(owner, hwnd, w as i32, h as i32, &bytes, Some(origin), false)
                    })
                    .then_some(())
                    .ok_or("无法创建贴图，请保存为文件")
            } else {
                let prior = change(hwnd, |s| s.copy_start.take()).flatten();
                prior.ok_or("复制已取消").and_then(|before| {
                    dib::Packed::from_top_down(w, h, &bytes)
                        .ok_or("无法分配图片内存")?
                        .publish(hwnd, before, skip_history)
                })
            };
            if let Err(e) = result {
                change(hwnd, |s| {
                    s.busy = false;
                    s.status = e.into();
                });
            } else {
                if !skip_history {
                    gallery::Frame::Bytes(w as u32, h as u32, bytes, true)
                        .submit(gallery::Source::Long);
                }
                unsafe {
                    DestroyWindow(hwnd);
                }
                return;
            }
        }
    }
    refresh(hwnd);
}

pub(crate) fn keys(msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN {
        return false;
    }
    let Some(hwnd) = ACTIVE.with_borrow(|s| s.as_ref().map(|s| s.hwnd)) else {
        return false;
    };
    if msg.hwnd != hwnd && unsafe { IsChild(hwnd, msg.hwnd) } == 0 {
        return false;
    }
    let button = match msg.wParam as u16 {
        VK_ESCAPE => Button::Close,
        VK_SPACE => Button::Toggle,
        VK_Z if msg.hwnd == hwnd && unsafe {
            GetKeyState(VK_CONTROL.into()) < 0 && GetKeyState(VK_SHIFT.into()) >= 0
                && GetKeyState(VK_MENU.into()) >= 0
        } => Button::Undo,
        VK_RETURN => Button::Copy,
        VK_S if unsafe { GetKeyState(VK_CONTROL.into()) } < 0 => Button::Save,
        _ => return false,
    };
    if msg.lParam & (1 << 30) == 0 {
        act(hwnd, button);
    }
    true
}

unsafe extern "system" fn callback(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let pt = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    unsafe {
        match msg {
            WM_PAINT => {
                let painted = ACTIVE.with(|slot| {
                    let Ok(state) = slot.try_borrow() else {
                        return false;
                    };
                    if let Some(s) = state.as_ref().filter(|s| s.hwnd == hwnd) {
                        panel::paint(hwnd, s);
                        true
                    } else {
                        false
                    }
                });
                if !painted {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
            }
            WM_ERASEBKGND => return 1,
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => return panel::edit_color(wp as HDC, lp as HWND),
            WM_COMMAND if matches!(wp & 0xffff, 71 | 72) => {
                if wp >> 16 == EN_KILLFOCUS as usize {
                    PostMessageW(hwnd, TRIM, 0, 0);
                }
                if matches!((wp >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) {
                    panel::invalidate_field(hwnd, (wp & 0xffff) as i32);
                }
            }
            WM_DPICHANGED if lp != 0 => {
                let r = panel::resize(*(lp as *const RECT), wp as u16 as i32);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOCOPYBITS | SWP_NOREDRAW,
                );
                refresh(hwnd);
                panel::present(hwnd);
            }
            WM_MOUSEMOVE | 0x02a3 => {
                let hover = if msg == WM_MOUSEMOVE {
                    panel::hit(hwnd, pt)
                } else {
                    None
                };
                if let Some(old) = change(hwnd, |s| std::mem::replace(&mut s.hover, hover))
                    && old != hover
                {
                    if old.is_none() && hover.is_some() {
                        TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        });
                    }
                    panel::invalidate_buttons(hwnd, [old, hover]);
                }
            }
            WM_LBUTTONDOWN => {
                SetFocus(hwnd);
                let button = panel::hit(hwnd, pt);
                if button == Some(Button::Drag) {
                    act(hwnd, Button::Drag);
                } else if let Some(b) = button
                    && change(hwnd, |s| {
                        s.pressed = s.enabled(b).then_some(b);
                        s.pressed.is_some()
                    }) == Some(true)
                {
                    SetCapture(hwnd);
                    panel::invalidate_buttons(hwnd, [button]);
                }
            }
            WM_LBUTTONUP => {
                let prior = change(hwnd, |s| s.pressed.take()).flatten();
                panel::invalidate_buttons(hwnd, [prior]);
                let owned = GetCapture() == hwnd;
                if owned {
                    ReleaseCapture();
                }
                if owned
                    && let Some(b) = prior
                    && panel::hit(hwnd, pt) == Some(b)
                {
                    act(hwnd, b);
                }
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                let prior = change(hwnd, |s| s.pressed.take()).flatten();
                panel::invalidate_buttons(hwnd, [prior]);
            }
            WM_TIMER if wp == FRAME => capture(hwnd),
            READY => ready(hwnd),
            ADJUST_DONE if change(hwnd, |s| s.adjusting) == Some(true) => act(hwnd, Button::Adjust),
            TRIM => trim(hwnd),
            WM_DISPLAYCHANGE => {
                change(hwnd, |s| {
                    s.pause();
                    s.status = "显示器配置已变化，请调整选区".into();
                });
                refresh(hwnd);
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
            }
            WM_DESTROY => {
                KillTimer(hwnd, FRAME);
                panel::release_inputs(hwnd);
                let state = ACTIVE.with_borrow_mut(|slot| slot.take_if(|s| s.hwnd == hwnd));
                if let Some(mut s) = state {
                    s.pause();
                    if IsWindow(s.overlay) != 0 {
                        DestroyWindow(s.overlay);
                    }
                }
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}

pub(crate) fn activate() -> bool {
    let Some(hwnd) = ACTIVE.with_borrow(|slot| slot.as_ref().map(|s| s.hwnd)) else {
        return false;
    };
    unsafe {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        panel::present(hwnd);
        SetForegroundWindow(hwnd);
    }
    true
}

fn open(area: Area, source: HWND, skip_history: bool) -> Result<(), &'static str> {
    if area.w < 80 || area.h < 80 {
        return Err("长截图选区至少需要 80 × 80 像素");
    }
    if !placement::on_display(area) {
        return Err("长截图选区需要位于同一块屏幕内");
    }
    let host = crate::STATE.with_borrow(|s| s.icon.hWnd);
    unsafe {
        let dpi = GetDpiForWindow(source).max(96) as i32;
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as _,
            ..Default::default()
        };
        if GetMonitorInfoW(MonitorFromWindow(source, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
            return Err("无法读取显示区域");
        }
        let r = mi.rcWork;
        let (w, h, gap) = panel::size(r, dpi);
        let right = (r.right - w).max(r.left);
        let bottom = (r.bottom - h).max(r.top);
        let (x, y) = [
            (area.x + area.w + gap, area.y),
            (area.x - w - gap, area.y),
            (area.x, area.y + area.h + gap),
            (area.x, area.y - h - gap),
        ]
        .into_iter()
        .find(|(x, y)| *x >= r.left && *x <= right && *y >= r.top && *y <= bottom)
        .unwrap_or(((right - gap).max(r.left), area.y.clamp(r.top, bottom)));
        let instance = GetModuleHandleW(null_mut());
        RegisterClassW(&WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(callback),
            lpszClassName: CLASS_NAME,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS_NAME,
            wide(tr("Highlighter 长截图")).as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
            x,
            y,
            w,
            h,
            host,
            null_mut(),
            instance,
            null_mut(),
        );
        if hwnd.is_null() {
            return Err("无法打开长截图");
        }
        let init = || {
            if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 {
                return None;
            }
            let theme = platform_win::appearance::ToolbarTheme::load();
            let radius = if theme.tones.high_contrast() {
                0
            } else {
                theme.radius
            };
            crate::chrome::frame::instant(hwnd);
            let region = !crate::chrome::frame::compose(hwnd, radius) && radius > 0;
            if !panel::create_inputs(hwnd, region, theme) {
                return None;
            }
            let link = worker::start(hwnd)?;
            let overlay = overlay::create(hwnd, area)?;
            Some(State {
                hwnd,
                theme,
                region,
                // The selection window closes before scrolling starts.
                // Keep the same desktop visible until the last sample.
                hidden_home: CANVASES.with_borrow_mut(|all| {
                    all.get_mut(&source)?.editor.hidden_home.take()
                }),
                overlay,
                link,
                source: None,
                preparing: None,
                adjusted: false,
                running: false,
                skip_history,
                horizontal: crate::preferences::get("LongCaptureHorizontal") == Some(1),
                adjusting: false,
                busy: false,
                sampling: false,
                hover: None,
                pressed: None,
                status: "准备就绪".into(),
                confidence: 0,
                count: 0,
                revision: drafts::next_id(),
                width: 0,
                height: 0,
                preview: None,
                seam: None,
                copy_start: None,
            })
        };
        let Some(state) = init() else {
            DestroyWindow(hwnd);
            return Err("长截图窗口启动失败，原图已保留");
        };
        ACTIVE.set(Some(state));
        DestroyWindow(source);
        refresh(hwnd);
        ShowWindow(hwnd, SW_SHOWNORMAL);
        panel::present(hwnd);
        SetForegroundWindow(hwnd);
    }
    Ok(())
}

pub(super) fn start(hwnd: HWND) {
    if activate() {
        return;
    }
    let Some((area, marked, skip_history)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let mut a = c.selection;
        a.x += c.screen.x;
        a.y += c.screen.y;
        Some((a, c.editor.marked(), c.editor.skip_history))
    }) else {
        return;
    };
    if marked
        && unsafe {
            MessageBoxW(
                hwnd,
                wide(tr("进入长截图将忽略当前标注，是否继续？")).as_ptr(),
                wide(tr("长截图")).as_ptr(),
                MB_YESNO | MB_ICONQUESTION,
            )
        } != IDYES
    {
        return;
    }
    if let Err(e) = open(area, hwnd, skip_history) {
        update(hwnd, |c| c.editor.status = Some(e));
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
            SetTimer(hwnd, FEEDBACK, 3000, None);
        }
    }
}
