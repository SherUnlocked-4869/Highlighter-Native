//! Supplemental recognition is a local crop. Never replace existing line
//! indices: selection anchors, corrections and undo all refer to them.
use super::*;
const LIMIT: usize = 500;
#[derive(Default)]
pub(super) struct Frame {
    origin: Option<Pt>,
    rect: Area,
}

impl Frame {
    pub fn paint(&self, dc: HDC, screen: Area) {
        unsafe {
            let r = self.rect;
            let frame = RECT {
                left: r.x,
                top: r.y,
                right: r.x + r.w,
                bottom: r.y + r.h,
            };
            SetDCBrushColor(dc, 0xe58616);
            FrameRect(dc, &frame, GetStockObject(DC_BRUSH));
            SetBkMode(dc, OPAQUE as _);
            SetBkColor(dc, 0x35271c);
            SetTextColor(dc, 0xffffff);
            let label = wide(tr("拖动框选要补识别的文字    Esc 取消"));
            let y = if r.y < 30 && self.origin.is_some() {
                (screen.h - 24).max(0)
            } else {
                3
            };
            TextOutW(dc, 4, y, label.as_ptr(), (label.len() - 1) as i32);
        }
    }
}

fn translating(view: &View) -> bool {
    view.translating
        || view
            .translated
            .as_ref()
            .is_some_and(|t| t.paragraphs.iter().any(|p| p.busy))
}

pub(super) fn begin(hwnd: HWND) {
    if !permit(hwnd, false) {
        return;
    }
    complete();
    if JOB.with_borrow(|slot| slot.is_some()) {
        return notice(hwnd, "正在识别图片，请稍后再试");
    }
    let mut error = None;
    update(hwnd, |c| {
        let view = &mut c.editor.recognition;
        if translating(view) {
            error = Some("请等当前翻译完成");
        } else if view.supplements >= LIMIT {
            error = Some("本图补识别已达上限");
        } else if view.marks.active() {
            view.scan = Some(Frame::default());
        }
    });
    if let Some(message) = error {
        notice(hwnd, message);
    }
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

fn cancel(hwnd: HWND) {
    update(hwnd, |c| c.editor.recognition.scan = None);
    unsafe {
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

fn crop(c: &Canvas, r: Area) -> Option<Area> {
    let image = c.pin_view();
    let size = c.selection;
    if r.w < 4 || r.h < 4 || image.w < 1 || image.h < 1 {
        return None;
    }
    let axis = |v: i32, offset: i32, source: i32, view: i32, up: bool| {
        let n = i64::from((v - offset).clamp(0, view)) * i64::from(source);
        ((n + if up { i64::from(view - 1) } else { 0 }) / i64::from(view)) as i32
    };
    let x = axis(r.x, image.x, size.w, image.w, false);
    let y = axis(r.y, image.y, size.h, image.h, false);
    let w = axis(r.x + r.w, image.x, size.w, image.w, true) - x;
    let h = axis(r.y + r.h, image.y, size.h, image.h, true) - y;
    (w >= 4 && h >= 4).then_some(Area { x, y, w, h })
}

pub(super) fn event(hwnd: HWND, msg: u32, wp: usize, p: Pt) -> bool {
    match msg {
        WM_SETCURSOR => unsafe {
            SetCursor(LoadCursorW(null_mut(), IDC_CROSS));
        },
        WM_LBUTTONDOWN => {
            update(hwnd, |c| {
                if let Some(frame) = &mut c.editor.recognition.scan {
                    frame.origin = Some(p);
                }
            });
            unsafe {
                SetCapture(hwnd);
                if GetCapture() != hwnd {
                    cancel(hwnd);
                }
            }
        }
        WM_MOUSEMOVE if unsafe { GetCapture() == hwnd } => {
            update(hwnd, |c| {
                if let Some(frame) = &mut c.editor.recognition.scan
                    && let Some(origin) = frame.origin
                {
                    frame.rect = area(origin, p, c.screen);
                }
            });
            unsafe {
                InvalidateRect(hwnd, null_mut(), 0);
            }
        }
        WM_LBUTTONUP => {
            let rect = CANVASES.with_borrow(|all| {
                let c = all.get(&hwnd)?;
                let origin = c.editor.recognition.scan.as_ref()?.origin?;
                crop(c, area(origin, p, c.screen))
            });
            let valid = unsafe { GetCapture() == hwnd } && session::foreground(hwnd);
            cancel(hwnd);
            if !valid {
                return true;
            }
            let Some(id) = pin::interactive_id(hwnd) else {
                return true;
            };
            if JOB.with_borrow(|job| job.is_some()) {
                notice(hwnd, "正在识别图片，请稍后再试");
                return true;
            }
            let source = CANVASES.with_borrow(|all| Snapshot::region(all.get(&hwnd)?, rect?));
            if let Some(image) = source {
                launch(hwnd, id, image.into(), false, false, rect, None);
            } else {
                notice(hwnd, "请框选大小合适的文字区域");
            }
        }
        WM_RBUTTONDOWN => cancel(hwnd),
        WM_KEYDOWN if wp == VK_ESCAPE as usize => cancel(hwnd),
        WM_SIZE | WM_CAPTURECHANGED | WM_KILLFOCUS | WM_CANCELMODE => {
            cancel(hwnd);
            return false;
        }
        WM_MOUSEWHEEL | WM_LBUTTONDBLCLK | WM_RBUTTONUP | WM_MOUSEMOVE | WM_KEYDOWN | WM_KEYUP => {}
        _ => return false,
    }
    true
}

fn duplicate(a: Area, b: Area) -> bool {
    let w = ((a.x + a.w).min(b.x + b.w) - a.x.max(b.x)).max(0);
    let h = ((a.y + a.h).min(b.y + b.h) - a.y.max(b.y)).max(0);
    let size = (a.w * a.h).min(b.w * b.h);
    size > 0 && i64::from(w) * i64::from(h) * 100 >= i64::from(size) * 65
}

pub(super) fn merge(view: &mut View, region: Area, result: Answer) -> Result<(), &'static str> {
    // A retry may have started while the asynchronous crop was being read.
    // Do not move a pending reply to a different paragraph.
    if translating(view) {
        return Err("请等当前翻译完成");
    }
    let text = result.map_err(|why| {
        if why.starts_with("没有识别到文字") {
            "所选区域未识别到文字"
        } else {
            "局部识别失败，请重试"
        }
    })?;
    let base = view.result.as_mut().ok_or(ERROR)?;
    let mut units = base.text.encode_utf16().count();
    let first_new = base.lines.len();
    for (mut r, line) in text.lines {
        if r.w <= 0 || r.h <= 0 {
            continue;
        }
        r.x += region.x;
        r.y += region.y;
        if base
            .lines
            .iter()
            .any(|(a, v)| *a == r || (*v == line && duplicate(*a, r)))
        {
            continue;
        }
        if line.len() > 1000
            || view.supplements + base.lines.len() - first_new >= LIMIT
            || base.lines.len() >= 2048
            || units + 2 + line.len() > 32768
        {
            // Never report a partial crop as successfully recognized.
            base.lines.truncate(first_new);
            return Err("补识别后文字过长，已保留原内容");
        }
        units += line.len() + 2;
        base.lines.push((r, line));
    }
    if base.lines.len() == first_new {
        return Err("所选区域未识别到新文字");
    }
    let count = view.supplements + base.lines.len() - first_new;
    match paragraphs::supplement(&base.lines, count, first_new, view.translated.as_mut()) {
        Ok(text) => {
            base.text = text;
            view.supplements = count;
            Ok(())
        }
        Err(reason) => {
            base.lines.truncate(first_new);
            Err(reason)
        }
    }
}
