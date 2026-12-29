use super::model::{Action, Anchor, Area, Layout, Target, units};
use super::watch::Source;
use platform_win::appearance::ToolbarTheme;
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
            Controls::{
                ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TOOLTIPS_CLASSW,
                TTF_SUBCLASS, TTM_ACTIVATE, TTM_ADDTOOLW, TTS_ALWAYSTIP, TTS_NOANIMATE, TTS_NOFADE,
                TTS_NOPREFIX, TTTOOLINFOW, WM_MOUSELEAVE,
            },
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
            if (old.hover != self.hover || old.pressed != self.pressed)
                && self.result.is_none()
                && VIEW.get().hover == self.hover
                && IsWindowVisible(hwnd) != 0
                && !paint::repaint(hwnd, self)
            {
                // Never accept a click on a stale or missing surface.
                ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}

thread_local! {
    // This process owns a single selection. Take one snapshot before layout
    // and reuse it through every hover, press and feedback frame.
    static THEME: ToolbarTheme = ToolbarTheme::load();
    static PREVIEW: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static VIEW: Cell<View> = const { Cell::new(View {
        layout: Layout::new(96, false),
        hover: None,
        pressed: None,
        result: None,
        committed: false,
        status: None,
    }) };
}

#[path = "paint.rs"]
mod paint;

fn draw(hwnd: HWND) -> bool {
    // UpdateLayeredWindow owns the last frame, even after other windows
    // uncover us. Validate WM_PAINT without rasterizing it a second time.
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        BeginPaint(hwnd, &mut paint);
        EndPaint(hwnd, &paint) != 0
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
            WM_SETCURSOR if lp as u16 == HTCLIENT as u16 => {
                let mut cursor = POINT::default();
                let view = VIEW.get();
                let button = view.status.is_none()
                    && view.result.is_none()
                    && GetCursorPos(&mut cursor) != 0
                    && ScreenToClient(hwnd, &mut cursor) != 0
                    && view.layout.hit(cursor.x, cursor.y).is_some();
                SetCursor(LoadCursorW(
                    null_mut(),
                    if button { IDC_HAND } else { IDC_ARROW },
                ));
                return 1;
            }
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
            WM_CLOSE | WM_CANCELMODE | WM_RBUTTONUP | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
            | WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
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

// The popup belongs to the strip, and is destroyed together with its owner.
// Keep the label pointers valid until after DestroyWindow returns.
struct Tooltips {
    hwnd: HWND,
    _labels: Vec<Vec<u16>>,
}

impl Tooltips {
    fn attach(owner: HWND, layout: Layout) -> Option<Self> {
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES,
            });
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                TOOLTIPS_CLASSW,
                null(),
                WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX | TTS_NOANIMATE | TTS_NOFADE,
                0,
                0,
                0,
                0,
                owner,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            if hwnd.is_null() {
                return None;
            }
            let mut labels = Vec::new();
            let hints = layout.conversions().map(|(action, rect, _)| {
                (
                    action,
                    rect,
                    platform_win::locale::pick(
                        "复制换算结果，按住 Shift 标记跳过历史",
                        "Copy conversion. Hold Shift to skip history",
                        "複製換算結果，按住 Shift 標記跳過歷史",
                    ),
                )
            });
            for (index, (_, Area(left, top, right, bottom), label)) in
                layout.buttons().chain(hints).enumerate()
            {
                let mut text = platform_win::wide(label);
                let info = TTTOOLINFOW {
                    cbSize: size_of::<TTTOOLINFOW>() as u32,
                    uFlags: TTF_SUBCLASS,
                    hwnd: owner,
                    uId: index + 1,
                    rect: RECT {
                        left,
                        top,
                        right,
                        bottom,
                    },
                    lpszText: text.as_mut_ptr(),
                    ..Default::default()
                };
                SendMessageW(hwnd, TTM_ADDTOOLW, 0, &info as *const _ as LPARAM);
                labels.push(text);
            }
            Some(Self {
                hwnd,
                _labels: labels,
            })
        }
    }
}

pub(super) struct Bar(pub HWND, Option<Tooltips>);

fn converted_layout(
    layout: Layout,
    work: Area,
    bounds: Area,
    text: &str,
) -> Option<(Layout, Area)> {
    let labels = units::choices(text)?;
    // A wrapped or truncated number must not become a clipboard action.
    let lines = format!("{}\n{}", labels[0].text(), labels[1].text());
    let (measured, widest) = paint::preview(layout, &lines)?;
    if measured.len() != 2 {
        return None;
    }
    layout.with_conversions(work, bounds, labels, widest)
}

impl Drop for Bar {
    fn drop(&mut self) {
        PREVIEW.with_borrow_mut(Vec::clear);
        unsafe {
            KillTimer(self.0, 1);
            if VIEW.get().pressed.is_some() && GetCapture() == self.0 {
                ReleaseCapture();
            }
            DestroyWindow(self.0);
        }
        paint::retire();
    }
}

#[test]
fn ocr_preview_wraps_without_losing_text_or_extending_button_hits() {
    use platform_win::selection::ToolbarSettings;
    for dpi in [96, 120, 144, 192] {
        let base =
            Layout::new(dpi, true).with_options(ToolbarSettings::default().encode() as usize);
        let text = "Sample 中文 01234 🚀 ".repeat(6);
        let (rows, width) = paint::preview(base, &text).unwrap();
        assert!(rows.len() > 1);
        assert_eq!(rows.concat(), text);
        let layout = base.with_preview(rows.len(), width);
        assert_eq!(
            base.buttons().collect::<Vec<_>>(),
            layout.buttons().collect::<Vec<_>>()
        );
        assert!(layout.width() >= width + base.px(63));
        assert_eq!(layout.height(), base.height() + layout.preview_height());
        assert!(
            layout
                .hit(layout.px(55), base.height() + layout.px(8))
                .is_none()
        );
        let work = Area(-1920, -200, 0, 1080);
        let span = Area(-360, -198, -20, -160);
        let bar = layout.position(work, span).unwrap();
        assert!(work.contains(bar) && !crate::intersects(bar, span));
        assert!(paint::preview(base, "").is_none());
        assert!(paint::preview(base, &"a\n".repeat(13)).is_none());
    }
}

#[test]
fn a_guessed_address_cannot_be_opened_directly() {
    use platform_win::selection::ToolbarSettings;
    let config = ToolbarSettings::from_legacy(true, true, 0).encode();
    let direct = Layout::new(96, true).with_options(config as usize);
    let optical = direct.with_preview(1, 260);
    assert!(
        direct
            .buttons()
            .any(|(action, _, _)| action == Action::Open)
    );
    assert!(
        !optical
            .buttons()
            .any(|(action, _, _)| action == Action::Open)
    );
    assert_eq!(optical.buttons().count() + 1, direct.buttons().count());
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
            Some((selection.text.as_str(), selection.is_optical())),
        )
        .or_else(|| {
            PREVIEW.with_borrow_mut(Vec::clear);
            None
        })?;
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
        Self::prepare_at(monitor, bounds, options, connected, procedure, None, None)
    }

    fn prepare_at(
        monitor: Area,
        bounds: Area,
        options: usize,
        connected: bool,
        procedure: WNDPROC,
        anchor: Option<Anchor>,
        content: Option<(&str, bool)>,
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
            let mut layout = Layout::new(dx as i32, connected)
                .with_button_height(THEME.with(|theme| theme.side))
                .with_options(options)
                .with_anchor(anchor);
            if let Some((text, true)) = content {
                let (lines, width) = paint::preview(layout, text)?;
                layout = layout.with_preview(lines.len(), width);
                layout.buttons().next()?;
                PREVIEW.set(lines);
            }
            let work = Area(w.left, w.top, w.right, w.bottom);
            let (layout, area) = layout.fit(work, bounds)?;
            let (layout, area) = content
                .and_then(|(text, _)| converted_layout(layout, work, bounds, text))
                .filter(|(_, area)| monitor.contains(*area))
                .unwrap_or((layout, area));
            if !monitor.contains(area) {
                return None;
            }
            let class = WNDCLASSW {
                hInstance: GetModuleHandleW(null()),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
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
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED,
                class.lpszClassName,
                platform_win::wide(platform_win::locale::tr("划词工具")).as_ptr(),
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
            let bar = Self(hwnd, Tooltips::attach(hwnd, layout));
            // Supply the first per-pixel alpha frame before showing the
            // non-activating popup. A binary window region clips edge pixels.
            if !paint::present(hwnd, VIEW.get()) {
                return None;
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
            WM_MOUSEWHEEL,
            WM_MOUSEHWHEEL,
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

    pub fn hide_for_capture(&self) -> bool {
        unsafe {
            if let Some(tips) = &self.1 {
                SendMessageW(tips.hwnd, TTM_ACTIVATE, 0, 0);
            }
            ShowWindow(self.0, SW_HIDE);
            windows::Win32::Graphics::Dwm::DwmFlush().is_ok()
                && IsWindowVisible(self.0) == 0
                && GetAsyncKeyState(VK_ESCAPE as i32) >= 0
        }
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
            if let Some(tips) = &self.1 {
                SendMessageW(tips.hwnd, TTM_ACTIVATE, 0, 0);
            }
            if !paint::present(self.0, VIEW.get()) {
                return;
            }
        }
        let until = Instant::now() + Duration::from_millis(650);
        while Instant::now() < until
            && unsafe { GetForegroundWindow() } as usize == target.window
            && self.pump().is_some()
            && source.anchored()
        {}
    }
}
