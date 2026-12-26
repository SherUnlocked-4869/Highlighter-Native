//! The bar and click-through outlines belong to the host's UI thread. A single
//! set of physical bounds drives drawing and hit testing. No command polling IPC.
use super::*;
use platform_win::{locale::tr, wide};
use std::cell::RefCell;
use windows_sys::{
    Win32::{
        Foundation::{LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const CLASS: *const u16 = w!("Highlighter.Native.RecordingControls");
const WIDTH: i32 = 610;
const HEIGHT: i32 = 62;
const TIMER: usize = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Mark,
    Pause,
    Stop,
    Mic,
    System,
    Highlight,
    Draw,
    Pointer,
    Tool(ink::Tool),
    Color,
    Weight,
    Undo,
    Clear,
    More,
    Ask,
    Keep,
    Discard,
    Open,
    Close,
}

struct Hud {
    bar: HWND,
    edges: Vec<HWND>,
    bounds: RECT,
    follow: HWND,
    last_frame: Option<[i32; 4]>,
    thickness: i32,
    target: String,
    mic: bool,
    system: bool,
    more: bool,
    drawing: bool,
    style: ink::Style,
    ink_error: bool,
    status: Status,
    space: space::View,
    markers: markers::Summary,
    confirm: bool,
    pressed: Option<Action>,
    expires: Option<Instant>,
}

thread_local! {
    static HUD: RefCell<Option<Hud>> = const { RefCell::new(None) };
}

impl Hud {
    fn actions(&self) -> Vec<(Action, &'static str)> {
        use Action::*;
        match self.status.phase {
            PHASE_STOPPING => vec![],
            PHASE_STARTING => vec![(Stop, "取消录制")],
            PHASE_RECORDING | PHASE_PAUSED if self.confirm => {
                vec![(Keep, "保留录制"), (Discard, "确认丢弃")]
            }
            PHASE_RECORDING | PHASE_PAUSED if self.drawing => vec![
                (Pointer, "↖"),
                (Tool(ink::Tool::Pen), "✎"),
                (Tool(ink::Tool::Rect), "□"),
                (Tool(ink::Tool::Oval), "○"),
                (Tool(ink::Tool::Arrow), "↗"),
                (Color, "●"),
                (Weight, self.style.weight_label()),
                (Undo, "撤销"),
                (Clear, "清空"),
            ],
            PHASE_RECORDING | PHASE_PAUSED if self.more => {
                let rec = recorder();
                let mut buttons = vec![(More, "←")];
                if self.system && self.status.capture_failed & AUDIO_TRACK_SYSTEM == 0 {
                    buttons.push((
                        System,
                        if self.status.application_audio && rec.system_muted.load(Ordering::Acquire) {
                            "恢复应用声"
                        } else if self.status.application_audio {
                            "应用声静音"
                        } else if rec.system_muted.load(Ordering::Acquire) {
                            "恢复系统声"
                        } else {
                            "系统声静音"
                        },
                    ));
                }
                if self.mic && self.status.capture_failed & AUDIO_TRACK_MIC == 0 {
                    buttons.push((
                        Mic,
                        if rec.mic_muted.load(Ordering::Acquire) {
                            "解除静音"
                        } else {
                            "麦克风静音"
                        },
                    ));
                }
                buttons.push((
                    Highlight,
                    if rec.highlight.load(Ordering::Acquire) {
                        "关闭高亮"
                    } else {
                        "鼠标高亮"
                    },
                ));
                if self.follow.is_null() {
                    buttons.push((Draw, "标注"));
                }
                buttons.push((Ask, "丢弃"));
                buttons
            }
            PHASE_RECORDING | PHASE_PAUSED => {
                let mut buttons = Vec::with_capacity(4);
                if self.status.phase == PHASE_RECORDING && self.markers.count < markers::LIMIT {
                    buttons.push((Mark, "标记此刻"));
                }
                if self.status.error_code != ERROR_WINDOW_MINIMIZED {
                    buttons.push((
                        Pause,
                        if self.status.phase == PHASE_PAUSED {
                            "继续"
                        } else {
                            "暂停"
                        },
                    ));
                }
                buttons.extend([(Stop, "完成"), (More, "⋯")]);
                buttons
            }
            PHASE_ERROR => vec![(Open, "录屏工作台"), (Close, "关闭")],
            _ => vec![(Close, "关闭")],
        }
    }

    fn buttons(&self, width: i32, height: i32) -> Vec<(Action, &'static str, RECT)> {
        let px = |v: i32| v * width / WIDTH;
        let mut right = width - px(10);
        self.actions()
            .into_iter()
            .rev()
            .map(|(action, label)| {
                let size = match action {
                    Action::More
                    | Action::Pointer
                    | Action::Tool(_)
                    | Action::Color
                    | Action::Weight => 38,
                    Action::Mark | Action::Highlight | Action::System | Action::Mic => 88,
                    Action::Discard | Action::Keep | Action::Open => 95,
                    Action::Stop if self.status.phase == PHASE_STARTING => 94,
                    _ => 60,
                };
                let r = RECT {
                    left: right - px(size),
                    right,
                    top: height / 5,
                    bottom: height * 4 / 5,
                };
                right = r.left - px(6);
                (action, label, r)
            })
            .collect()
    }

    fn accent(&self) -> u32 {
        match self.status.phase {
            PHASE_RECORDING | PHASE_ERROR => 0xff575e,
            PHASE_PAUSED => 0xffba52,
            _ => 0x77baff,
        }
    }

    fn draw(&self, dc: HDC, area: RECT) {
        let s = &self.status;
        let px = |v: i32| v * area.right / WIDTH;
        let buttons = self.buttons(area.right, area.bottom);
        let end = buttons.last().map_or(area.right, |v| v.2.left) - px(8);
        let label = match s.phase {
            PHASE_STARTING if s.countdown_secs != 0 => {
                format!("{}  {} s", tr("准备中"), s.countdown_secs)
            }
            PHASE_STARTING => tr("准备中").to_owned(),
            PHASE_STOPPING => tr("正在保存录制").to_owned(),
            PHASE_RECORDING | PHASE_PAUSED if self.confirm => tr("丢弃本次录制？").to_owned(),
            PHASE_RECORDING | PHASE_PAUSED => {
                let t = s.elapsed_secs;
                if t < 3600 {
                    format!("{:02}:{:02}", t / 60, t % 60)
                } else {
                    format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
                }
            }
            _ => tr(super::result_label(s.phase)).to_owned(),
        };
        let mut info = vec![tr(if s.phase == PHASE_PAUSED {
            "已暂停"
        } else {
            "录制中"
        })];
        let count;
        if self.markers.count != 0 && !self.more {
            count = format!(
                "{} {}",
                tr(if self.markers.volatile {
                    "标记暂存内存"
                } else if self.markers.count == markers::LIMIT {
                    "标记已满"
                } else {
                    "标记"
                }),
                self.markers.count
            );
            info.insert(0, &count);
        }
        if self.system && recorder().system_muted.load(Ordering::Acquire) {
            info.push(tr(if s.application_audio { "应用声已静音" } else { "系统声已静音" }));
        } else if s.audio_tracks & AUDIO_TRACK_SYSTEM != 0 {
            info.push(tr(if s.application_audio { "应用声音" } else { "系统声音" }));
        }
        if self.mic && recorder().mic_muted.load(Ordering::Acquire) {
            info.push(tr("麦克风已静音"));
        } else if s.audio_tracks & AUDIO_TRACK_MIC != 0 {
            info.push(tr("麦克风"));
        }
        if !self.more {
            info.push(&self.target);
        }
        let info = info.join("  ·  ");
        let detail = if self.confirm {
            tr("丢弃后无法恢复")
        } else if let Some(warning) = s.input_warning().filter(|_| s.active()) {
            tr(warning)
        } else if self.drawing {
            tr("右键退出绘制")
        } else if self.ink_error && self.more {
            tr("无法打开标注层")
        } else if s.error_code == ERROR_WINDOW_MINIMIZED {
            tr("请先还原录制窗口")
        } else if s.error_code != 0 {
            tr(error_key(s.error_code))
        } else if s.audio_warning != 0 {
            tr(s.warning_key())
        } else {
            if matches!(s.phase, PHASE_RECORDING | PHASE_PAUSED) {
                info.as_str()
            } else {
                self.target.as_str()
            }
        };
        unsafe {
            let brush = GetStockObject(DC_BRUSH);
            let old_brush = SelectObject(dc, brush);
            let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
            SetDCBrushColor(dc, color(0x191b20));
            FillRect(dc, &area, brush);
            SetDCBrushColor(dc, color(self.accent()));
            Ellipse(dc, px(12), px(25), px(23), px(36));
            SetBkMode(dc, TRANSPARENT as _);
            let text = |value: &str, mut r: RECT, rgb: u32, size: i32, align: u32| {
                let font = CreateFontW(
                    -px(size),
                    0,
                    0,
                    0,
                    if size >= 14 { 600 } else { 400 },
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as _,
                    0,
                    0,
                    CLEARTYPE_QUALITY as _,
                    0,
                    w!("Microsoft YaHei UI"),
                );
                let old = SelectObject(dc, font);
                SetTextColor(dc, color(rgb));
                DrawTextW(
                    dc,
                    wide(value).as_mut_ptr(),
                    -1,
                    &mut r,
                    DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
                );
                SelectObject(dc, old);
                DeleteObject(font);
            };
            text(
                &label,
                RECT {
                    left: px(33),
                    top: px(5),
                    right: end,
                    bottom: px(33),
                },
                0xf5f7fb,
                if !self.confirm && matches!(s.phase, PHASE_RECORDING | PHASE_PAUSED) {
                    18
                } else {
                    15
                },
                DT_LEFT,
            );
            if s.phase == PHASE_RECORDING && !self.more && !self.drawing && !self.confirm {
                text(
                    &self.space.label(),
                    RECT {
                        left: px(126),
                        top: px(5),
                        right: end,
                        bottom: px(33),
                    },
                    if self.space.warn() { 0xffbe65 } else { 0xb5bdca },
                    12,
                    DT_LEFT,
                );
            }
            text(
                detail,
                RECT {
                    left: px(33),
                    top: px(31),
                    right: end,
                    bottom: px(55),
                },
                if s.capture_failed != 0 { 0xffbe65 } else { 0xb5bdca },
                12,
                DT_LEFT,
            );
            for (action, name, r) in buttons {
                let background = match action {
                    _ if self.pressed == Some(action) => 0x515666,
                    Action::Tool(tool) if tool == self.style.tool => 0x32649a,
                    Action::Ask | Action::Discard => 0xb4313d,
                    Action::System if recorder().system_muted.load(Ordering::Acquire) => 0x90313e,
                    Action::Stop if s.phase != PHASE_STARTING => 0x385884,
                    Action::Mic if recorder().mic_muted.load(Ordering::Acquire) => 0x90313e,
                    _ => 0x2f333c,
                };
                SetDCBrushColor(dc, color(background));
                RoundRect(dc, r.left, r.top, r.right, r.bottom, px(14), px(14));
                let symbol = matches!(
                    action,
                    Action::Pointer | Action::Tool(_) | Action::Color | Action::More
                );
                let foreground = if action == Action::Color {
                    self.style.rgb()
                } else {
                    0xf4f6fa
                };
                text(
                    tr(name),
                    r,
                    foreground,
                    if symbol { 18 } else { 13 },
                    DT_CENTER,
                );
            }
            SelectObject(dc, old_pen);
            SelectObject(dc, old_brush);
        }
    }
}

fn color(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}

fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r);
        HUD.with_borrow(|slot| {
            let Some(hud) = slot.as_ref() else { return };
            if hwnd != hud.bar {
                SetDCBrushColor(dc, color(hud.accent()));
                FillRect(dc, &r, GetStockObject(DC_BRUSH));
                return;
            }
            let mem = CreateCompatibleDC(dc);
            let bitmap = CreateCompatibleBitmap(dc, r.right, r.bottom);
            if !mem.is_null() && !bitmap.is_null() {
                let old = SelectObject(mem, bitmap);
                hud.draw(mem, r);
                BitBlt(dc, 0, 0, r.right, r.bottom, mem, 0, 0, SRCCOPY);
                SelectObject(mem, old);
            } else {
                hud.draw(dc, r);
            }
            DeleteObject(bitmap);
            DeleteDC(mem);
        });
        EndPaint(hwnd, &ps);
    }
}

fn hit(hwnd: HWND, lp: LPARAM, screen: bool) -> Option<Action> {
    let mut p = POINT {
        x: lp as i16 as i32,
        y: (lp >> 16) as i16 as i32,
    };
    let mut area = RECT::default();
    unsafe {
        if screen {
            ScreenToClient(hwnd, &mut p);
        }
        GetClientRect(hwnd, &mut area);
    }
    HUD.with_borrow(|slot| {
        slot.as_ref()?
            .buttons(area.right, area.bottom)
            .into_iter()
            .find_map(|(action, _, r)| {
                (p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom).then_some(action)
            })
    })
}

fn open_output(saved: bool) {
    let owner = crate::STATE.with_borrow(|s| s.icon.hWnd);
    if !owner.is_null() {
        let route = if saved {
            crate::home::OPEN_RECORDED
        } else {
            crate::home::OPEN_RECORDING
        };
        crate::home::open_route(owner, route);
    }
}

pub(super) fn end_ink() {
    let bar = HUD.with_borrow_mut(|s| {
        s.as_mut().map(|h| {
            h.drawing = false;
            h.more = false;
            h.pressed = None;
            h.bar
        })
    });
    ink::pointer();
    if let Some(bar) = bar {
        unsafe {
            InvalidateRect(bar, null_mut(), 0);
        }
    }
}

fn begin_ink(action: Action) {
    let setup = HUD.with_borrow_mut(|slot| {
        let hud = slot.as_mut()?;
        if !hud.follow.is_null() || !matches!(hud.status.phase, PHASE_RECORDING | PHASE_PAUSED) {
            return None;
        }
        match action {
            Action::Tool(tool) => hud.style.tool = tool,
            Action::Color => hud.style.next_color(),
            Action::Weight => hud.style.next_weight(),
            _ => {}
        }
        Some((hud.last_frame?, hud.bar, hud.style))
    });
    if let Some((bounds, bar, style)) = setup {
        let ready = ink::enable(bounds, bar, style);
        HUD.with_borrow_mut(|s| {
            if let Some(h) = s {
                h.drawing = ready;
                h.ink_error = !ready;
            }
        });
    }
}

fn click(action: Action) {
    match action {
        Action::Draw | Action::Tool(_) | Action::Color | Action::Weight => begin_ink(action),
        Action::Pointer => end_ink(),
        Action::Undo => ink::undo(false),
        Action::Clear => ink::undo(true),
        Action::Mark => markers::mark(),
        Action::Pause => toggle_pause(),
        Action::Stop => stop(),
        Action::More => HUD.with_borrow_mut(|slot| {
            if let Some(h) = slot {
                h.more = !h.more;
            }
        }),
        Action::Highlight => {
            recorder().highlight.fetch_xor(true, Ordering::AcqRel);
        }
        Action::Mic | Action::System => {
            let rec = recorder();
            let (mute, after) = if action == Action::Mic {
                (&rec.mic_muted, &rec.mic_after)
            } else {
                (&rec.system_muted, &rec.system_after)
            };
            if mute.load(Ordering::Acquire) {
                after.store(timestamp(), Ordering::Release);
                mute.store(false, Ordering::Release);
            } else {
                mute.store(true, Ordering::Release);
            }
        }
        Action::Ask | Action::Keep => HUD.with_borrow_mut(|slot| {
            if let Some(h) = slot {
                h.confirm = action == Action::Ask;
            }
        }),
        Action::Discard => discard(),
        Action::Close => close(),
        Action::Open => {
            close();
            open_output(false);
        }
    }
}

fn strips([left, top, right, bottom]: [i32; 4], d: i32, m: RECT) -> [RECT; 4] {
    let l = (left - d).max(m.left);
    let t = (top - d).max(m.top);
    let r = (right + d).min(m.right);
    let b = (bottom + d).min(m.bottom);
    [
        RECT {
            left: l,
            top: t,
            right: r,
            bottom: t + d,
        },
        RECT {
            left: l,
            top: b - d,
            right: r,
            bottom: b,
        },
        RECT {
            left: l,
            top: t,
            right: l + d,
            bottom: b,
        },
        RECT {
            left: r - d,
            top: t,
            right: r,
            bottom: b,
        },
    ]
}

// Do not reposition windows inside a RefCell borrow. SetWindowPos can
// synchronously dispatch messages back to our window procedure.
fn follow_target() {
    let Some((target, last, d)) = HUD.with_borrow(|s| {
        s.as_ref()
            .filter(|hud| !hud.follow.is_null())
            .map(|hud| (hud.follow, hud.last_frame, hud.thickness))
    }) else {
        return;
    };
    let frame = if unsafe { IsIconic(target) != 0 || IsWindowVisible(target) == 0 } {
        None
    } else {
        window_frame(target)
    };
    if last == frame {
        return;
    }
    let Some(edges) = HUD.with_borrow_mut(|s| {
        s.as_mut().map(|hud| {
            hud.last_frame = frame;
            hud.edges.clone()
        })
    }) else {
        return;
    };
    if let Some(rect) = frame {
        for (edge, r) in edges.into_iter().zip(strips(
            rect,
            d,
            RECT {
                left: rect[0],
                top: rect[1],
                right: rect[2],
                bottom: rect[3],
            },
        )) {
            show(edge, Some(r));
        }
    } else {
        for edge in edges {
            unsafe {
                ShowWindow(edge, SW_HIDE);
            }
        }
    }
}

fn refresh(hwnd: HWND) {
    let current = status();
    // Piggyback on the bar's existing refresh. Elapsed time and level
    // changes must never cause IPC or a redraw in the home window.
    if HUD.with_borrow(|slot| slot.as_ref().is_some_and(|h| {
        h.bar == hwnd && (h.status.phase, h.status.error_code, h.status.capture_failed)
            != (current.phase, current.error_code, current.capture_failed)
    })) {
        crate::home::notify_recording();
    }
    if matches!(current.phase, PHASE_SAVED | PHASE_PARTIAL) {
        // Opening the editor can pump window messages. Retire the entire HUD
        // (including capture, timer and outlines) before handing off the take.
        if HUD.with_borrow(|slot| slot.as_ref().is_some_and(|h| h.bar == hwnd)) {
            close();
            open_output(current.error_code != ERROR_INDEX);
        }
        return;
    }
    if current.active() {
        follow_target();
    }
    let mut finish = false;
    let mut expired = false;
    let mut edges = Vec::new();
    let mut changed = false;
    HUD.with_borrow_mut(|slot| {
        let Some(hud) = slot.as_mut().filter(|h| h.bar == hwnd) else {
            return;
        };
        let now = Instant::now();
        if !current.active() && hud.expires.is_none() {
            finish = true;
            edges = std::mem::take(&mut hud.edges);
            let secs = match current.phase {
                PHASE_CANCELLED | PHASE_DISCARDED => 2,
                _ => 15,
            };
            hud.expires = Some(now + Duration::from_secs(secs));
        }
        expired = hud.expires.is_some_and(|until| now >= until);
        if hud.status.phase != current.phase {
            hud.confirm = false;
            hud.more = false;
            hud.drawing = false;
            hud.pressed = None;
            if !finish {
                edges.clone_from(&hud.edges);
            }
        }
        let marks = markers::summary();
        let space = if current.phase == PHASE_RECORDING {
            space::view()
        } else {
            space::View::default()
        };
        changed = hud.status != current || hud.markers != marks || hud.space != space;
        hud.space = space;
        hud.markers = marks;
        hud.status = current.clone();
    });
    if finish || current.phase == PHASE_STOPPING {
        ink::close();
    } else if changed && !HUD.with_borrow(|s| s.as_ref().is_some_and(|h| h.drawing)) {
        ink::pointer();
    }
    for edge in edges {
        unsafe {
            if finish {
                DestroyWindow(edge);
            } else {
                InvalidateRect(edge, null_mut(), 0);
            }
        }
    }
    if expired {
        close();
    } else if changed {
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let bar = HUD.with_borrow(|slot| slot.as_ref().is_some_and(|h| h.bar == hwnd));
    unsafe {
        match msg {
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                paint(hwnd);
                return 0;
            }
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as _,
            WM_CLOSE => {
                if bar && !status().active() {
                    close();
                }
                return 0;
            }
            WM_NCHITTEST if !bar => return HTTRANSPARENT as _,
            WM_NCHITTEST => {
                return if hit(hwnd, lp, true).is_some() {
                    HTCLIENT
                } else {
                    HTCAPTION
                } as _;
            }
            WM_NCLBUTTONDBLCLK | WM_NCRBUTTONDOWN => return 0,
            WM_TIMER if bar && wp == TIMER => {
                refresh(hwnd);
                return 0;
            }
            WM_LBUTTONDOWN if bar => {
                let action = hit(hwnd, lp, false);
                if action.is_some() {
                    SetCapture(hwnd);
                    HUD.with_borrow_mut(|s| {
                        if let Some(h) = s {
                            h.pressed = action;
                        }
                    });
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                return 0;
            }
            WM_CAPTURECHANGED | WM_LBUTTONUP if bar => {
                let pressed = HUD.with_borrow_mut(|s| s.as_mut().and_then(|h| h.pressed.take()));
                if msg == WM_LBUTTONUP {
                    ReleaseCapture();
                    if let Some(action) = pressed
                        && hit(hwnd, lp, false) == Some(action)
                    {
                        click(action);
                    }
                }
                if IsWindow(hwnd) != 0 {
                    InvalidateRect(hwnd, null_mut(), 0);
                    refresh(hwnd);
                }
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

pub(crate) fn close() {
    ink::close();
    if let Some(hud) = HUD.with_borrow_mut(Option::take) {
        unsafe {
            KillTimer(hud.bar, TIMER);
            for edge in hud.edges {
                DestroyWindow(edge);
            }
            DestroyWindow(hud.bar);
        }
    }
}

fn show(hwnd: HWND, bounds: Option<RECT>) -> bool {
    let mut flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
    if bounds.is_none() {
        flags |= SWP_NOMOVE | SWP_NOSIZE;
    }
    let r = bounds.unwrap_or_default();
    unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            flags,
        ) != 0
            && IsWindowVisible(hwnd) != 0
    }
}

pub(super) fn reveal() -> bool {
    let Some((bar, bounds, edges)) =
        HUD.with_borrow(|s| s.as_ref().map(|h| (h.bar, h.bounds, h.edges.clone())))
    else {
        return false;
    };
    for edge in edges {
        if !show(edge, None) {
            return false;
        }
    }
    show(bar, Some(bounds))
}

fn create(r: RECT, edge: bool, outside: bool) -> Option<HWND> {
    unsafe {
        let style = WS_EX_NOACTIVATE
            | WS_EX_TOOLWINDOW
            | WS_EX_TOPMOST
            | if edge {
                WS_EX_LAYERED | WS_EX_TRANSPARENT
            } else {
                0
            };
        let hwnd = CreateWindowExW(
            style,
            CLASS,
            wide(tr("Highlighter · 录屏控制")).as_ptr(),
            WS_POPUP,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null_mut()),
            null_mut(),
        );
        if hwnd.is_null() {
            return None;
        }
        if (edge && SetLayeredWindowAttributes(hwnd, 0, 246, LWA_ALPHA) == 0)
            || (SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 && !outside)
        {
            DestroyWindow(hwnd);
            return None;
        }
        Some(hwnd)
    }
}

pub(super) fn open(target: &RunTarget, settings: &RecordingSettings) -> bool {
    close();
    let (rect, follow, name) = match target {
        RunTarget::Display { rect, .. } => (*rect, null_mut(), tr("全屏录制").to_owned()),
        RunTarget::Region { target, plan, .. } => {
            let [x, y, ..] = target.selection;
            (
                [x, y, x + plan.width as i32, y + plan.height as i32],
                null_mut(),
                tr("区域录制").to_owned(),
            )
        }
        RunTarget::Window { target } => {
            let Some(r) = window_frame(target.hwnd as HWND) else {
                return false;
            };
            (r, target.hwnd as HWND, window_text(target.hwnd as HWND))
        }
    };
    let [left, top, right, bottom] = rect;
    let selected = RECT {
        left,
        top,
        right,
        bottom,
    };
    let monitor = unsafe { MonitorFromRect(&selected, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return false;
    }
    let area = info.rcWork;
    let mut dpi = 96;
    let mut dy = 96;
    unsafe {
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: GetModuleHandleW(null_mut()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: CLASS,
            ..Default::default()
        });
    }
    let px = |n: i32| (n * dpi.clamp(96, 480) as i32 + 48) / 96;
    let width = px(WIDTH).min(area.right - area.left);
    let height = width * HEIGHT / WIDTH;
    if width < 250 || height > area.bottom - area.top {
        return false;
    }
    let gap = px(10);
    let x = (left + (right - left - width) / 2).clamp(area.left, area.right - width);
    let y = if bottom + gap + height <= area.bottom {
        bottom + gap
    } else if top - gap - height >= area.top {
        top - gap - height
    } else {
        area.top + gap
    }
    .clamp(area.top, area.bottom - height);
    let bounds = RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    };
    // A draggable bar can enter the crop at any point. Always require exclusion.
    let Some(bar) = create(bounds, false, false) else {
        return false;
    };
    let mut edges = Vec::new();
    let d = px(2);
    {
        let m = if follow.is_null() {
            info.rcMonitor
        } else {
            selected
        };
        for line in strips(rect, d, m) {
            let outside = !follow.is_null()
                || line.right <= left
                || line.left >= right
                || line.bottom <= top
                || line.top >= bottom;
            if let Some(edge) = create(line, true, outside) {
                edges.push(edge);
            } else {
                unsafe {
                    for edge in edges {
                        DestroyWindow(edge);
                    }
                    DestroyWindow(bar);
                }
                return false;
            }
        }
    }
    unsafe {
        let radius = px(22);
        let shape = CreateRoundRectRgn(0, 0, width + 1, height + 1, radius, radius);
        if !shape.is_null() && SetWindowRgn(bar, shape, 0) == 0 {
            DeleteObject(shape);
        }
    }
    HUD.replace(Some(Hud {
        bar,
        edges,
        bounds,
        follow,
        last_frame: Some(rect),
        thickness: d,
        target: format!(
            "{} FPS  ·  {}  ·  {} × {}",
            settings.frame_rate,
            name,
            right - left,
            bottom - top
        ),
        mic: settings.audio_microphone,
        system: settings.audio_system,
        more: false,
        drawing: false,
        style: ink::Style::default(),
        ink_error: false,
        status: status(),
        space: space::View::default(),
        markers: Default::default(),
        confirm: false,
        pressed: None,
        expires: None,
    }));
    if !reveal() || unsafe { SetTimer(bar, TIMER, 125, None) } == 0 {
        close();
        return false;
    }
    unsafe {
        UpdateWindow(bar);
    }
    crate::home::notify_recording();
    true
}
