//! A scan is scoped to one live editor and its private reply channel.
//! Unlike capture OCR it never creates a pin, writes history or copies text.
use super::*;
#[cfg(test)]
mod tests;
use crate::{
    local_ocr::{Image, privacy::Mask},
    settings::PrivacyRules,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};

const TIMER: usize = 106;
const FAILED: &str = "隐私识别失败，未涂抹";
const MISSING: &str = "缺少文字位置，请手动涂抹";
const CHANGED: &str = "截图已变化，请重新识别隐私信息";
const RUNNING: &str = "正在本地识别隐私信息，Esc 取消";
pub(super) const APPLIED: &str = "已涂抹匹配区域，请复核 · Ctrl+Z 撤销";

type Answer = Result<Vec<Mask>, &'static str>;
static ACTIVE: AtomicBool = AtomicBool::new(false);

// Cancellation of a native engine can take time. Do not queue snapshots
// behind it if another editor starts scanning in the meantime.
struct Worker;
impl Worker {
    fn acquire() -> Result<Self, &'static str> {
        ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Worker)
            .map_err(|_| "隐私识别正在运行，请稍后重试")
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}

pub(super) struct Job {
    bitmap: HBITMAP,
    crop: Area,
    revision: u64,
    cancel: Arc<AtomicBool>,
    reply: Receiver<Answer>,
    review: Option<share::Intent>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

fn scan(snapshot: Snapshot, rules: PrivacyRules, cancel: &AtomicBool) -> Answer {
    let (w, h, bytes) = snapshot.frame();
    let image = Image::bgra(w, h, bytes, true, [0, 0, w, h], cancel)?;
    drop(snapshot);
    image.privacy_regions(cancel, rules)
}

fn begin(c: &Canvas, rules: PrivacyRules) -> Result<Box<Job>, &'static str> {
    if !rules.any() {
        return Err("请在「设置 → 截图与保存」开启隐私涂抹类型");
    }
    ocr::allowed(false)?;
    let worker = Worker::acquire()?;
    // Visible content at source resolution, including text annotations,
    // excluding the toolbar, pointer, output frame and selection handles.
    let snapshot = Snapshot::render(c).ok_or(FAILED)?;
    let (send, reply) = mpsc::sync_channel(1);
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    std::thread::Builder::new()
        .name("privacy-ocr".into())
        .spawn(move || {
            let result = scan(snapshot, rules, &flag);
            drop(worker);
            let _ = send.send(result);
        })
        .map_err(|_| FAILED)?;
    Ok(Box::new(Job {
        bitmap: c.bmp,
        crop: c.selection,
        revision: c.editor.content_key(),
        cancel,
        reply,
        review: None,
    }))
}

pub(super) fn start(hwnd: HWND, review: bool) {
    let rules = PrivacyRules::load();
    let intent = if review {
        match share::begin(hwnd, rules) {
            Ok(intent) => Some(intent),
            Err(reason) => {
                update(hwnd, |c| feedback(hwnd, c, reason));
                return;
            }
        }
    } else {
        None
    };
    let mut manual = false;
    update(hwnd, |c| {
        if c.pinned || !c.editing || c.editor.busy() || c.editor.tool == Tool::Watermark {
            return;
        }
        unsafe {
            KillTimer(hwnd, FEEDBACK);
        }
        match begin(c, rules) {
            Ok(mut job) if unsafe { SetTimer(hwnd, TIMER, 50, None) } != 0 => {
                job.review = intent;
                c.editor.privacy = Some(job);
                c.editor.status = Some(RUNNING);
                c.editor.hover_tool = None;
            }
            result => {
                manual = review;
                feedback(hwnd, c, result.err().unwrap_or(FAILED));
            }
        }
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    });
    if manual && let Some(intent) = intent {
        share::preview(hwnd, intent, share::Scan::Manual);
    }
}

fn region(crop: Area, mask: Mask) -> Result<Area, &'static str> {
    let [l, t, r, b] = mask.bounds;
    if l >= r || t >= b || r > crop.w as u32 || b > crop.h as u32 {
        return Err(MISSING);
    }
    // OCR boxes are often tight around the ink. Pad for antialiasing and
    // coordinate rounding, staying inside the actual crop.
    let pad = (b - t).div_ceil(8).clamp(2, 12);
    let left = l.saturating_sub(pad.min(mask.max_pad[0]));
    let top = t.saturating_sub(pad);
    Ok(Area {
        x: crop.x + left as i32,
        y: crop.y + top as i32,
        w: ((r + pad.min(mask.max_pad[1])).min(crop.w as u32) - left) as i32,
        h: ((b + pad).min(crop.h as u32) - top) as i32,
    })
}

fn apply(c: &mut Canvas, job: &Job, result: Answer) -> Result<(), &'static str> {
    if job.cancel.load(Ordering::Acquire)
        || c.bmp != job.bitmap
        || !c.editing
        || c.pinned
        || c.selection != job.crop
        || c.editor.content_key() != job.revision
        || c.editor.busy()
        || c.editor.composing
        || reannotate::saving(c)
    {
        return Err(CHANGED);
    }
    let regions = result?
        .into_iter()
        .map(|b| region(job.crop, b))
        .collect::<Result<Vec<_>, _>>()?;
    c.editor.redact(&regions)?;
    c.caption.clear();
    c.notices.redactions = regions.len();
    Ok(())
}

fn feedback(hwnd: HWND, c: &mut Canvas, message: &'static str) {
    c.editor.status = Some(message);
    unsafe {
        SetTimer(hwnd, FEEDBACK, 4000, None);
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

fn poll(hwnd: HWND) {
    let mut finished = false;
    let mut review = None;
    update(hwnd, |c| {
        let Some(job) = c.editor.privacy.as_ref() else {
            unsafe {
                KillTimer(hwnd, TIMER);
            }
            return;
        };
        let answer = match job.reply.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(FAILED),
        };
        unsafe {
            KillTimer(hwnd, TIMER);
        }
        if let Some(job) = c.editor.privacy.take() {
            let empty = answer.as_ref().is_ok_and(Vec::is_empty);
            let result = apply(c, &job, answer);
            if let Some(intent) = job.review
                && result != Err(CHANGED)
            {
                review = Some((
                    intent,
                    match result {
                        Ok(()) => share::Scan::Applied(c.notices.redactions),
                        Err(_) if empty => share::Scan::NoMatches,
                        Err(_) => share::Scan::Manual,
                    },
                ));
            }
            let message = result.err().unwrap_or(APPLIED);
            feedback(hwnd, c, message);
            finished = true;
        }
    });
    if finished {
        resize::refresh_editor_cursor(hwnd);
    }
    if let Some((intent, scan)) = review {
        share::preview(hwnd, intent, scan);
    }
}

pub(super) fn event(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> bool {
    if msg == WM_TIMER && wp == TIMER {
        poll(hwnd);
        return true;
    }
    // Keep the editor responsive to Esc and paint, but don't let a fast
    // Ctrl+C, Enter or double-click ship the unprocessed snapshot.
    if !matches!(
        msg,
        WM_KEYDOWN
            | WM_CHAR
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
            | WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_LBUTTONUP
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_MOUSEMOVE
            | WM_IME_STARTCOMPOSITION
            | WM_CLOSE
    ) || !CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.editor.privacy.is_some()))
    {
        return false;
    }
    if (msg == WM_KEYDOWN && wp == VK_ESCAPE as usize && first_press(lp)) || msg == WM_CLOSE {
        unsafe {
            KillTimer(hwnd, TIMER);
        }
        update(hwnd, |c| {
            c.editor.privacy = None;
            feedback(hwnd, c, "识别已取消");
        });
        resize::refresh_editor_cursor(hwnd);
        return msg != WM_CLOSE;
    }
    true
}
