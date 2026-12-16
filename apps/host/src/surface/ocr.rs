//! One on-demand Windows OCR job. The host receives only a wake-up message.
//! Text and geometry stay in the process and are bound to the original pin.
use super::*;
use std::sync::mpsc::{self, Receiver};
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

pub(crate) const READY: u32 = WM_APP + 49;
const ERROR: &str = "识字失败，原图已保留";
const BUTTONS: [(Action, &str, i32); 3] = [
    (Action::CopyText, "复制全部", 84),
    (Action::PlainText, "纯文本", 68),
    (Action::HideText, "隐藏", 48),
];
struct ResultText {
    text: String,
    lines: Vec<(Area, Vec<u16>)>,
}
type Answer = Result<ResultText, &'static str>;
struct Job {
    pin: HWND,
    id: u64,
    reply: Receiver<Answer>,
}
thread_local! {static JOB:RefCell<Option<Job>>=const {RefCell::new(None)};}

#[derive(Default)]
pub(super) struct View {
    result: Option<ResultText>,
    visible: bool,
    plain: HWND,
    loading: bool,
}

impl View {
    pub(super) fn ready(&self) -> bool {
        self.result.is_some()
    }
    pub(super) fn button(&self, screen: Area, (x, y): Pt) -> Option<Action> {
        if !self.visible || !self.ready() || !(0..30).contains(&y) {
            return None;
        }
        let mut left = 0;
        for (action, _, w) in BUTTONS {
            if left + w > screen.w {
                break;
            }
            if (left..left + w).contains(&x) {
                return Some(action);
            }
            left += w;
        }
        None
    }

    pub(super) fn paint(&self, dc: HDC, screen: Area, source: Area) {
        if !self.visible && !self.loading {
            return;
        }
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            dib::select_caption_font(dc);
            SetBkMode(dc, TRANSPARENT as _);
            if self.loading {
                SetBkMode(dc, OPAQUE as _);
                SetBkColor(dc, 0x302118);
                SetTextColor(dc, 0xffffff);
                TextOutW(dc, 4, 4, w!("正在识字…"), 5);
            } else if let Some(result) = &self.result {
                let scale =
                    |v: i32, src: i32, dst: i32| (v as i64 * dst as i64 / src.max(1) as i64) as i32;
                if self.plain.is_null() {
                    SetDCBrushColor(dc, 0xfff3e4);
                    SetTextColor(dc, 0x582d15);
                    for (a, text) in &result.lines {
                        let mut r = RECT {
                            left: scale(a.x, source.w, screen.w),
                            top: scale(a.y, source.h, screen.h),
                            right: scale(a.x + a.w, source.w, screen.w),
                            bottom: scale(a.y + a.h, source.h, screen.h),
                        };
                        if r.bottom - r.top < 8 {
                            continue;
                        }
                        FillRect(dc, &r, GetStockObject(DC_BRUSH));
                        // DrawTextW only modifies text with DT_MODIFYSTRING, which we never use.
                        DrawTextW(
                            dc,
                            text.as_ptr().cast_mut(),
                            text.len() as i32,
                            &mut r,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                        );
                    }
                }
                let mut left = 0;
                for (action, label, width) in BUTTONS {
                    if left + width > screen.w {
                        break;
                    }
                    let mut r = RECT {
                        left,
                        top: 0,
                        right: left + width,
                        bottom: 30,
                    };
                    SetDCBrushColor(dc, 0x35271c);
                    FillRect(dc, &r, GetStockObject(DC_BRUSH));
                    SetTextColor(dc, 0xffffff);
                    let label = if action == Action::PlainText && !self.plain.is_null() {
                        "原图"
                    } else {
                        label
                    };
                    DrawTextW(
                        dc,
                        wide(label).as_mut_ptr(),
                        -1,
                        &mut r,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    left += width;
                }
            }
            RestoreDC(dc, saved);
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}

fn recognize(image: Snapshot) -> Answer {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).map_err(|_| ERROR)?;
    }
    let _apartment = Apartment;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| "未找到可用的 Windows OCR 语言")?;
    let (w, h, bytes) = image.frame();
    if w.max(h) > OcrEngine::MaxImageDimension().map_err(|_| ERROR)? {
        return Err("图片过大，请缩小识字范围");
    }
    let data = DataWriter::new().map_err(|_| ERROR)?;
    let mut row = vec![0; w as usize];
    for line in bytes.chunks_exact(w as usize * 4).rev() {
        for (gray, &[b, g, r, _]) in row.iter_mut().zip(line.as_chunks::<4>().0) {
            *gray = ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b) + 128) >> 8) as u8;
        }
        data.WriteBytes(&row).map_err(|_| ERROR)?;
    }
    drop(image);
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &data.DetachBuffer().map_err(|_| ERROR)?,
        BitmapPixelFormat::Gray8,
        w as i32,
        h as i32,
    )
    .map_err(|_| ERROR)?;
    let result = engine
        .RecognizeAsync(&bitmap)
        .and_then(|op| op.join())
        .map_err(|_| ERROR)?;
    let lines = result.Lines().map_err(|_| ERROR)?;
    let mut out = ResultText {
        text: String::new(),
        lines: Vec::new(),
    };
    for i in 0..lines.Size().map_err(|_| ERROR)? {
        let line = lines.GetAt(i).map_err(|_| ERROR)?;
        let text = line.Text().map_err(|_| ERROR)?.to_string();
        if text.trim().is_empty() {
            continue;
        }
        if !out.text.is_empty() {
            out.text.push_str("\r\n");
        }
        out.text.push_str(&text);
        if out.text.len() > 3 * 32768 || out.lines.len() >= 2048 {
            return Err("文字过多，请缩小识字范围");
        }
        let words = line.Words().map_err(|_| ERROR)?;
        let (mut x, mut y, mut right, mut bottom) = (w as i32, h as i32, 0, 0);
        for j in 0..words.Size().map_err(|_| ERROR)? {
            let r = words
                .GetAt(j)
                .and_then(|word| word.BoundingRect())
                .map_err(|_| ERROR)?;
            x = x.min(r.X.floor() as i32).max(0);
            y = y.min(r.Y.floor() as i32).max(0);
            right = right.max((r.X + r.Width).ceil() as i32).min(w as i32);
            bottom = bottom.max((r.Y + r.Height).ceil() as i32).min(h as i32);
        }
        if x < right && y < bottom {
            out.lines.push((
                Area {
                    x,
                    y,
                    w: right - x,
                    h: bottom - y,
                },
                text.encode_utf16().collect(),
            ));
        }
    }
    if out.text.is_empty() {
        return Err("没有识别到文字，原图已保留");
    }
    if out.text.contains('\0') || out.text.encode_utf16().count() > 32768 {
        return Err("文字过长或格式异常");
    }
    Ok(out)
}

fn notice(hwnd: HWND, text: &'static str) {
    update(hwnd, |c| c.editor.status = Some(text));
    unsafe {
        SetTimer(hwnd, FEEDBACK, 2800, None);
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn start(hwnd: HWND) {
    let Some(id) = pin::interactive_id(hwnd) else {
        return;
    };
    if CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.editor.recognition.ready())) {
        update(hwnd, |c| c.editor.recognition.visible = true);
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
        return;
    }
    complete();
    if JOB.with_borrow(|job| job.is_some()) {
        return notice(hwnd, "正在识别图片，请稍后再试");
    }
    let image = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        (i64::from(c.selection.w) * i64::from(c.selection.h) <= 9_000_000)
            .then(|| Snapshot::render(c))
            .flatten()
    });
    let Some(image) = image else {
        return notice(hwnd, "无法生成识字图片，请将选区缩小到 900 万像素以内");
    };
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) } as usize;
    let (tx, reply) = mpsc::sync_channel(1);
    if std::thread::Builder::new()
        .name("pin-ocr".into())
        .spawn(move || {
            let answer = std::panic::catch_unwind(|| recognize(image)).unwrap_or(Err(ERROR));
            if tx.send(answer).is_ok() {
                unsafe {
                    PostMessageW(owner as HWND, READY, 0, 0);
                }
            }
        })
        .is_err()
    {
        return notice(hwnd, "无法启动本机识字");
    }
    JOB.set(Some(Job {
        pin: hwnd,
        id,
        reply,
    }));
    update(hwnd, |c| {
        c.editor.recognition.loading = true;
        c.editor.status = None;
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(crate) fn complete() {
    let Some((job, result)) = JOB.with_borrow_mut(|slot| {
        let result = slot.as_ref()?.reply.try_recv().ok()?;
        Some((slot.take()?, result))
    }) else {
        return;
    };
    if !CANVASES.with_borrow(|all| {
        all.get(&job.pin)
            .is_some_and(|c| c.pinned && c.editor.pin.id == job.id)
    }) {
        return;
    }
    let mut error = None;
    update(job.pin, |c| {
        let view = &mut c.editor.recognition;
        view.loading = false;
        match result {
            Ok(text) => {
                view.result = Some(text);
                view.visible = true;
            }
            Err(reason) => error = Some(reason),
        }
    });
    if let Some(reason) = error {
        notice(job.pin, reason);
    }
    unsafe {
        InvalidateRect(job.pin, null_mut(), 0);
    }
}

pub(super) fn close_text(hwnd: HWND) {
    let mut edit = null_mut();
    update(hwnd, |c| {
        edit = std::mem::take(&mut c.editor.recognition.plain)
    });
    if !edit.is_null() {
        unsafe {
            DestroyWindow(edit);
        }
    }
}

pub(super) fn resize_text(hwnd: HWND) {
    if let Some((edit, a)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let edit = c.editor.recognition.plain;
        (!edit.is_null()).then_some((edit, c.screen))
    }) {
        unsafe {
            MoveWindow(edit, 0, 30, a.w, (a.h - 30).max(1), 1);
        }
    }
}

pub(super) fn action(hwnd: HWND, action: Action) {
    if !session::foreground(hwnd) || pin::interactive_id(hwnd).is_none() {
        return;
    }
    let Some((text, edit)) = CANVASES.with_borrow(|all| {
        let view = &all.get(&hwnd)?.editor.recognition;
        Some((view.result.as_ref()?.text.clone(), view.plain))
    }) else {
        return;
    };
    match action {
        Action::CopyText => notice(
            hwnd,
            dib::Packed::text(hwnd, &text)
                .err()
                .unwrap_or("已复制识别文字"),
        ),
        Action::HideText => {
            close_text(hwnd);
            update(hwnd, |c| c.editor.recognition.visible = false);
        }
        Action::PlainText if !edit.is_null() => close_text(hwnd),
        Action::PlainText => unsafe {
            let edit = CreateWindowExW(
                0,
                w!("EDIT"),
                wide(&text).as_ptr(),
                WS_CHILD | WS_VSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY) as u32,
                0,
                30,
                1,
                1,
                hwnd,
                null_mut(),
                GetModuleHandleW(null_mut()),
                null_mut(),
            );
            if edit.is_null() {
                return notice(hwnd, "无法打开纯文本视图");
            }
            SendMessageW(
                edit,
                WM_SETFONT,
                GetStockObject(DEFAULT_GUI_FONT) as usize,
                0,
            );
            update(hwnd, |c| {
                c.editor.recognition.visible = true;
                c.editor.recognition.plain = edit;
            });
            resize_text(hwnd);
            ShowWindow(edit, SW_SHOWNOACTIVATE);
        },
        _ => {}
    }
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}
