// Two disposable in-process Edit controls. Never send keyboard events to the desktop.
mod paste_guard;
mod selection;
mod seven_segment;
mod uia;
use paste_guard::{Receipt, Source};
use platform_win::{secondary, wide};
use std::{
    ptr::null_mut,
    sync::atomic::{AtomicUsize, Ordering},
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};
use windows::Media::Ocr::OcrResult;
use windows_future::{AsyncStatus, IAsyncOperation};
type Request = IAsyncOperation<OcrResult>;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{DataExchange::*, LibraryLoader::*},
        UI::{Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};
const ITEMS: [&str; 3] = ["Highlighter 01", "副屏 · 中文输入", "A😀e\u{301}"];
const CLASS: *const u16 = w!("Highlighter.Native.PasteLab");
const FLOAT: *const u16 = w!("Highlighter.Native.Float");
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static SELECTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Debug)]
struct Ticket {
    field: usize,
    sequence: u32,
    revision: usize,
}
impl Ticket {
    fn consume(pending: &mut Option<Self>, now: Self) -> bool {
        pending.take() == Some(now)
    }
}

struct LabSync {
    ready: Receiver<()>,
    notify: SyncSender<Request>,
}
fn recognize(sync: Option<LabSync>) -> windows::core::Result<String> {
    use windows::{
        Graphics::Imaging::*, Media::Ocr::OcrEngine, Storage::Streams::*, Win32::System::WinRT::*,
    };
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
    }
    let result = (|| {
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
        let buf = DataWriter::new()?;
        let mut image = vec![255u8; 480 * 100];
        // Fixed seven-segment digits. No captured image is passed to the OCR worker.
        for (digit, segments) in [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d].into_iter().enumerate() {
            for (i, (x, y, w, h)) in [
                (0, 0, 40, 6),
                (34, 0, 6, 35),
                (34, 35, 6, 35),
                (0, 64, 40, 6),
                (0, 35, 6, 35),
                (0, 0, 6, 35),
                (0, 32, 40, 6),
            ]
            .into_iter()
            .enumerate()
            {
                if segments & (1 << i) != 0 {
                    for r in y..y + h {
                        let start = (15 + r) * 480 + 50 + digit * 60 + x;
                        image[start..start + w].fill(0);
                    }
                }
            }
        }
        buf.WriteBytes(&image)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &buf.DetachBuffer()?,
            BitmapPixelFormat::Gray8,
            480,
            100,
        )?;
        let text = engine.RecognizeAsync(&bitmap)?.join()?.Text()?.to_string();
        let digits = seven_segment::read(&image, 480, 100);
        let plain = DataWriter::new()?;
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let bmp = CreateBitmap(480, 100, 1, 1, null_mut());
            let old = SelectObject(dc, bmp);
            PatBlt(dc, 0, 0, 480, 100, WHITENESS);
            let font = CreateFontW(-54, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 0, 0, w!("Arial"));
            let previous = SelectObject(dc, font);
            TextOutW(dc, 45, 14, w!("012345"), 6);
            for (i, byte) in image.iter_mut().enumerate() {
                *byte = GetPixel(dc, (i % 480) as _, (i / 480) as _) as u8;
            }
            SelectObject(dc, previous);
            DeleteObject(font);
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
        }
        plain.WriteBytes(&image)?;
        let sample = SoftwareBitmap::CreateCopyFromBuffer(
            &plain.DetachBuffer()?,
            BitmapPixelFormat::Gray8,
            480,
            100,
        )?;
        let normal = engine.RecognizeAsync(&sample)?.join()?.Text()?;
        if normal.to_string() != "012345" || digits.as_deref() != Some("012345") {
            return Err(windows::core::Error::new(
                windows::core::HRESULT(0x80004005u32 as i32),
                "initial printed or seven-segment OCR mismatch",
            ));
        }
        if let Some(sync) = sync {
            for _ in 0..100 {
                if sync.ready.recv_timeout(Duration::from_secs(5)).is_err() {
                    break;
                }
                let request = engine.RecognizeAsync(&sample)?;
                if sync.notify.send(request.clone()).is_err() {
                    break;
                }
                let text = request.join()?.Text()?;
                if text.to_string() != "012345" {
                    return Err(windows::core::Error::new(
                        windows::core::HRESULT(0x80004005u32 as i32),
                        "plain OCR mismatch",
                    ));
                }
            }
        }
        Ok(format!(
            "seven_segment={} windows_raw={text:?} normal={normal}",
            digits.as_deref().unwrap_or("unreadable")
        ))
    })();
    unsafe {
        RoUninitialize();
    }
    result
}
// Wait only in the non-activating lab, pumping our own messages between checks.
fn next_request(rx: &Receiver<Request>) -> Result<Request, &'static str> {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        unsafe {
            let mut msg = MSG::default();
            while Instant::now() < until && PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0
            {
                if msg.message == WM_QUIT {
                    return Err("window closed");
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        match rx.recv_timeout(Duration::from_millis(4)) {
            Ok(request) => return Ok(request),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("worker disconnected"),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    Err("OCR request timeout")
}
struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { windows::Win32::System::WinRT::RoUninitialize() }
    }
}
fn current() -> Ticket {
    Ticket {
        field: ACTIVE.load(Ordering::Relaxed),
        sequence: unsafe { GetClipboardSequenceNumber() },
        revision: REVISION.load(Ordering::Relaxed),
    }
}
static REVISION: AtomicUsize = AtomicUsize::new(0);
fn deliver(parent: HWND, ticket: &mut Option<Ticket>, index: usize, live: bool) -> bool {
    let now = current();
    let result = if Ticket::consume(ticket, now)
        && let Some(text) = ITEMS.get(index)
    {
        paste_guard::send(parent, now, text, live)
    } else {
        Receipt::Refused
    };
    if live {
        result.show(parent);
    }
    result == Receipt::Confirmed
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        match msg {
            uia::CONTROL if uia::is_target() => return uia::control(hwnd, wp, lp),
            WM_DESTROY => {
                paste_guard::cancel();
                PostQuitMessage(0);
            }
            WM_ACTIVATE if wp & 0xffff == WA_INACTIVE as usize => {
                ACTIVE.store(0, Ordering::Relaxed);
                paste_guard::cancel();
                if SELECTING.load(Ordering::Relaxed) {
                    selection::dismiss(hwnd);
                }
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_CANCELMODE => {
                paste_guard::cancel();
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_COMMAND if (1..=2).contains(&(wp & 0xffff)) => {
                let id = wp & 0xffff;
                if lp == 0 || GetDlgItem(hwnd, id as i32) != lp as HWND {
                    return 0;
                }
                if (wp >> 16) == EN_SETFOCUS as usize && GetFocus() == lp as HWND {
                    paste_guard::cancel();
                    ACTIVE.store(id, Ordering::Relaxed);
                }
                if (wp >> 16) == EN_KILLFOCUS as usize && ACTIVE.load(Ordering::Relaxed) == id {
                    paste_guard::arm(hwnd, Source::List);
                }
                if (wp >> 16) == EN_CHANGE as usize {
                    paste_guard::cancel();
                    REVISION.fetch_add(1, Ordering::Relaxed);
                }
                if SELECTING.load(Ordering::Relaxed)
                    && matches!((wp >> 16) as u32, EN_KILLFOCUS | EN_CHANGE)
                {
                    selection::dismiss(hwnd);
                }
            }
            WM_COMMAND if wp & 0xffff == 3 => {
                let list = GetDlgItem(hwnd, 3);
                if list.is_null() || list != lp as HWND {
                    return 0;
                }
                match (wp >> 16) as u32 {
                    LBN_KILLFOCUS => paste_guard::cancel(),
                    LBN_DBLCLK => {
                        let i = SendMessageW(list, LB_GETCURSEL, 0, 0);
                        if (0..ITEMS.len() as isize).contains(&i) {
                            paste_guard::activate(hwnd, Source::List, i as usize);
                        } else {
                            paste_guard::cancel();
                            Receipt::Refused.show(hwnd);
                        }
                    }
                    _ => {}
                }
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        0
    }
}
unsafe extern "system" fn floating(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as _,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                TextOutW(dc, 10, 6, w!("插入中文样本"), 6);
                EndPaint(hwnd, &ps);
            }
            WM_LBUTTONDOWN => {
                let parent = GetWindow(hwnd, GW_OWNER);
                if paste_guard::arm(parent, Source::Bar) {
                    SetCapture(hwnd);
                    if GetCapture() != hwnd {
                        paste_guard::cancel();
                    }
                }
            }
            WM_CANCELMODE | WM_CAPTURECHANGED => {
                paste_guard::cancel();
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_LBUTTONUP => {
                let parent = GetWindow(hwnd, GW_OWNER);
                let point = POINT {
                    x: lp as i16 as i32,
                    y: (lp >> 16) as i16 as i32,
                };
                let mut bounds = RECT::default();
                if GetCapture() == hwnd
                    && GetClientRect(hwnd, &mut bounds) != 0
                    && PtInRect(&bounds, point) != 0
                {
                    paste_guard::activate(parent, Source::Bar, 1);
                } else {
                    paste_guard::cancel();
                    Receipt::Refused.show(parent);
                }
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                if SELECTING.load(Ordering::Relaxed) {
                    selection::dismiss(parent);
                }
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}
fn next_message(msg: &mut MSG) -> std::io::Result<bool> {
    match unsafe { GetMessageW(msg, null_mut(), 0, 0) } {
        -1 => Err(std::io::Error::last_os_error()),
        0 => Ok(false),
        _ => Ok(true),
    }
}

fn smoke_complete(count: usize, paired: Option<usize>, unchanged: bool) -> bool {
    unchanged && count == 100 && paired.is_none_or(|n| n == count)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    platform_win::initialize()?;
    let s = secondary().ok_or("secondary required")?;
    let overlap = std::env::args_os().any(|v| v == "--overlap");
    if overlap
        && std::env::args_os().any(|v| v == "--uia" || v == "--uia-target" || v == "--selection")
    {
        return Err("OCR overlap cannot be combined with a selection probe".into());
    }
    if std::env::args_os().nth(1).is_some_and(|v| v == "--uia") {
        return uia::probe();
    }
    let target = uia::target_mode();
    let selecting = target || std::env::args_os().any(|v| v == "--selection");
    SELECTING.store(selecting, Ordering::Relaxed);
    let smoke = overlap || std::env::args_os().any(|v| v == "--smoke");
    let _runtime = if overlap {
        use windows::Win32::System::WinRT::*;
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Some(Runtime)
    } else {
        None
    };
    let x = (s.left + s.right) / 2 - 250;
    let y = (s.top + s.bottom) / 2 - 180;
    if x < s.left || y < s.top {
        return Err("secondary too small".into());
    }
    unsafe {
        let inst = GetModuleHandleW(null_mut());
        let wc = WNDCLASSW {
            lpszClassName: CLASS,
            hInstance: inst,
            lpfnWndProc: Some(proc),
            hbrBackground: (COLOR_WINDOW + 1) as _,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let parent = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            w!("Highlighter · 选择目标后双击样本"),
            WS_CAPTION | WS_SYSMENU,
            x,
            y,
            500,
            360,
            null_mut(),
            null_mut(),
            inst,
            null_mut(),
        );
        if parent.is_null() {
            return Err("parent".into());
        }
        for id in [1, 2] {
            let field = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                w!("EDIT"),
                w!(""),
                WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32,
                18,
                id * 54 - 38,
                440,
                42,
                parent,
                id as _,
                inst,
                null_mut(),
            );
            if field.is_null() {
                return Err("edit".into());
            }
        }
        let list = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            w!("LISTBOX"),
            w!(""),
            WS_CHILD | WS_VISIBLE | LBS_NOTIFY as u32,
            18,
            134,
            440,
            118,
            parent,
            3 as _,
            inst,
            null_mut(),
        );
        if list.is_null() {
            return Err("list".into());
        }
        for item in ITEMS {
            SendMessageW(list, LB_ADDSTRING, 0, wide(item).as_ptr() as _);
        }
        RegisterClassW(&WNDCLASSW {
            lpszClassName: FLOAT,
            lpfnWndProc: Some(floating),
            ..wc
        });
        let bar = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            FLOAT,
            w!("插入中文样本"),
            WS_POPUP | WS_BORDER,
            x + 280,
            y + 298,
            150,
            36,
            parent,
            null_mut(),
            inst,
            null_mut(),
        );
        if bar.is_null() {
            return Err("bar".into());
        }
        SetWindowLongPtrW(parent, GWLP_USERDATA, bar as isize);
        let before = GetForegroundWindow();
        ShowWindow(parent, SW_SHOWNOACTIVATE);
        if !selecting {
            ShowWindow(bar, SW_SHOWNOACTIVATE);
        }
        UpdateWindow(parent);
        if target {
            let mut msg = MSG::default();
            // A crashed controller must not leave a test window behind.
            if SetTimer(parent, 1, 45000, None) == 0 {
                return Err("target watchdog".into());
            }
            while next_message(&mut msg)? {
                if msg.hwnd == parent && msg.message == WM_TIMER && msg.wParam == 1 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            DestroyWindow(parent);
            return Ok(());
        }
        if selecting && smoke {
            let result = selection::probe(parent, bar);
            DestroyWindow(parent);
            result?;
            return Ok(());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let (start, ready) = mpsc::sync_channel(1);
        let (finished, result) = mpsc::sync_channel(1);
        let _worker = std::thread::spawn(move || {
            let _ = finished.send(recognize(overlap.then_some(LabSync { ready, notify: tx })));
        });
        let complete = if smoke {
            let mut unchanged = GetForegroundWindow() == before;
            let mut count = 0;
            let mut chars = [0u16; 128];
            let mut paired = 0;
            if overlap {
                println!("iteration,delivery_us,ocr_inflight_after_readback");
            }
            for i in 0..100 {
                let id = i % 2 + 1;
                let dest = GetDlgItem(parent, id);
                ACTIVE.store(id as _, Ordering::Relaxed);
                SetWindowTextW(dest, w!(""));
                let other = GetDlgItem(parent, 3 - id);
                SetWindowTextW(other, w!("sentinel"));
                let request = if overlap {
                    start.try_send(())?;
                    Some(next_request(&rx)?)
                } else {
                    None
                };
                let started = Instant::now();
                let index = i as usize % ITEMS.len();
                let mut ticket = Some(current());
                if !deliver(parent, &mut ticket, index, false)
                    || deliver(parent, &mut ticket, index, false)
                {
                    return Err("delivery cancelled".into());
                }
                let n = GetWindowTextW(dest, chars.as_mut_ptr(), 128);
                if String::from_utf16_lossy(&chars[..n as usize]) != ITEMS[index] {
                    return Err("mismatch".into());
                }
                let elapsed = started.elapsed().as_micros();
                if let Some(request) = request {
                    let running = request.Status()? == AsyncStatus::Started;
                    paired += usize::from(running);
                    println!("{i},{elapsed},{}", u8::from(running));
                }
                let previous = current();
                let changed = Ticket {
                    sequence: previous.sequence.wrapping_sub(1),
                    ..previous
                };
                if deliver(parent, &mut Some(changed), index, false) {
                    return Err("changed sequence accepted".into());
                }
                SetWindowTextW(dest, w!("edited"));
                if deliver(parent, &mut Some(previous), index, false) {
                    return Err("edited target accepted".into());
                }
                let stale = current();
                ACTIVE.store((3 - id) as _, Ordering::Relaxed);
                if deliver(parent, &mut Some(stale), index, false) {
                    return Err("target changed".into());
                }
                let n = GetWindowTextW(other, chars.as_mut_ptr(), 128);
                if String::from_utf16_lossy(&chars[..n as usize]) != "sentinel" {
                    return Err("other edit changed".into());
                }
                unchanged &= GetForegroundWindow() == before;
                count += 1;
            }
            DestroyWindow(parent);
            if overlap {
                println!("overlap={paired}/{count}");
            }
            println!("matches={count} stale_cancelled={count} foreground_unchanged={unchanged}");
            smoke_complete(count, overlap.then_some(paired), unchanged)
        } else {
            let mut msg = MSG::default();
            while next_message(&mut msg)? {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if selecting
                    && matches!(msg.message, WM_LBUTTONUP | WM_KEYUP)
                    && msg.hwnd == GetDlgItem(parent, ACTIVE.load(Ordering::Relaxed) as _)
                    && GetFocus() == msg.hwnd
                    && GetForegroundWindow() == parent
                {
                    selection::offer(parent, bar);
                }
            }
            true
        };
        // A blocked final WinRT operation must not hold this disposable
        // process open indefinitely after the last window has closed.
        let text = result
            .recv_timeout(Duration::from_secs(5))
            .map_err(|err| match err {
                mpsc::RecvTimeoutError::Disconnected => "OCR worker disconnected",
                mpsc::RecvTimeoutError::Timeout => "OCR shutdown timeout",
            })??;
        println!("ocr_result={text:?}");
        if !complete {
            return Err("incomplete delivery, foreground change or missing OCR overlap".into());
        }
    }
    Ok(())
}

#[test]
fn stale_or_duplicate() {
    let t = Ticket {
        field: 1,
        sequence: 20,
        revision: 1,
    };
    let mut p = Some(t);
    assert!(Ticket::consume(&mut p, t));
    assert!(!Ticket::consume(&mut p, t));
    for other in [
        Ticket { field: 2, ..t },
        Ticket { sequence: 21, ..t },
        Ticket { revision: 2, ..t },
    ] {
        assert!(!Ticket::consume(&mut Some(t), other))
    }
}
