use super::model::{Action, Anchor, Area, Layout, Target};
use super::watch::Source;
use std::{
    cell::Cell,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            HiDpi::*,
            Input::{KeyboardAndMouse::*, *},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

#[cfg(feature = "overlap-probe")]
#[path = "overlap.rs"]
pub(super) mod overlap;

pub(super) fn screen() -> Option<Area> {
    let r = platform_win::secondary()?;
    Some(Area(r.left, r.top, r.right, r.bottom))
}

pub(super) fn selection_screen(bounds: Area) -> Option<Area> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        let display = MonitorFromPoint(
            POINT {
                x: bounds.0,
                y: bounds.1,
            },
            MONITOR_DEFAULTTONULL,
        );
        if GetMonitorInfoW(display, &mut info) == 0 {
            return None;
        }
    }
    let r = info.rcMonitor;
    let monitor = Area(r.left, r.top, r.right, r.bottom);
    monitor.contains(bounds).then_some(monitor)
}

const MK_LBUTTON: WPARAM = 0x0001;
const MK_SHIFT: WPARAM = 0x0004;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Choice {
    pub action: Action,
    pub private: bool,
}
impl Choice {
    const CANCEL: Self = Self {
        action: Action::Close,
        private: false,
    };

    pub(super) fn released(self, hit: Option<Action>, private: bool) -> Option<Self> {
        if self.private != private || (private && self.action.uses_panel()) {
            return Some(Self::CANCEL);
        }
        (hit == Some(self.action)).then_some(self)
    }
}

#[derive(Clone, Copy)]
struct View {
    layout: Layout,
    hover: Option<Action>,
    pressed: Option<Choice>,
    result: Option<Choice>,
    committed: bool,
    status: Option<&'static str>,
}
impl View {
    fn check_press(&mut self, captured: bool, down: bool, private: bool) {
        self.pressed = self.pressed.filter(|choice| {
            captured && down && self.hover == Some(choice.action) && choice.private == private
        });
    }

    fn update(self, hwnd: HWND) {
        // ReleaseCapture can synchronously send WM_CAPTURECHANGED. Commit the
        // cleared press first so a nested message cannot complete it twice.
        let old = VIEW.replace(self);
        unsafe {
            if old.pressed.is_some() && self.pressed.is_none() && GetCapture() == hwnd {
                ReleaseCapture();
            }
            if old.hover != self.hover || old.pressed != self.pressed {
                InvalidateRect(hwnd, null(), 0);
            }
        }
    }
}

thread_local! {
    static VIEW: Cell<View> = const { Cell::new(View {
        layout: Layout::new(96, false),
        hover: None,
        pressed: None,
        result: None,
        committed: false,
        status: None,
    }) };
}

fn color(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}
// Draw the same 16-unit paths as the copy, search and open buttons.
fn icon(dc: HDC, action: Action, layout: Layout, area: Area, ink: u32) {
    let px = |n| layout.px(n);
    let x = |n: i32| area.0 + px(12) + (px(15) * n + 8) / 16;
    let y = |n: i32| (area.1 + area.3 - px(15)) / 2 + (px(15) * n + 8) / 16;
    unsafe {
        let pen = CreatePen(PS_SOLID, px(1).max(1), color(ink));
        let previous = SelectObject(dc, pen);
        let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
        let stroke = |coords: &[(i32, i32)]| {
            MoveToEx(dc, x(coords[0].0), y(coords[0].1), null_mut());
            for &(a, b) in &coords[1..] {
                LineTo(dc, x(a), y(b));
            }
        };
        match action {
            Action::Copy => {
                RoundRect(dc, x(4), y(0), x(16), y(12), px(4), px(4));
                stroke(&[
                    (3, 4),
                    (1, 4),
                    (0, 5),
                    (0, 14),
                    (1, 15),
                    (10, 15),
                    (11, 14),
                    (11, 13),
                ]);
            }
            Action::Search => {
                Ellipse(dc, x(0), y(0), x(13), y(13));
                stroke(&[(10, 10), (15, 15), (15, 14), (11, 10)]);
            }
            Action::Translate => {
                stroke(&[(0, 3), (10, 3)]);
                stroke(&[(5, 0), (5, 3)]);
                stroke(&[(8, 3), (7, 6), (5, 9), (1, 12)]);
                stroke(&[(2, 5), (4, 8), (7, 10)]);
                stroke(&[(8, 15), (11, 6), (12, 6), (15, 15)]);
                stroke(&[(9, 12), (14, 12)]);
            }
            Action::Explain => {
                stroke(&[
                    (6, 12),
                    (5, 10),
                    (3, 7),
                    (3, 4),
                    (5, 1),
                    (8, 0),
                    (11, 1),
                    (13, 4),
                    (13, 7),
                    (11, 10),
                    (10, 12),
                    (6, 12),
                ]);
                stroke(&[(5, 14), (11, 14)]);
                stroke(&[(7, 15), (9, 15)]);
            }
            Action::Custom(_) => {
                stroke(&[
                    (6, 3),
                    (8, 8),
                    (13, 10),
                    (8, 11),
                    (6, 16),
                    (5, 11),
                    (0, 10),
                    (5, 8),
                    (6, 3),
                ]);
                stroke(&[
                    (12, 0),
                    (13, 3),
                    (16, 4),
                    (13, 5),
                    (12, 8),
                    (11, 5),
                    (8, 4),
                    (11, 3),
                    (12, 0),
                ]);
            }
            Action::Open => {
                stroke(&[(7, 3), (1, 3), (1, 15), (13, 15), (13, 9)]);
                stroke(&[(8, 1), (15, 1), (15, 8)]);
                stroke(&[(15, 1), (6, 10)]);
            }
            Action::SingleLine => {
                stroke(&[(1, 5), (14, 5), (14, 11), (3, 11)]);
                stroke(&[(6, 8), (3, 11), (6, 14)]);
            }
            Action::Lookup => {
                Ellipse(dc, x(0), y(0), x(16), y(16));
                stroke(&[(8, 3), (8, 8), (12, 10)]);
            }
            Action::Collect => {
                RoundRect(dc, x(1), y(2), x(15), y(15), px(3), px(3));
                stroke(&[(5, 8), (11, 8)]);
                stroke(&[(8, 5), (8, 11)]);
            }
            Action::Close => {}
        }
        SelectObject(dc, brush);
        SelectObject(dc, previous);
        DeleteObject(pen);
    }
}

fn draw(hwnd: HWND) -> bool {
    let view = VIEW.get();
    let px = |n| view.layout.px(n);
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut paint);
        if dc.is_null() {
            return false;
        }
        let brush = GetStockObject(DC_BRUSH);
        let old_brush = SelectObject(dc, brush);
        let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let font = CreateFontW(
            -px(12),
            0,
            0,
            0,
            FW_MEDIUM as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            w!("Microsoft YaHei UI"),
        );
        let old_font = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as _);
        let label = |s: &str, Area(left, top, right, bottom): Area, ink| {
            let text = platform_win::wide(s);
            let mut rect = RECT {
                left,
                top,
                right,
                bottom,
            };
            SetTextColor(dc, color(ink));
            let mut flags = DT_CENTER | DT_NOPREFIX;
            if bottom - top > px(42) {
                // Long feedback can wrap in the two-row layout.
                flags |= DT_WORDBREAK;
                let mut measure = rect;
                let h = DrawTextW(dc, text.as_ptr(), -1, &mut measure, flags | DT_CALCRECT);
                rect.top += (bottom - top - h).max(0) / 2;
            } else {
                flags |= DT_SINGLELINE | DT_VCENTER;
            }
            DrawTextW(dc, text.as_ptr(), -1, &mut rect, flags) != 0
        };
        SetDCBrushColor(dc, color(0x202632));
        let mut drawn = FillRect(
            dc,
            &RECT {
                left: 0,
                top: 0,
                right: view.layout.width(),
                bottom: view.layout.height(),
            },
            brush,
        ) != 0;
        if let Some(status) = view.status {
            drawn &= label(
                status,
                Area(px(5), 0, view.layout.width() - px(5), view.layout.height()),
                0xf3f6fb,
            );
        } else {
            SetDCBrushColor(dc, color(0x304946));
            RoundRect(dc, px(6), px(14), px(18), px(26), px(7), px(7));
            SetDCBrushColor(dc, color(0x79dfd0));
            RoundRect(dc, px(9), px(17), px(15), px(23), px(3), px(3));
            let mut previous = None;
            for (action, area, text) in view.layout.buttons() {
                if previous == Some(area.1) {
                    SetDCBrushColor(dc, color(0x465060));
                    let middle = (area.1 + area.3) / 2;
                    FillRect(
                        dc,
                        &RECT {
                            left: area.0 - px(6),
                            right: area.0 - px(5),
                            top: middle - px(7),
                            bottom: middle + px(7),
                        },
                        brush,
                    );
                }
                previous = Some(area.1);
                let hover = view.hover == Some(action);
                let primary = action == Action::Copy;
                let pressed = view.pressed.is_some_and(|p| p.action == action);
                let fill = match (primary, hover, pressed) {
                    (true, true, true) => 0x58b2ab,
                    (true, true, false) => 0x9eece1,
                    (true, _, _) => 0x79dfd0,
                    (false, true, true) => 0x49566a,
                    (false, true, false) => 0x394559,
                    _ => 0x202632,
                };
                SetDCBrushColor(dc, color(fill));
                drawn &= RoundRect(dc, area.0, area.1, area.2, area.3, px(12), px(12)) != 0;
                let ink = if primary { 0x102832 } else { 0xf3f6fb };
                icon(dc, action, view.layout, area, ink);
                drawn &= label(
                    text,
                    Area(area.0 + px(32), area.1, area.2 - px(10), area.3),
                    ink,
                );
            }
        }
        SelectObject(dc, old_font);
        DeleteObject(font);
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
        EndPaint(hwnd, &paint) != 0
            && drawn
            && paint.rcPaint.left < paint.rcPaint.right
            && paint.rcPaint.top < paint.rcPaint.bottom
    }
}

// No posted commands, key injection or automatic copy. Both halves of the
// press must originate from a physical pointing device on the same control.
fn hardware_click() -> bool {
    let mut source = INPUT_MESSAGE_SOURCE::default();
    (unsafe { GetCurrentInputMessageSource(&mut source) != 0 })
        && source.originId == IMO_HARDWARE
        && matches!(
            source.deviceType,
            IMDT_MOUSE | IMDT_TOUCH | IMDT_PEN | IMDT_TOUCHPAD
        )
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as _,
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                draw(hwnd);
            }
            platform_win::selection::DISMISS_TOOLBAR => {
                // A physical release can still be waiting on UIA. Only an
                // actual write/transfer must finish before we hide the HWND.
                let mut view = VIEW.get();
                view.result = Some(Choice::CANCEL);
                view.pressed = None;
                view.update(hwnd);
                if !view.committed || view.status.is_some() {
                    ShowWindow(hwnd, SW_HIDE);
                }
            }
            WM_CLOSE | WM_CANCELMODE | WM_RBUTTONUP | WM_DISPLAYCHANGE | WM_SETTINGCHANGE
            | WM_DPICHANGED => {
                let mut view = VIEW.get();
                view.result = Some(Choice::CANCEL);
                view.pressed = None;
                view.update(hwnd);
                ShowWindow(hwnd, SW_HIDE);
            }
            WM_CAPTURECHANGED
            | WM_POINTERCAPTURECHANGED
            | WM_MOUSELEAVE
            | WM_RBUTTONDOWN
            | WM_MBUTTONDOWN
            | WM_XBUTTONDOWN => {
                let mut view = VIEW.get();
                view.hover = None;
                view.pressed = None;
                view.update(hwnd);
            }
            WM_TIMER if wp == 1 && VIEW.get().pressed.is_some() => {
                // Reuse the existing expiry timer only while a gesture is
                // active. Async state is physical, including swapped buttons.
                let button = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
                    VK_RBUTTON
                } else {
                    VK_LBUTTON
                };
                let mut view = VIEW.get();
                view.check_press(
                    GetCapture() == hwnd,
                    GetAsyncKeyState(button as i32) < 0,
                    GetAsyncKeyState(VK_SHIFT as i32) < 0,
                );
                view.update(hwnd);
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                let mut view = VIEW.get();
                if view.status.is_some() || view.result.is_some() {
                    return 0;
                }
                let hit = view.layout.hit(lp as i16 as i32, (lp >> 16) as i16 as i32);
                view.hover = hit;
                let private = wp & MK_SHIFT != 0;
                let down = wp & MK_LBUTTON != 0;
                let track_leave = || {
                    let mut tracking = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        ..Default::default()
                    };
                    TrackMouseEvent(&mut tracking) != 0
                };
                match msg {
                    WM_MOUSEMOVE => {
                        if !track_leave() {
                            view.pressed = None;
                        } else if view.pressed.is_some() {
                            view.check_press(GetCapture() == hwnd, down, private);
                        }
                    }
                    WM_LBUTTONDOWN
                        if down && hit.is_some() && hardware_click() && track_leave() =>
                    {
                        SetCapture(hwnd);
                        view.pressed = hit
                            .filter(|_| GetCapture() == hwnd)
                            .map(|action| Choice { action, private });
                    }
                    WM_LBUTTONUP if !down && GetCapture() == hwnd && hardware_click() => {
                        if let Some(press) = view.pressed.take() {
                            view.result = press.released(hit, private);
                        }
                    }
                    _ => view.pressed = None,
                }
                view.update(hwnd);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        0
    }
}

pub(super) struct Bar(pub HWND);
impl Drop for Bar {
    fn drop(&mut self) {
        unsafe {
            KillTimer(self.0, 1);
            if VIEW.get().pressed.is_some() && GetCapture() == self.0 {
                ReleaseCapture();
            }
            DestroyWindow(self.0);
        }
    }
}

#[test]
fn interaction_a_interrupted_toolbar_press_cannot_be_rearmed_by_returning() {
    let choice = Choice {
        action: Action::Copy,
        private: true,
    };
    let button = Some(choice.action);
    let mut held = View {
        hover: button,
        pressed: Some(choice),
        ..VIEW.get()
    };
    held.check_press(true, true, true);
    assert!(held.pressed == Some(choice));
    for (hover, captured, down, shift) in [
        (None, true, true, true),
        (Some(Action::Lookup), true, true, true),
        (button, false, true, true),
        (button, true, false, true),
        (button, true, true, false),
    ] {
        let mut view = View { hover, ..held };
        view.check_press(captured, down, shift);
        view.hover = button;
        view.check_press(true, true, true);
        assert!(view.pressed.is_none());
    }
}
impl Bar {
    pub fn show(
        monitor: Area,
        selection: &super::uia::Selection,
        options: usize,
        target: Target,
        connected: bool,
        source: &Source,
    ) -> Option<Self> {
        let bar = Self::prepare_at(
            monitor,
            selection.bounds,
            options,
            connected,
            Some(proc),
            selection.toolbar_anchor(),
        )?;
        (!bar.cancelled() && source.anchored() && target.accepts(Target::current()))
            .then(|| bar.reveal())
    }

    #[cfg(test)]
    pub(super) fn show_owned(monitor: Area, bounds: Area, count: usize) -> Option<Self> {
        let bar = Self::prepare(monitor, bounds, count, false, Some(proc))?;
        unsafe { GetActiveWindow() }.is_null().then(|| bar.reveal())
    }

    fn reveal(self) -> Self {
        unsafe {
            ShowWindow(self.0, SW_SHOWNOACTIVATE);
            UpdateWindow(self.0);
        }
        self
    }

    #[cfg(any(test, feature = "overlap-probe"))]
    fn prepare(
        monitor: Area,
        bounds: Area,
        options: usize,
        connected: bool,
        procedure: WNDPROC,
    ) -> Option<Self> {
        Self::prepare_at(monitor, bounds, options, connected, procedure, None)
    }

    fn prepare_at(
        monitor: Area,
        bounds: Area,
        options: usize,
        connected: bool,
        procedure: WNDPROC,
        anchor: Option<Anchor>,
    ) -> Option<Self> {
        unsafe {
            let handle = MonitorFromPoint(
                POINT {
                    x: bounds.0,
                    y: bounds.1,
                },
                MONITOR_DEFAULTTONULL,
            );
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            let (mut dx, mut dy) = (0, 0);
            if handle.is_null()
                || GetMonitorInfoW(handle, &mut info) == 0
                || GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) < 0
                || !(72..=768).contains(&dx)
            {
                return None;
            }
            let w = info.rcWork;
            let (layout, area) = Layout::new(dx as i32, connected)
                .with_options(options)
                .with_anchor(anchor)
                .fit(Area(w.left, w.top, w.right, w.bottom), bounds)?;
            if !monitor.contains(area) {
                return None;
            }
            let class = WNDCLASSW {
                hInstance: GetModuleHandleW(null()),
                hCursor: LoadCursorW(null_mut(), IDC_HAND),
                lpszClassName: w!("Highlighter.Native.SelectionToolbar"),
                lpfnWndProc: procedure,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return None;
            }
            VIEW.set(View {
                layout,
                ..VIEW.get()
            });
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                class.lpszClassName,
                w!("划词工具"),
                WS_POPUP,
                area.0,
                area.1,
                area.2 - area.0,
                area.3 - area.1,
                null_mut(),
                null_mut(),
                class.hInstance,
                null(),
            );
            if hwnd.is_null() {
                return None;
            }
            let bar = Self(hwnd);
            let region = CreateRoundRectRgn(
                0,
                0,
                layout.width() + 1,
                layout.height() + 1,
                layout.px(18),
                layout.px(18),
            );
            if !region.is_null() && SetWindowRgn(hwnd, region, 0) == 0 {
                DeleteObject(region);
            }
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r) == 0
                || area != Area(r.left, r.top, r.right, r.bottom)
                || selection_screen(bounds) != Some(monitor)
                || SetTimer(hwnd, 1, 80, None) == 0
                || VIEW.get().result.is_some()
            {
                return None;
            }
            Some(bar)
        }
    }

    fn pump(&self) -> Option<u32> {
        unsafe {
            let mut msg = MSG::default();
            if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                return None;
            }
            DispatchMessageW(&msg);
            (IsWindowVisible(self.0) != 0 && GetAsyncKeyState(VK_ESCAPE as i32) >= 0)
                .then_some(msg.message)
        }
    }

    pub fn choose(&self, target: Target, until: Instant, source: &Source) -> Option<Choice> {
        while let Some(message) = self.pump() {
            if Instant::now() >= until
                || !source.live()
                || !target.accepts(Target::current())
                || (message == WM_TIMER
                    && (!source.anchored() || unsafe { GetAsyncKeyState(VK_ESCAPE as i32) < 0 }))
            {
                return None;
            }
            if let Some(action) = VIEW.get().result {
                return Some(action);
            }
        }
        None
    }

    // GetText can block while a replacement hotkey or display change is
    // queued. Check for cancellation before committing, never inside a lock.
    fn cancelled(&self) -> bool {
        let mut msg = MSG::default();
        [
            platform_win::selection::DISMISS_TOOLBAR,
            WM_CLOSE,
            WM_CANCELMODE,
            WM_RBUTTONUP,
            WM_DISPLAYCHANGE,
            WM_SETTINGCHANGE,
            WM_DPICHANGED,
        ]
        .into_iter()
        .any(|id| unsafe { PeekMessageW(&mut msg, self.0, id, id, PM_NOREMOVE) != 0 })
            || VIEW.get().result == Some(Choice::CANCEL)
    }

    pub fn confirm(&self, target: Target, until: Instant, source: &Source) -> bool {
        if self.cancelled()
            || !source.anchored()
            || !target.accepts(Target::current())
            || Instant::now() >= until
            || unsafe { IsWindowVisible(self.0) == 0 || GetAsyncKeyState(VK_ESCAPE as i32) < 0 }
        {
            return false;
        }
        VIEW.set(View {
            committed: true,
            ..VIEW.get()
        });
        true
    }

    pub fn feedback(&self, status: &'static str, target: Target, source: &Source) {
        if self.cancelled()
            || !source.anchored()
            || unsafe { GetForegroundWindow() } as usize != target.window
        {
            return;
        }
        VIEW.set(View {
            status: Some(status),
            ..VIEW.get()
        });
        unsafe {
            InvalidateRect(self.0, null(), 0);
        }
        let until = Instant::now() + Duration::from_millis(650);
        while Instant::now() < until
            && unsafe { GetForegroundWindow() } as usize == target.window
            && self.pump().is_some()
            && source.anchored()
        {}
    }
}
