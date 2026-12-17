//! One on-demand Windows OCR job. The host receives only a wake-up message.
//! Geometry stays bound to the pin. Its optional review child receives text only.
use super::*;
use std::sync::mpsc::{self, Receiver};
mod marks;
mod overlay;
mod paragraphs;
mod review;
mod scan;
mod translate;
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

pub(crate) const READY: u32 = WM_APP + 49;
const ERROR: &str = "识字失败，原图已保留";
pub(super) fn allowed(translate: bool) -> Result<(), &'static str> {
    use crate::settings::{OCR, TRANSLATION, enabled};
    if !enabled(OCR) {
        return Err("文字识别已关闭，请在「通用」启用");
    }
    if translate && !enabled(TRANSLATION) {
        return Err("翻译已关闭，请在「通用」启用");
    }
    Ok(())
}
fn permit(hwnd: HWND, translate: bool) -> bool {
    if let Err(message) = allowed(translate) {
        if placement::current(hwnd).is_some_and(|(area, _)| area.w < 260 || area.h < 32) {
            crate::tools::surface_notice(message);
        } else {
            notice(hwnd, message);
        }
        return false;
    }
    true
}
struct ResultText {
    text: String,
    lines: Vec<(Area, Vec<u16>)>,
}
type Answer = Result<ResultText, &'static str>;
struct AutoCopy {
    prior: (u32, HWND),
    private: bool,
    close: bool,
}
struct Job {
    pin: HWND,
    id: u64,
    reply: Receiver<Answer>,
    translate: bool,
    annotate: bool,
    region: Option<Area>,
    after: Option<AutoCopy>,
}
thread_local! {static JOB:RefCell<Option<Job>>=const {RefCell::new(None)};}

#[derive(Default)]
pub(super) struct View {
    result: Option<ResultText>,
    translated: Option<paragraphs::Translation>,
    layout: RefCell<overlay::Layout>,
    show_translation: bool,
    translating: bool,
    progress: Option<(usize, usize)>,
    review: Option<review::Session>,
    visible: bool,
    plain: HWND,
    loading: bool,
    marks: marks::Marks,
    scan: Option<scan::Frame>,
    supplements: usize,
    hovered: bool,
    hot: Option<Action>,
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
    fn controls(&self, screen: Area) -> impl Iterator<Item = (Action, &'static str, RECT)> {
        let marking = self.marks.active();
        let review =
            !marking && self.translated.is_some() && !self.translating && self.plain.is_null();
        let buttons = if marking && screen.w < 380 && screen.h < 120 {
            [
                (Action::Annotate, "退出", 46),
                (Action::ScanText, "补识别", 58),
                (Action::CopyMarked, "复制", 46),
                (Action::SaveMarked, "保存", 46),
            ]
        } else if marking {
            [
                (Action::Annotate, "退出文字标注", 104),
                (Action::ScanText, "局部补识别", 92),
                (Action::CopyMarked, "复制标注图", 92),
                (Action::SaveMarked, "保存标注图", 92),
            ]
        } else if review && screen.w < 168 && (screen.h < 90 || screen.w < 40) {
            // Keep the same actions in their normal order wherever they
            // fit. Always leave a reachable full-text target on a tiny pin.
            let (switch, _) = self.switch_label().unwrap();
            let toggle = (
                switch,
                if self.show_translation {
                    "原文"
                } else {
                    "译文"
                },
                40,
            );
            let copy = (Action::CopyText, "复制", 40);
            let full = (
                Action::PlainText,
                if screen.w < 32 { "…" } else { "全文" },
                40,
            );
            let hide = (Action::HideText, "隐藏", 40);
            if screen.w < 80 {
                [full, toggle, copy, hide]
            } else if screen.w < 120 {
                [toggle, full, copy, hide]
            } else {
                [toggle, copy, full, hide]
            }
        } else {
            self.buttons(screen.w)
        };
        let mut left = 0;
        let mut top = 0;
        buttons
            .into_iter()
            .chain((!marking).then_some((Action::Annotate, "文字标注", 80)))
            .filter_map(move |(action, label, width)| {
                if left + width > screen.w && left != 0 {
                    if screen.h < 90 {
                        return None;
                    }
                    top += 30;
                    left = 0;
                }
                let r = RECT {
                    left,
                    top,
                    right: (left + width).min(screen.w),
                    bottom: (top + 30).min(screen.h),
                };
                left += width;
                (top < screen.h).then_some((action, label, r))
            })
    }

    pub(super) fn button(&self, screen: Area, (x, y): Pt) -> Option<Action> {
        if !self.visible || !self.ready() || self.loading || self.scan.is_some() {
            return None;
        }
        self.controls(screen).find_map(|(action, _, r)| {
            ((r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)).then_some(action)
        })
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
                let label = wide(tr("正在识字…"));
                TextOutW(dc, 4, 4, label.as_ptr(), label.len() as i32 - 1);
            } else if let Some(result) = self.result.as_ref() {
                if self.plain.is_null() {
                    SetDCBrushColor(dc, 0xfff3e4);
                    SetTextColor(dc, 0x582d15);
                    if !self.show_translation && (self.marks.active() || self.marks.has_marks()) {
                        marks::paint(dc, screen, image, source, result, self);
                    } else {
                        overlay::paint(dc, screen, image, source, result, self);
                    }
                }
                if let Some(scan) = &self.scan {
                    scan.paint(dc, screen);
                    RestoreDC(dc, saved);
                    return;
                }
                let tools = self.hovered || !self.plain.is_null();
                // Compact controls keep the same hit targets at every zoom.
                // The recognition layer above always uses its own text size.
                let english = platform_win::locale::current() == platform_win::locale::Language::English;
                if english {
                    SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
                }
                for (action, label, mut r) in self.controls(screen).filter(|_| tools) {
                    SetDCBrushColor(dc, 0x262120);
                    FillRect(dc, &r, GetStockObject(DC_BRUSH));
                    r.left += 2;
                    r.right -= 1;
                    if r.bottom - r.top > 22 {
                        r.top += 3;
                        r.bottom -= 3;
                    }
                    let fill = if self.hot == Some(action) {
                        0x886449
                    } else {
                        0x433735
                    };
                    SetDCBrushColor(dc, fill);
                    SetDCPenColor(dc, fill);
                    SelectObject(dc, GetStockObject(DC_PEN));
                    SelectObject(dc, GetStockObject(DC_BRUSH));
                    RoundRect(dc, r.left, r.top, r.right, r.bottom, 8, 8);
                    SetTextColor(dc, 0xffffff);
                    let caption = match label {
                        "退出" => pick("退出", "Exit", "退出"),
                        "查看完整译文" if english => "Full translation",
                        "文字标注" if english => "Annotate",
                        "翻译" if english && r.right - r.left < 60 => "Trans.",
                        "原文" if english && r.right - r.left < 40 => "Src",
                        _ => tr(label),
                    };
                    DrawTextW(
                        dc,
                        wide(caption).as_mut_ptr(),
                        -1,
                        &mut r,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                }
                if let Some((done, total)) = self.progress {
                    let label = if screen.w < 166 {
                        platform_win::tr_format!("{done}/{total} 段", "{done}/{total}", "{done}/{total} 段")
                    } else {
                        platform_win::tr_format!("正在翻译 · {done}/{total} 段", "Translating · {done}/{total}", "正在翻譯 · {done}/{total} 段")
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

fn engine() -> Result<(Apartment, OcrEngine), &'static str> {
    allowed(false)?;
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).map_err(|_| ERROR)?;
    }
    let apartment = Apartment;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| "未找到可用的 Windows OCR 语言")?;
    Ok((apartment, engine))
}

fn recognize_gray(
    engine: &OcrEngine,
    data: DataWriter,
    w: u32,
    h: u32,
) -> Result<windows::Media::Ocr::OcrResult, &'static str> {
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &data.DetachBuffer().map_err(|_| ERROR)?,
        BitmapPixelFormat::Gray8,
        w as i32,
        h as i32,
    )
    .map_err(|_| ERROR)?;
    engine
        .RecognizeAsync(&bitmap)
        .and_then(|op| op.join())
        .map_err(|_| ERROR)
}

// History has no geometry overlay. Only ask the local engine for searchable text.
pub(super) fn history_text(w: u32, h: u32, pixels: Vec<u8>) -> Result<String, &'static str> {
    let (_apartment, engine) = engine()?;
    if w.max(h) > OcrEngine::MaxImageDimension().map_err(|_| ERROR)?
        || pixels.len() != w as usize * h as usize
    {
        return Err("超过本机识别尺寸限制");
    }
    let data = DataWriter::new().map_err(|_| ERROR)?;
    data.WriteBytes(&pixels).map_err(|_| ERROR)?;
    drop(pixels);
    let result = recognize_gray(&engine, data, w, h)?;
    let lines = result.Lines().map_err(|_| ERROR)?;
    let mut text = String::new();
    let mut units = 0;
    for i in 0..lines.Size().map_err(|_| ERROR)? {
        let line = lines
            .GetAt(i)
            .and_then(|l| l.Text())
            .map_err(|_| ERROR)?
            .to_string();
        if line.trim().is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
            units += 1;
        }
        for ch in line.trim().chars().filter(|ch| *ch != '\0') {
            units += ch.len_utf16();
            if units > 20_000 {
                return Ok(text.trim_end().to_owned());
            }
            text.push(ch);
        }
    }
    Ok(text)
}

fn recognize(image: Snapshot) -> Answer {
    let (_apartment, engine) = engine()?;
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
    let result = recognize_gray(&engine, data, w, h)?;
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

// Only the explicit menu action retries a completely failed document.
// Switching views never starts a second request or loses a manual edit.
pub(super) fn retry_failed(hwnd: HWND) {
    if !session::foreground(hwnd) || pin::interactive_id(hwnd).is_none() || allowed(true).is_err() {
        return;
    }
    update(hwnd, |c| {
        let view = &mut c.editor.recognition;
        if !view.translating
            && view.review.is_none()
            && view.translated.as_ref().is_some_and(|t| {
                t.failed == t.paragraphs.len()
                    && t.paragraphs.iter().all(|p| !p.busy && p.manual.is_none())
            })
        {
            view.translated = None;
            view.show_translation = false;
        }
    });
}

// Only a new capture may request automatic clipboard output. Reopening OCR
// on an existing pin, rescanning or switching views must never dismiss it.
pub(super) fn run_capture(hwnd: HWND, prior: (u32, HWND), private: bool) {
    use crate::settings::AfterOcr;
    let mode = AfterOcr::load();
    let after = (mode != AfterOcr::Show).then_some(AutoCopy {
        prior,
        private,
        close: mode == AfterOcr::CopyClose,
    });
    start(hwnd, Action::Ocr, after);
}

pub(super) fn run(hwnd: HWND, action: Action) {
    start(hwnd, action, None);
}

fn start(hwnd: HWND, action: Action, after: Option<AutoCopy>) {
    let translate = action == Action::Translate;
    if !permit(hwnd, translate) {
        return;
    }
    let annotate = action == Action::Annotate;
    complete();
    let Some(id) = pin::interactive_id(hwnd) else {
        return;
    };
    if CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.editor.recognition.ready())) {
        if annotate
            || translate
                && CANVASES.with_borrow(|all| {
                    all.get(&hwnd)
                        .is_some_and(|c| !c.editor.recognition.plain.is_null())
                })
        {
            close_text(hwnd);
        }
        // Switching between source and translation changes only the view.
        // A pending batch and a manual correction must survive the switch.
        update(hwnd, |c| {
            let view = &mut c.editor.recognition;
            view.visible = true;
            view.show_translation = translate && (view.translated.is_some() || view.translating);
            view.scan = None;
            if annotate && !view.marks.active() {
                view.marks.enable();
            } else if view.marks.active() {
                view.marks.disable();
            }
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
            pending.annotate = annotate;
            pending.after = None;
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
    launch(hwnd, id, image, translate, annotate, None, after);
}

fn launch(
    hwnd: HWND,
    id: u64,
    image: Snapshot,
    translate: bool,
    annotate: bool,
    region: Option<Area>,
    after: Option<AutoCopy>,
) {
    if !permit(hwnd, translate) {
        return;
    }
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
        annotate,
        region,
        after,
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
        if let Some(area) = job.region {
            // Keep stable indices for marks, translation and open review
            // cards. A local rescan must not resend the existing document.
            if view.visible && view.marks.active() {
                if let Err(reason) = scan::merge(view, area, result) {
                    error = Some(reason);
                }
            }
            return;
        }
        match result {
            Ok(text) => {
                view.result = Some(text);
                view.visible = true;
                if job.annotate {
                    view.marks.enable();
                }
            }
            Err(reason) if job.annotate && reason.starts_with("没有识别到文字") => {
                view.result = Some(ResultText {
                    text: String::new(),
                    lines: Vec::new(),
                });
                view.visible = true;
                view.marks.enable();
                error = Some("未识别到文字，可框选局部补识别");
            }
            Err(reason) => error = Some(reason),
        }
    });
    if let Some(reason) = error {
        notice(job.pin, reason);
    } else if job.translate {
        translate::start(job.pin, job.id);
    } else if let Some(after) = job.after {
        copy_recognized(job.pin, job.id, after);
        return;
    }
    unsafe {
        InvalidateRect(job.pin, null_mut(), 0);
    }
}

fn copy_recognized(hwnd: HWND, id: u64, after: AutoCopy) {
    let text = CANVASES.with_borrow(|all| {
        let view = &all.get(&hwnd)?.editor.recognition;
        let text = &view.result.as_ref()?.text;
        (view.visible && !text.trim().is_empty()).then(|| text.clone())
    });
    let Some(text) = text else {
        return notice(hwnd, "没有可复制的文字");
    };
    if after.prior.0 == 0 {
        return notice(hwnd, "无法核对剪贴板，未复制");
    }
    let current = || session::foreground(hwnd) && pin::interactive_id(hwnd) == Some(id);
    let result = allowed(false).and_then(|_| {
        dib::Packed::text_if_current(hwnd, &text, after.prior, after.private, current)
    });
    if pin::interactive_id(hwnd) != Some(id) {
        return;
    }
    match result {
        Err(reason) => notice(hwnd, reason),
        Ok(()) if after.close && current() && unsafe { DestroyWindow(hwnd) } != 0 => {}
        Ok(()) => notice(hwnd, "已复制全部文本"),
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
        c.editor.recognition.scan = None;
        edit = std::mem::take(&mut c.editor.recognition.plain)
    });
    if !edit.is_null() {
        unsafe {
            DestroyWindow(edit);
        }
    }
}

pub(super) fn resize_text(hwnd: HWND) {
    if let Some((edit, a, top)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let edit = c.editor.recognition.plain;
        let top = c
            .editor
            .recognition
            .controls(c.screen)
            .map(|(_, _, r)| r.bottom)
            .max()
            .unwrap_or(30);
        (!edit.is_null()).then_some((edit, c.screen, top))
    }) {
        unsafe {
            MoveWindow(edit, 0, top, a.w, (a.h - top).max(1), 1);
        }
    }
}

pub(super) fn review_hit(hwnd: HWND, point: Pt, double: bool) -> bool {
    let Some(index) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let view = &c.editor.recognition;
        if !view.visible
            || !view.plain.is_null()
            || view.translating
            || view.marks.active()
            || view.button(c.screen, point).is_some()
        {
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
            update(hwnd, |c| c.editor.recognition.marks.disable());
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

pub(super) fn mark_action(hwnd: HWND, action: Action) {
    if !session::foreground(hwnd) || pin::interactive_id(hwnd).is_none() {
        return;
    }
    if action == Action::ScanText {
        scan::begin(hwnd);
        return;
    }
    let prior = unsafe { (GetClipboardSequenceNumber(), GetClipboardOwner()) };
    let image = CANVASES.with_borrow(|all| Snapshot::marked(all.get(&hwnd)?));
    let Some(image) = image else {
        return notice(hwnd, "无法生成标注图");
    };
    if action == Action::SaveMarked {
        export::save_marked(hwnd, image);
    } else if action == Action::CopyMarked {
        let result = dib::Packed::pack(image)
            .ok_or("无法准备标注图")
            .and_then(|data| {
                data.publish(
                    hwnd,
                    prior,
                    CANVASES
                        .with_borrow(|all| all.get(&hwnd).is_none_or(|c| c.editor.skip_history)),
                )
            });
        notice(hwnd, result.err().unwrap_or("已复制标注图"));
    }
}

pub(super) fn paint_marked(dc: HDC, c: &Canvas) -> bool {
    let view = &c.editor.recognition;
    let Some(result) = view.result.as_ref() else {
        return false;
    };
    marks::paint_export(
        dc,
        Area {
            x: 0,
            y: 0,
            ..c.selection
        },
        result,
        view,
    );
    true
}

pub(super) fn event(hwnd: HWND, msg: u32, wp: usize, lp: isize, p: Pt) -> bool {
    const LEAVE: u32 = 0x02a3;
    // Once the user starts working with the pin, keep it on screen.
    if matches!(
        msg,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MOUSEWHEEL | WM_KEYDOWN
    ) || (msg == WM_SHOWWINDOW && wp == 0)
    {
        JOB.with_borrow_mut(|slot| {
            if let Some(job) = slot.as_mut().filter(|j| j.pin == hwnd)
                && let Some(after) = job.after.as_mut()
            {
                after.close = false;
            }
        });
    }
    if matches!(msg, WM_MOUSEMOVE | WM_LBUTTONDOWN | LEAVE) {
        let changed = CANVASES.with(|all| {
            let mut all = all.try_borrow_mut().ok()?;
            let c = all.get_mut(&hwnd)?;
            if !c.pinned || !c.pass.interactive() {
                return None;
            }
            let v = &mut c.editor.recognition;
            let inside =
                msg != LEAVE && (0..c.screen.w).contains(&p.0) && (0..c.screen.h).contains(&p.1);
            let hot = if inside { v.button(c.screen, p) } else { None };
            if inside == v.hovered && hot == v.hot {
                return None;
            }
            let entered = inside && !v.hovered;
            v.hovered = inside;
            v.hot = hot;
            Some((entered, v.visible))
        });
        if let Some((entered, visible)) = changed {
            unsafe {
                if entered {
                    TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    });
                }
                if visible {
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
        }
    }
    if !matches!(
        msg,
        WM_MOUSEMOVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_LBUTTONDBLCLK
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_MOUSEWHEEL
            | WM_SETCURSOR
            | WM_KEYDOWN
            | WM_KEYUP
            | WM_CANCELMODE
            | WM_CAPTURECHANGED
            | WM_KILLFOCUS
            | WM_SIZE
    ) {
        return false;
    }
    let Some(scanning) = CANVASES.with(|all| {
        let all = all.try_borrow().ok()?;
        let c = all.get(&hwnd)?;
        let view = &c.editor.recognition;
        (c.pinned && c.pass.interactive() && view.visible && view.marks.active())
            .then_some(view.scan.is_some())
    }) else {
        return false;
    };
    if scanning {
        scan::event(hwnd, msg, wp, p)
    } else {
        marks::event(hwnd, msg, wp, lp, p)
    }
}
