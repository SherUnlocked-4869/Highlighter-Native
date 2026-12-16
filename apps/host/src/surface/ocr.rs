//! One on-demand Windows OCR job. The host receives only a wake-up message.
//! Geometry stays bound to the pin. Its optional review child receives text only.
use super::*;
use std::sync::mpsc::{self, Receiver};
mod overlay;
mod paragraphs;
mod review;
mod translate;
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

pub(crate) const READY: u32 = WM_APP + 49;
const ERROR: &str = "识字失败，原图已保留";
struct ResultText {
    text: String,
    lines: Vec<(Area, Vec<u16>)>,
}
type Answer = Result<ResultText, &'static str>;
struct Job {
    pin: HWND,
    id: u64,
    reply: Receiver<Answer>,
    translate: bool,
}
thread_local! {static JOB:RefCell<Option<Job>>=const {RefCell::new(None)};}

#[derive(Default)]
pub(super) struct View {
    result: Option<ResultText>,
    translated: Option<paragraphs::Translation>,
    show_translation: bool,
    translating: bool,
    progress: Option<(usize, usize)>,
    review: Option<review::Session>,
    visible: bool,
    plain: HWND,
    loading: bool,
}

impl View {
    pub(super) fn ready(&self) -> bool {
        self.result.is_some()
    }
    fn displayed(&self) -> Option<&str> {
        if let Some(translation) = &self.translated {
            return Some(if self.show_translation {
                &translation.text
            } else {
                &translation.original
            });
        }
        Some(&self.result.as_ref()?.text)
    }
    pub(super) fn switch_label(&self) -> Option<(Action, &'static str)> {
        self.translated.as_ref()?;
        Some(if self.show_translation {
            (Action::Ocr, "查看原文")
        } else {
            (Action::Translate, "查看译文")
        })
    }
    fn buttons(&self, width: i32) -> [(Action, &'static str, i32); 4] {
        if self.translated.is_none() && !self.translating {
            // Preserve the original OCR controls and their click targets.
            return [
                (Action::CopyText, "复制全部", 84),
                (
                    Action::PlainText,
                    if self.plain.is_null() {
                        "纯文本"
                    } else {
                        "原图"
                    },
                    68,
                ),
                (Action::HideText, "隐藏", 48),
                (Action::Translate, "翻译", 52),
            ];
        }
        let (switch, label) = self.switch_label().unwrap_or((
            Action::Translate,
            if self.translating {
                "正在翻译…"
            } else {
                "翻译"
            },
        ));
        let compact = width < 324;
        let label = if !compact {
            label
        } else if self.translating {
            "翻译中"
        } else if self.show_translation {
            "原文"
        } else if self.translated.is_some() {
            "译文"
        } else {
            "翻译"
        };
        let plain = if !self.plain.is_null() {
            "原图"
        } else if self.translated.is_some() && !self.translating {
            if compact {
                "全文"
            } else {
                "查看完整译文"
            }
        } else {
            "纯文本"
        };
        [
            (switch, label, if compact { 60 } else { 92 }),
            (
                Action::CopyText,
                if compact { "复制" } else { "复制全部" },
                if compact { 48 } else { 84 },
            ),
            (Action::PlainText, plain, if compact { 60 } else { 100 }),
            (Action::HideText, "隐藏", 48),
        ]
    }
    pub(super) fn button(&self, screen: Area, (x, y): Pt) -> Option<Action> {
        if !self.visible || !self.ready() || !(0..30).contains(&y) {
            return None;
        }
        let mut left = 0;
        for (action, _, w) in self.buttons(screen.w) {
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

    pub(super) fn paint(&self, dc: HDC, screen: Area, source: Area, image: Area) {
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
            } else if let Some(result) = self.result.as_ref() {
                if self.plain.is_null() {
                    SetDCBrushColor(dc, 0xfff3e4);
                    SetTextColor(dc, 0x582d15);
                    overlay::paint(dc, screen, image, source, result, self);
                }
                let mut left = 0;
                for (_, label, width) in self.buttons(screen.w) {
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
                    DrawTextW(
                        dc,
                        wide(label).as_mut_ptr(),
                        -1,
                        &mut r,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    left += width;
                }
                if let Some((done, total)) = self.progress {
                    let label = if screen.w < 166 {
                        format!("{done}/{total} 段")
                    } else {
                        format!("正在翻译 · {done}/{total} 段")
                    };
                    let mut bounds = RECT {
                        left: 0,
                        right: screen.w.min(210),
                        top: (screen.h - 28).max(0),
                        bottom: screen.h,
                    };
                    SetDCBrushColor(dc, 0x35271c);
                    SetTextColor(dc, 0xffffff);
                    FillRect(dc, &bounds, GetStockObject(DC_BRUSH));
                    DrawTextW(
                        dc,
                        wide(&label).as_mut_ptr(),
                        -1,
                        &mut bounds,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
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
        // Even an OCR line without valid word boxes participates in plain
        // text and translation. Never shift the next row onto its coordinates.
        let area = if x < right && y < bottom {
            Area {
                x,
                y,
                w: right - x,
                h: bottom - y,
            }
        } else {
            Area::default()
        };
        out.lines.push((area, text.encode_utf16().collect()));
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

fn refresh_text(hwnd: HWND) {
    let plain = CANVASES.with_borrow(|all| {
        let view = &all.get(&hwnd)?.editor.recognition;
        if view.plain.is_null() {
            return None;
        }
        Some((view.plain, wide(view.displayed()?)))
    });
    unsafe {
        if let Some((edit, text)) = plain {
            SetWindowTextW(edit, text.as_ptr());
        }
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn start(hwnd: HWND, translate: bool) {
    complete();
    let Some(id) = pin::interactive_id(hwnd) else {
        return;
    };
    if CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.editor.recognition.ready())) {
        // Switching between source and translation changes only the view.
        // A pending batch and a manual correction must survive the switch.
        update(hwnd, |c| {
            let view = &mut c.editor.recognition;
            view.visible = true;
            view.show_translation = translate && (view.translated.is_some() || view.translating);
        });
        refresh_text(hwnd);
        if translate {
            translate::start(hwnd, id);
        }
        return;
    }
    if let Some(same) = JOB.with_borrow_mut(|job| {
        let pending = job.as_mut()?;
        let same = pending.pin == hwnd && pending.id == id;
        if same {
            pending.translate = translate;
        }
        Some(same)
    }) {
        if !same {
            notice(hwnd, "正在识别图片，请稍后再试");
        }
        return;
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
        translate,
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
    translate::poll();
    review::poll();
    let Some((job, result)) = JOB.with_borrow_mut(|slot| {
        let result = match slot.as_ref()?.reply.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err(ERROR),
        };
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
    } else if job.translate {
        translate::start(job.pin, job.id);
    }
    unsafe {
        InvalidateRect(job.pin, null_mut(), 0);
    }
}

pub(super) fn detach(hwnd: HWND) {
    review::close(hwnd);
    translate::cancel(hwnd);
}

pub(super) fn close_text(hwnd: HWND) {
    review::close(hwnd);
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

pub(super) fn review_hit(hwnd: HWND, point: Pt, double: bool) -> bool {
    let Some(index) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let view = &c.editor.recognition;
        if !view.visible || !view.plain.is_null() || view.translating || point.1 < 30 {
            return None;
        }
        overlay::hit(c.screen, c.pin_view(), c.selection, view, point, double)
    }) else {
        return false;
    };
    review::open(hwnd, Some(index));
    true
}

pub(super) fn action(hwnd: HWND, action: Action) {
    if !session::foreground(hwnd) || pin::interactive_id(hwnd).is_none() {
        return;
    }
    let Some((text, edit, translated)) = CANVASES.with_borrow(|all| {
        let view = &all.get(&hwnd)?.editor.recognition;
        Some((
            view.displayed()?.to_owned(),
            view.plain,
            view.show_translation,
        ))
    }) else {
        return;
    };
    match action {
        Action::CopyText => notice(
            hwnd,
            dib::Packed::text(hwnd, &text)
                .err()
                .unwrap_or(if translated {
                    "已复制译文"
                } else {
                    "已复制识别文字"
                }),
        ),
        Action::HideText => {
            translate::cancel(hwnd);
            close_text(hwnd);
            update(hwnd, |c| c.editor.recognition.visible = false);
        }
        Action::PlainText if !edit.is_null() => close_text(hwnd),
        Action::PlainText
            if CANVASES.with_borrow(|all| {
                all.get(&hwnd).is_some_and(|c| {
                    let view = &c.editor.recognition;
                    !view.translating && view.translated.is_some()
                })
            }) =>
        {
            update(hwnd, |c| c.editor.recognition.visible = true);
            review::open(hwnd, None);
        }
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
