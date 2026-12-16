//! A translation receives only OCR lines. Geometry comes exclusively from the
//! pin's immutable recognition result, never from the provider.
use super::*;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

type Translator = fn(&[String], &AtomicBool) -> Result<Vec<String>, String>;
static TRANSLATOR: OnceLock<Translator> = OnceLock::new();
const FAILED: &str = "翻译失败，已保留原文";
const UNCONFIGURED: &str = "请先配置翻译模型，已保留原文";
const MAX_JOBS: usize = 2;
const MAX_UNITS: usize = 96 * 1024;

pub(crate) fn set_translator(f: Translator) {
    let _ = TRANSLATOR.set(f);
}

struct Pending {
    hwnd: HWND,
    id: u64,
    cancelled: Arc<AtomicBool>,
    reply: Receiver<Answer>,
}
thread_local! {
    static PENDING: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
}

fn translate(
    provider: Translator,
    source: Vec<(Area, Vec<u16>)>,
    cancelled: &AtomicBool,
) -> Answer {
    if cancelled.load(Ordering::Acquire) {
        return Err(FAILED);
    }
    let lines = source
        .iter()
        .map(|(_, text)| String::from_utf16_lossy(text))
        .collect::<Vec<_>>();
    let values = provider(&lines, cancelled).map_err(|_| FAILED)?;
    if cancelled.load(Ordering::Acquire)
        || values.len() != source.len()
        || values.iter().all(|s| s.trim().is_empty())
    {
        return Err(FAILED);
    }
    let mut out = ResultText {
        text: String::new(),
        lines: Vec::with_capacity(source.len()),
    };
    let mut remaining = MAX_UNITS;
    for (((area, _), original), value) in source.into_iter().zip(lines).zip(values) {
        if value.len() > MAX_UNITS * 3 || value.contains('\0') {
            return Err(FAILED);
        }
        let line = if value.trim().is_empty() {
            original
        } else {
            value
                .trim()
                .replace(['\r', '\n', '\u{2028}', '\u{2029}'], " ")
        };
        let utf16 = line.encode_utf16().collect::<Vec<_>>();
        remaining = remaining.checked_sub(utf16.len() + 2).ok_or(FAILED)?;
        if !out.text.is_empty() {
            out.text.push_str("\r\n");
        }
        out.text.push_str(&line);
        out.lines.push((area, utf16));
    }
    Ok(out)
}

pub(super) fn start(hwnd: HWND, id: u64) {
    let Some(source) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let view = &c.editor.recognition;
        if !c.pinned
            || c.editor.pin.id != id
            || !view.visible
            || view.translating
            || view.translated.is_some()
        {
            return None;
        }
        Some(view.result.as_ref()?.lines.clone())
    }) else {
        return;
    };
    let Some(&provider) = TRANSLATOR.get() else {
        return notice(hwnd, UNCONFIGURED);
    };
    // A cancelled request still owns a slot until its transport exits.
    if PENDING.with_borrow(|jobs| jobs.len() >= MAX_JOBS) {
        return notice(hwnd, "正在翻译其他贴图，请稍后再试");
    }
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) } as usize;
    let (send, reply) = mpsc::sync_channel(1);
    let cancelled = Arc::new(AtomicBool::new(false));
    let stop = cancelled.clone();
    if std::thread::Builder::new()
        .name("pin-translation".into())
        .spawn(move || {
            let answer = std::panic::catch_unwind(|| translate(provider, source, &stop))
                .unwrap_or(Err(FAILED));
            if send.send(answer).is_ok() {
                unsafe { PostMessageW(owner as HWND, READY, 0, 0) };
            }
        })
        .is_err()
    {
        return notice(hwnd, "无法启动翻译，已保留原文");
    }
    PENDING.with_borrow_mut(|jobs| {
        jobs.push(Pending {
            hwnd,
            id,
            cancelled,
            reply,
        })
    });
    update(hwnd, |c| {
        c.editor.recognition.translating = true;
        c.editor.status = None;
    });
    unsafe { InvalidateRect(hwnd, null_mut(), 0) };
}

pub(super) fn cancel(hwnd: HWND) {
    PENDING.with_borrow(|jobs| {
        for job in jobs.iter().filter(|job| job.hwnd == hwnd) {
            job.cancelled.store(true, Ordering::Release);
        }
    });
    update(hwnd, |c| c.editor.recognition.translating = false);
}

pub(super) fn poll() {
    // Only the UI thread commits results. Never hold the job list while
    // notifying a child EDIT, which may synchronously re-enter window code.
    while let Some((job, result)) = PENDING.with_borrow_mut(|jobs| {
        for index in 0..jobs.len() {
            let result = match jobs[index].reply.try_recv() {
                Ok(value) => value,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(mpsc::TryRecvError::Disconnected) => Err(FAILED),
            };
            return Some((jobs.swap_remove(index), result));
        }
        None
    }) {
        if job.cancelled.load(Ordering::Acquire) {
            continue;
        }
        let mut applied = false;
        let mut failure = None;
        update(job.hwnd, |c| {
            let view = &mut c.editor.recognition;
            if !c.pinned || c.editor.pin.id != job.id || !view.translating {
                return;
            }
            view.translating = false;
            applied = true;
            match result {
                Ok(translated) => {
                    view.translated = Some(translated);
                    view.show_translation = true;
                }
                Err(reason) => failure = Some(reason),
            }
        });
        if let Some(reason) = failure {
            notice(job.hwnd, reason);
        } else if applied {
            refresh_text(job.hwnd);
        }
    }
}
