//! One on-demand local OCR job. The host receives only a wake-up message.
//! The native pin retains the DIB while a comparison window displays a read-only snapshot.
use super::*;
use std::sync::mpsc::{self, Receiver};
mod marks;
mod overlay;
mod paragraphs;
mod proof;
pub(super) use proof::open as proofread;
mod reading;
pub(super) mod review;
mod scan;
mod snapshot;
mod translate;
use crate::local_ocr::Image;
use reading::translation_ready;
pub(super) use reading::{original_size, reflow, scrolled};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(crate) const READY: u32 = WM_APP + 49;
const ERROR: &str = "识字失败，原图已保留";
pub(super) fn allowed(translate: bool) -> Result<(), &'static str> {
    use crate::settings::{OCR, TRANSLATION, enabled};
    if !enabled(OCR) {
        return Err("文字识别已关闭，请在「设置 → 文字识别」启用");
    }
    if translate && !enabled(TRANSLATION) {
        return Err("翻译已关闭，请在「设置 → 模型与翻译」启用");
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
    cancel: Arc<AtomicBool>,
    reply: Receiver<Answer>,
    action: Action,
    region: Option<Area>,
    after: Option<AutoCopy>,
    editor: Option<reannotate::Origin>,
}
thread_local! {static JOB:RefCell<Option<Job>>=const {RefCell::new(None)};}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum DisplayMode {
    #[default]
    Overlay,
    Compare,
    Image,
}

#[derive(Default)]
pub(super) struct View {
    pub(super) dpi: i32,
    capture: bool,
    mode: DisplayMode,
    peek: Option<std::time::Instant>,
    reader: Option<Box<reading::Reader>>,
    position: Option<crate::comparison::ReadingPosition>,
    review_size: Option<[i32; 2]>,
    manual_mode: bool,
    result: Option<ResultText>,
    translated: Option<paragraphs::Translation>,
    layout: RefCell<overlay::Layout>,
    show_translation: bool,
    translating: bool,
    progress: Option<(usize, usize)>,
    translation_issue: Option<&'static str>,
    review: Option<review::Session>,
    proof: Option<proof::Session>,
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

    pub(super) fn can_proofread(&self) -> bool {
        self.translated.is_none() && self.idle_for_proof()
    }

    // Never pass a bitmap, a translation, or the editor's history handle.
    // The receiving preview still lets the user remove and edit each line.
    fn todo_draft(&self) -> Option<crate::todo::runtime::Transfer> {
        let result = self.result.as_ref()?;
        if !self.idle_for_proof() || result.text.trim().is_empty() {
            return None;
        }
        Some(crate::todo::runtime::Transfer {
            text: result.text.clone(),
            source: if self.capture { "截图识字" } else { "贴图识字" }.into(),
            ..Default::default()
        })
    }

    pub(super) fn can_reselect(&self) -> bool {
        self.idle_for_proof()
            && self
                .translated
                .as_ref()
                .is_some_and(|t| t.destination().is_some() && !t.paragraphs.iter().any(|p| p.busy))
    }

    fn idle_for_proof(&self) -> bool {
        self.ready()
            && !self.loading
            && !self.translating
            && self.review.is_none()
            && self.proof.is_none()
            && !self.marks.active()
            && self.scan.is_none()
    }

    // Hiding OCR keeps the result for later, but returns the pin to ordinary
    // interaction. Active readers and pending recognition still own input.
    pub(super) fn occupies_pin(&self) -> bool {
        self.visible
            || self.loading
            || self.translating
            || !self.plain.is_null()
            || self.reader.is_some()
            || self.proof.is_some()
            || self.scan.is_some()
            || self.marks.active()
    }
    fn displayed(&self) -> Option<&str> {
        if let Some(translation) = &self.translated {
            return Some(
                if self.show_translation && self.mode != DisplayMode::Image {
                    &translation.text
                } else {
                    &translation.original
                },
            );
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
    pub(super) fn peek(&mut self) {
        self.peek = Some(std::time::Instant::now());
    }

    pub(super) fn cancel_peek(&mut self) -> bool {
        self.peek
            .take()
            .is_some_and(|t| t.elapsed().as_millis() >= 250)
    }

    fn selected(&self, action: Action) -> bool {
        self.translated.is_some()
            && !self.marks.active()
            && match action {
                Action::OriginalImage => self.mode == DisplayMode::Image,
                Action::InlineTranslation => {
                    self.mode == DisplayMode::Overlay && self.show_translation
                }
                Action::PlainText => self.mode == DisplayMode::Compare,
                _ => false,
            }
    }

    fn summary(&self, screen: Area) -> Option<(RECT, String)> {
        if !self.hovered
            || !self.show_translation
            || self.mode != DisplayMode::Overlay
            || self.translating
            || self.marks.active()
            || !self.plain.is_null()
            || screen.w < 164
            || screen.h < 120
        {
            return None;
        }
        let t = self.translated.as_ref()?;
        let layout = self.layout.try_borrow().ok()?;
        let full = layout.overflow_count;
        let missing = t.failed;
        if full == 0 && missing == 0 {
            return None;
        }
        let total = t.paragraphs.iter().filter(|p| !p.skipped).count();
        let done = total.saturating_sub(missing);
        let label = if screen.w >= 358 {
            platform_win::tr_format!(
                "已译 {done}/{total} · 缺译 {missing} · 未展开 {full}  ›",
                "{done}/{total} · {missing} missing · {full} collapsed  ›",
                "已譯 {done}/{total} · 缺譯 {missing} · 未展開 {full}  ›"
            )
        } else {
            platform_win::tr_format!(
                "已译 {done}/{total} · 对照",
                "{done}/{total} · Compare",
                "已譯 {done}/{total} · 對照"
            )
        };
        let bottom = screen.h - 10;
        Some((
            RECT {
                left: 0,
                right: if screen.w >= 358 { 348 } else { 154 },
                top: bottom - 28,
                bottom,
            },
            label,
        ))
    }

    fn controls(&self, screen: Area) -> impl Iterator<Item = (Action, &'static str, RECT)> {
        let compact = screen.w < 380;
        let marking = self.marks.active();
        let ready = self.translated.is_some() && !self.translating && self.plain.is_null();
        let mut buttons = [(Action::HideText, "", 0); 8];
        if self.proof.is_some() {
            buttons[0] = (
                Action::Proofread,
                "返回校对",
                platform_win::locale::pick(80, 122, 80),
            );
        } else if marking {
            buttons[..4].copy_from_slice(if compact && screen.h < 120 {
                &[
                    (Action::Annotate, "退出", 46),
                    (Action::ScanText, "补识别", 58),
                    (Action::CopyMarked, "复制", 46),
                    (Action::SaveMarked, "保存", 46),
                ]
            } else {
                &[
                    (Action::Annotate, "退出文字标注", 104),
                    (Action::ScanText, "局部补识别", 92),
                    (Action::CopyMarked, "复制标注图", 92),
                    (Action::SaveMarked, "保存标注图", 92),
                ]
            });
        } else if ready {
            // Keep the full reader first even on a one-button pin.
            let w = if compact { 48 } else { 64 };
            buttons[..7].copy_from_slice(&[
                (
                    Action::PlainText,
                    if screen.w < 40 { "…" } else { "对照" },
                    w,
                ),
                (Action::InlineTranslation, "原位", w),
                (Action::OriginalImage, "原图", w),
                (
                    Action::CopyText,
                    if self.show_translation && self.mode != DisplayMode::Image {
                        "复制译文"
                    } else {
                        "复制原文"
                    },
                    84,
                ),
                (Action::ImageScale, "缩放", w),
                (Action::HideText, "隐藏", 48),
                (Action::Annotate, "文字标注", 80),
            ]);
            if self.can_reselect() {
                buttons[7] = (
                    Action::Proofread,
                    "重新选段",
                    platform_win::locale::pick(80, 90, 80),
                );
            }
        } else {
            buttons[..5].copy_from_slice(&[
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
                if self.translating {
                    if self.show_translation {
                        (Action::Ocr, "原文", 54)
                    } else {
                        (Action::Translate, "译文", 54)
                    }
                } else {
                    (Action::Translate, "翻译", 52)
                },
                (Action::Annotate, "文字标注", 80),
            ]);
            if self.can_proofread() {
                let width = platform_win::locale::pick(80, 108, 80);
                buttons[3] = (Action::Proofread, "选段翻译", width);
                buttons[4] = (Action::Annotate, "文字标注", 80);
                buttons[5] = (Action::Translate, "全文翻译", width);
                if self.result.as_ref().is_some_and(|r| !r.text.trim().is_empty()) {
                    buttons[6] = (Action::Todo, "转为待办", width);
                }
            }
        }
        let mut left = 0;
        let mut top = 0;
        buttons
            .into_iter()
            .filter_map(move |(action, label, width)| {
                if width == 0 {
                    return None;
                }
                if left + width > screen.w && left != 0 {
                    if screen.h < 90 || top + 60 > screen.h / 2 {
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
        self.controls(screen)
            .find_map(|(action, _, r)| {
                ((r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)).then_some(action)
            })
            .or_else(|| {
                self.summary(screen).and_then(|(r, _)| {
                    ((r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y))
                        .then_some(Action::UnshownText)
                })
            })
    }

    pub(super) fn paint(&self, dc: HDC, screen: Area, source: Area, image: Area, source_dc: HDC) {
        if (!self.visible && !self.loading) || self.peek.is_some() {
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
                    } else if self.mode != DisplayMode::Image {
                        overlay::paint(dc, screen, image, source, result, self, source_dc);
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
                let english =
                    platform_win::locale::current() == platform_win::locale::Language::English;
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
                    let fill = if self.selected(action) {
                        0xa55e18
                    } else if self.hot == Some(action) {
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
                        "对照" if english => "Pair",
                        "原位" if english => "Inline",
                        "原图" if english => "Image",
                        "复制原文" if english => "Copy source",
                        "复制译文" if english => "Copy target",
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
                if let Some((mut bounds, label)) = self.summary(screen) {
                    SetDCBrushColor(dc, 0x55351c);
                    SetTextColor(dc, 0xffffff);
                    FillRect(dc, &bounds, GetStockObject(DC_BRUSH));
                    DrawTextW(
                        dc,
                        wide(&label).as_mut_ptr(),
                        -1,
                        &mut bounds,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                } else if let Some((done, total)) = self.progress {
                    let label = if screen.w < 166 {
                        platform_win::tr_format!(
                            "{done}/{total} 段",
                            "{done}/{total}",
                            "{done}/{total} 段"
                        )
                    } else {
                        platform_win::tr_format!(
                            "正在翻译 · {done}/{total} 段",
                            "Translating · {done}/{total}",
                            "正在翻譯 · {done}/{total} 段"
                        )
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

#[test]
fn first_translation_always_has_a_separate_text_review_action() {
    let mut view = View {
        visible: true,
        ..Default::default()
    };
    assert!(!view.can_proofread());
    view.result = Some(ResultText {
        text: "one".into(),
        lines: vec![],
    });
    let area = Area {
        x: 0,
        y: 0,
        w: 720,
        h: 180,
    };
    for (action, label) in [
        (Action::Proofread, "选段翻译"),
        (Action::Translate, "全文翻译"),
        (Action::Todo, "转为待办"),
    ] {
        let (_, _, r) = view
            .controls(area)
            .find(|(a, name, _)| *a == action && *name == label)
            .unwrap();
        assert!(view.button(area, (r.left + 5, r.top + 5)) == Some(action));
    }
    view.translating = true;
    assert!(!view.can_proofread());
    view.translating = false;
    view.marks.enable();
    assert!(!view.can_proofread());
}

#[test]
fn todo_draft_is_text_only_and_respects_active_ocr_operations() {
    let mut v = View {
        result: Some(ResultText { text: "第一行\r\n第二行".into(), lines: Vec::new() }),
        ..View::default()
    };
    let request = v.todo_draft().unwrap();
    assert_eq!(request.source, "贴图识字");
    assert_eq!(request.text, "第一行\r\n第二行");
    assert!(request.reference.is_none() && request.original.is_empty());
    v.capture = true;
    assert_eq!(v.todo_draft().unwrap().source, "截图识字");
    v.loading = true;
    assert!(v.todo_draft().is_none());
    v.loading = false;
    v.translating = true;
    assert!(v.todo_draft().is_none());
    v.translating = false;
    v.result.as_mut().unwrap().text = " ".into();
    assert!(v.todo_draft().is_none());
    v.result.as_mut().unwrap().text = "测试".into();
    v.marks.enable();
    assert!(v.todo_draft().is_none());
}

#[test]
fn hidden_ocr_returns_movement_to_the_pin_but_loading_and_visible_ocr_do_not() {
    let mut view = View::default();
    assert!(!view.occupies_pin());
    view.loading = true;
    assert!(view.occupies_pin());
    view.loading = false;
    view.result = Some(ResultText {
        text: "sample".into(),
        lines: Vec::new(),
    });
    view.visible = true;
    assert!(view.occupies_pin());
    view.visible = false;
    assert!(view.ready() && !view.occupies_pin());
    view.marks.enable();
    assert!(view.occupies_pin());
}

// History has no overlay and its search index has a separate UTF-16 limit.
pub(super) fn history_text(
    w: u32,
    h: u32,
    pixels: Vec<u8>,
    cancel: &AtomicBool,
) -> Result<(String, bool), &'static str> {
    let lines = Image::gray(w, h, pixels)?.recognize(cancel)?;
    Ok(index_lines(lines.iter().map(|line| line.text.as_str())))
}

// Count the separator together with the next scalar. A full index can be
// complete, and a truncated index can be shorter than 20,000 UTF-16 units.
fn index_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> (String, bool) {
    let mut text = String::new();
    let mut units = 0;
    for line in lines {
        let mut separator = !text.is_empty();
        for ch in line.trim().chars().filter(|ch| *ch != '\0') {
            units += usize::from(separator) + ch.len_utf16();
            if units > 20_000 {
                text.truncate(text.trim_end().len());
                return (text, true);
            }
            if separator {
                text.push('\n');
                separator = false;
            }
            text.push(ch);
        }
    }
    (text, false)
}

#[test]
fn history_text_tracks_omission_instead_of_guessing_it_from_length() {
    let prefix = "a".repeat(19_998);
    let (exact, cut) = index_lines([&prefix[..], "Z", " ", "\0"]);
    assert!(!cut);
    assert_eq!(exact.encode_utf16().count(), 20_000);
    assert!(exact.ends_with("\nZ"));
    let (partial, cut) = index_lines([&prefix[..], "😀"]);
    assert!(cut);
    assert_eq!(partial, prefix);
    let longer = "b".repeat(19_999);
    assert_eq!(index_lines([&longer[..], "Z"]), (longer, true));
    assert_eq!(
        index_lines([" \n", "\0", " 沪 ", "😀 "]),
        ("沪\n😀".into(), false)
    );
}

fn recognize(image: pin_snapshot::Input, cancel: &AtomicBool) -> Answer {
    let (w, h, bytes) = image.frame();
    let source = Image::bgra(w, h, bytes, true, [0, 0, w, h], cancel)?;
    drop(image);
    let mut out = ResultText {
        text: String::new(),
        lines: Vec::new(),
    };
    for line in source.recognize(cancel)? {
        let text = line.text;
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
        // A missing box must never shift subsequent translation or mark indices.
        let area = line.bounds.map_or_else(Area::default, |[l, t, r, b]| Area {
            x: l as i32,
            y: t as i32,
            w: (r - l) as i32,
            h: (b - t) as i32,
        });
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

pub(super) fn notice(hwnd: HWND, text: &'static str) {
    update(hwnd, |c| c.editor.status = Some(text));
    unsafe {
        SetTimer(hwnd, FEEDBACK, 2800, None);
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

// A proofreader owns the only editable copy. Do not tear down its job from
// the pin, even before its first frame or while a submission is in flight.
pub(super) fn protect_proof(hwnd: HWND) -> bool {
    let Some(pid) =
        CANVASES.with_borrow(|all| Some(all.get(&hwnd)?.editor.recognition.proof.as_ref()?.pid()))
    else {
        return false;
    };
    notice(
        hwnd,
        platform_win::locale::pick(
            "请先完成或取消选段翻译",
            "Finish or cancel the passage review first.",
            "請先完成或取消選段翻譯",
        ),
    );
    if unsafe { GetForegroundWindow() } == hwnd
        && let Some(window) = pid.and_then(platform_win::draft::editor_window)
    {
        unsafe {
            if IsIconic(window) != 0 || IsWindowVisible(window) == 0 {
                ShowWindowAsync(window, SW_RESTORE);
            }
            SetForegroundWindow(window);
        }
    }
    true
}

/// Hiding a batch of pins must also hide the pending text preview. The
/// proofreader checks its owner on its first frame to close the startup race.
pub(super) fn show_proof(hwnd: HWND, show: bool) {
    let pid = CANVASES.with_borrow(|all| all.get(&hwnd)?.editor.recognition.proof.as_ref()?.pid());
    if let Some(window) = pid.and_then(platform_win::draft::editor_window) {
        let command = if show { SW_SHOWNA } else { SW_HIDE };
        if unsafe { ShowWindowAsync(window, command) } == 0 {
            crate::tools::surface_notice("部分贴图未能切换显示状态");
        }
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
                t.destination().is_none()
                    && t.failed == t.paragraphs.len()
                    && t.paragraphs.iter().all(|p| !p.busy && p.manual.is_none())
            })
        {
            view.translated = None;
            view.position = None;
            view.show_translation = false;
        }
    });
}

// Only a new capture may request automatic clipboard output. Reopening OCR
// on an existing pin, rescanning or switching views must never dismiss it.
pub(super) fn run_capture(
    hwnd: HWND,
    prior: (u32, HWND),
    private: bool,
    initial: Option<pin_snapshot::Initial>,
) {
    use crate::settings::AfterOcr;
    let mode = AfterOcr::load();
    let after = (mode != AfterOcr::Show).then_some(AutoCopy {
        prior,
        private,
        close: mode == AfterOcr::CopyClose,
    });
    update(hwnd, |c| c.editor.recognition.capture = true);
    start(hwnd, Action::Ocr, after, initial);
}

pub(super) fn capture_todo(hwnd: HWND) {
    update(hwnd, |c| c.editor.recognition.capture = true);
    run(hwnd, Action::Todo);
}

fn import_todo(hwnd: HWND, id: u64) {
    if pin::interactive_id(hwnd) != Some(id) || !session::foreground(hwnd) {
        return;
    }
    let draft = CANVASES.with_borrow(|all| all.get(&hwnd)?.editor.recognition.todo_draft());
    let Some(draft) = draft else {
        return notice(hwnd, "请先结束当前识字操作再转为待办");
    };
    if let Err(message) = crate::todo::runtime::request_import(draft) {
        notice(hwnd, message);
    }
}

pub(super) fn run(hwnd: HWND, action: Action) {
    start(hwnd, action, None, None);
}

// Avoid creating or recording a second result while OCR belongs to another pin.
pub(super) fn prepare_detached(translate: bool) -> Result<(), &'static str> {
    allowed(translate)?;
    if JOB.with_borrow(Option::is_some) {
        complete();
    }
    if JOB.with_borrow(Option::is_some) {
        return Err("正在识别图片，请稍后再试");
    }
    Ok(())
}

fn start(
    hwnd: HWND,
    action: Action,
    after: Option<AutoCopy>,
    initial: Option<pin_snapshot::Initial>,
) {
    let translate = action == Action::Translate;
    if matches!(action, Action::Annotate | Action::Translate | Action::Todo) && protect_proof(hwnd) {
        return;
    }
    if !permit(hwnd, translate) {
        return;
    }
    let annotate = action == Action::Annotate;
    complete();
    let Some(id) = pin::interactive_id(hwnd) else {
        return;
    };
    if CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.editor.recognition.ready())) {
        if action == Action::Todo {
            return import_todo(hwnd, id);
        }
        review::hide(hwnd);
        if (annotate || translate)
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
            view.mode = DisplayMode::Overlay;
            view.manual_mode = view.translated.is_some() || view.translating;
            view.show_translation = translate && view.manual_mode;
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
            pending.action = action;
            pending.after = None;
            // An explicit action on the pin takes ownership of the result.
            pending.editor = None;
        }
        Some(same)
    }) {
        if !same {
            notice(hwnd, "正在识别图片，请稍后再试");
        }
        return;
    }
    // Snapshot already bounds the original DIB. The worker reduces the
    // recognition buffer to at most 3000 x 3000, even on larger monitors.
    let image = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        match initial {
            Some(first) => first.resolve(c),
            None => Snapshot::render(c).map(Into::into),
        }
    });
    let Some(image) = image else {
        return notice(hwnd, "无法生成识字图片");
    };
    launch(hwnd, id, image, action, None, after);
}

fn launch(
    hwnd: HWND,
    id: u64,
    image: pin_snapshot::Input,
    action: Action,
    region: Option<Area>,
    after: Option<AutoCopy>,
) {
    if !permit(hwnd, action == Action::Translate) {
        return;
    }
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) } as usize;
    let (tx, reply) = mpsc::sync_channel(1);
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    if std::thread::Builder::new()
        .name("pin-ocr".into())
        .spawn(move || {
            let answer = std::panic::catch_unwind(|| recognize(image, &stop)).unwrap_or(Err(ERROR));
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
        cancel,
        reply,
        action,
        region,
        after,
        editor: None,
    }));
    update(hwnd, |c| {
        c.editor.recognition.loading = true;
        c.editor.status = None;
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

// Link only a freshly created result. A failed launch has no job to poll.
pub(super) fn track_editor(hwnd: HWND, id: u64, editor: reannotate::Origin) {
    if JOB.with_borrow_mut(|slot| {
        if let Some(job) = slot
            .as_mut()
            .filter(|j| j.pin == hwnd && j.id == id && j.region.is_none())
        {
            job.editor = Some(editor);
            return true;
        }
        false
    }) {
        return;
    }
    let reason = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        (!c.editor.recognition.ready()).then_some(c.editor.status.unwrap_or(ERROR))
    });
    if let Some(reason) = reason {
        editor.failed(hwnd, id, reason);
    }
}

pub(crate) fn complete() {
    proof::poll();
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
            if view.visible
                && view.marks.active()
                && let Err(reason) = scan::merge(view, area, result)
            {
                error = Some(reason);
            }
            return;
        }
        match result {
            Ok(text) => {
                view.result = Some(text);
                view.visible = true;
                if job.action == Action::Annotate {
                    view.marks.enable();
                }
            }
            Err(reason) if job.action == Action::Annotate && reason.starts_with("没有识别到文字") => {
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
        if let Some(editor) = job.editor
            && editor.failed(job.pin, job.id, reason)
        {
            return;
        }
        notice(job.pin, reason);
    } else if job.region.is_some() {
        review::refresh(job.pin, None);
    } else if job.action == Action::Translate {
        translate::start(job.pin, job.id);
    } else if job.action == Action::Todo {
        import_todo(job.pin, job.id);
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
    JOB.with_borrow_mut(|slot| {
        if let Some(job) = slot.as_ref().filter(|job| job.pin == hwnd) {
            job.cancel.store(true, Ordering::Release);
            *slot = None;
        }
    });
    review::detach(hwnd);
    translate::cancel(hwnd);
}

pub(super) fn close_text(hwnd: HWND) {
    review::close(hwnd);
    close_plain(hwnd);
}

// Click-through changes input handling, not the contents of this pin.
// A parked editor can own the only copy of an unsaved draft.
pub(super) fn suspend_text(hwnd: HWND) {
    review::hide(hwnd);
    close_plain(hwnd);
}

fn close_plain(hwnd: HWND) {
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
            || view.mode == DisplayMode::Image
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
    if action != Action::CopyText && protect_proof(hwnd) {
        return;
    }
    if matches!(action, Action::OriginalImage | Action::InlineTranslation) {
        return reading::switch(hwnd, action);
    }
    if action == Action::ImageScale {
        return reading::scale_menu(hwnd);
    }
    if action == Action::UnshownText {
        let index = CANVASES.with_borrow(|all| {
            let view = &all.get(&hwnd)?.editor.recognition;
            view.layout.borrow().overflow.or_else(|| {
                view.translated
                    .as_ref()?
                    .paragraphs
                    .iter()
                    .position(|p| p.missing())
            })
        });
        return review::open(hwnd, index);
    }
    let Some((text, edit, translated, missing)) = CANVASES.with_borrow(|all| {
        let view = &all.get(&hwnd)?.editor.recognition;
        Some((
            view.displayed()?.to_owned(),
            view.plain,
            view.show_translation && view.mode != DisplayMode::Image,
            view.translated.as_ref().is_some_and(|t| t.failed > 0),
        ))
    }) else {
        return;
    };
    match action {
        Action::CopyText => notice(
            hwnd,
            dib::Packed::text(hwnd, &text)
                .err()
                .unwrap_or(if translated && missing {
                    "已复制译文，缺译段已标记"
                } else if translated {
                    "已复制译文"
                } else {
                    "已复制识别文字"
                }),
        ),
        Action::HideText => {
            update(hwnd, |c| c.editor.recognition.marks.disable());
            review::hide(hwnd);
            translate::cancel(hwnd);
            close_plain(hwnd);
            review::refresh(hwnd, None);
            reading::restore(hwnd);
            update(hwnd, |c| {
                let v = &mut c.editor.recognition;
                v.visible = false;
                v.mode = DisplayMode::Overlay;
            });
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
        if !protect_proof(hwnd) {
            scan::begin(hwnd);
        }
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
