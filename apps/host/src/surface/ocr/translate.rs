//! A translation receives only OCR lines. Geometry comes exclusively from the
//! pin's immutable recognition result, never from the provider.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const FAILED: &str = "翻译失败，已保留原文";
const UNCONFIGURED: &str = "请先配置翻译模型，已保留原文";
const MAX_JOBS: usize = 2;
type Fault = &'static str;
enum Event {
    Begin(paragraphs::Translation),
    Blocks(usize, Vec<(usize, String)>),
    Finish(Result<(), Fault>),
    Retry(Result<String, Fault>),
}
struct Pending {
    hwnd: HWND,
    id: u64,
    cancelled: Arc<AtomicBool>,
    reply: Receiver<Event>,
    retry: Option<usize>,
}
thread_local! {
    static PENDING: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
}

fn reason(message: String) -> Fault {
    if let Err(disabled) = allowed(true) {
        return disabled;
    }
    if message.contains("配置") || message.contains("禁用") {
        UNCONFIGURED
    } else if message.contains("目标语言") {
        "目标语言已更改，请重新翻译"
    } else {
        FAILED
    }
}

fn translate(
    source: Vec<(Area, Vec<u16>)>,
    cancelled: &AtomicBool,
    emit: &impl Fn(Event),
) -> Result<(), Fault> {
    if cancelled.load(Ordering::Acquire) {
        return Err(FAILED);
    }
    let target = crate::ai::defaults().map_err(reason)?.target_language;
    let (plan, initial) = paragraphs::Plan::new(source, target.clone());
    emit(Event::Begin(initial));
    if plan.segments.is_empty() {
        return Err(FAILED);
    }
    let mut next = 0;
    crate::ai::translate_ocr(&plan.segments, &target, cancelled, |through, parts| {
        let start = next;
        let mut changes = Vec::new();
        while let Some(range) = plan.ranges.get(next).filter(|r| r.end <= through) {
            if let Some(text) = parts.get(range.clone()).and_then(paragraphs::joined) {
                changes.push((next, text));
            }
            next += 1;
        }
        if next > start && !cancelled.load(Ordering::Acquire) {
            emit(Event::Blocks(next, changes));
        }
    })
    .map_err(reason)?;
    Ok(())
}

fn submit(
    hwnd: HWND,
    id: u64,
    retry: Option<usize>,
    work: impl FnOnce(&AtomicBool, &dyn Fn(Event)) -> Event + Send + 'static,
) -> Result<(), Fault> {
    // Even a cancelled request owns a slot until its transport exits.
    if PENDING.with_borrow(|jobs| jobs.len() >= MAX_JOBS) {
        return Err("正在翻译其他贴图，请稍后再试");
    }
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) } as usize;
    let (send, reply) = mpsc::sync_channel(4);
    let cancelled = Arc::new(AtomicBool::new(false));
    let stop = cancelled.clone();
    std::thread::Builder::new()
        .name("pin-translation".into())
        .spawn(move || {
            let emit = |event| {
                if send.send(event).is_ok() {
                    unsafe { PostMessageW(owner as HWND, READY, 0, 0) };
                }
            };
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&stop, &emit)))
                    .unwrap_or_else(|_| {
                        if retry.is_some() {
                            Event::Retry(Err(FAILED))
                        } else {
                            Event::Finish(Err(FAILED))
                        }
                    });
            emit(result);
        })
        .map_err(|_| "无法启动翻译，已保留原文")?;
    PENDING.with_borrow_mut(|jobs| {
        jobs.push(Pending {
            hwnd,
            id,
            cancelled,
            reply,
            retry,
        })
    });
    Ok(())
}

pub(super) fn start(hwnd: HWND, id: u64) {
    if !permit(hwnd, true) {
        return;
    }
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
    if let Err(message) = submit(hwnd, id, None, move |cancelled, emit| {
        Event::Finish(translate(source, cancelled, &emit))
    }) {
        return notice(hwnd, message);
    }
    update(hwnd, |c| {
        let view = &mut c.editor.recognition;
        view.translating = true;
        view.show_translation = true;
        view.progress = None;
        c.editor.status = None;
    });
    unsafe { InvalidateRect(hwnd, null_mut(), 0) };
}

pub(super) fn retry(hwnd: HWND, id: u64, index: usize) -> Result<(), Fault> {
    allowed(true)?;
    let (text, target) = CANVASES
        .with_borrow(|all| {
            let c = all.get(&hwnd)?;
            let view = &c.editor.recognition;
            if !c.pinned || c.editor.pin.id != id || !view.visible || view.translating {
                return None;
            }
            let t = view.translated.as_ref()?;
            let p = t.paragraphs.get(index)?;
            (!p.busy && (p.translated.is_empty() || p.edited))
                .then(|| (p.source.clone(), t.target.clone()))
        })
        .ok_or("无法翻译此段")?;
    let mut segments = Vec::new();
    if paragraphs::segment(&text, &mut segments).is_empty() {
        return Err("段落过长，请手动编辑译文");
    }
    submit(hwnd, id, Some(index), move |cancelled, _| {
        Event::Retry(
            crate::ai::translate_ocr(&segments, &target, cancelled, |_, _| {})
                .map_err(reason)
                .and_then(|parts| paragraphs::joined(&parts).ok_or(FAILED)),
        )
    })?;
    update(hwnd, |c| {
        if let Some(p) = c
            .editor
            .recognition
            .translated
            .as_mut()
            .and_then(|t| t.paragraphs.get_mut(index))
        {
            p.busy = true;
        }
    });
    Ok(())
}

pub(super) fn cancel(hwnd: HWND) {
    PENDING.with_borrow(|jobs| {
        for job in jobs.iter().filter(|job| job.hwnd == hwnd) {
            job.cancelled.store(true, Ordering::Release);
        }
    });
    update(hwnd, |c| {
        let view = &mut c.editor.recognition;
        if view.translating {
            view.translated = None;
            view.show_translation = false;
        }
        if let Some(t) = &mut view.translated {
            for p in &mut t.paragraphs {
                p.busy = false;
            }
        }
        view.translating = false;
        view.progress = None;
    });
}

pub(super) fn poll() {
    // Commit on the window thread only. Release the queue borrow before
    // notifying an edit control or a reviewer, which can re-enter us.
    while let Some((hwnd, id, retry, cancelled, event)) = PENDING.with_borrow_mut(|jobs| {
        for index in 0..jobs.len() {
            let job = &jobs[index];
            let event = match job.reply.try_recv() {
                Ok(event) => event,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(mpsc::TryRecvError::Disconnected) if job.retry.is_some() => {
                    Event::Retry(Err(FAILED))
                }
                Err(mpsc::TryRecvError::Disconnected) => Event::Finish(Err(FAILED)),
            };
            let terminal = matches!(event, Event::Finish(_) | Event::Retry(_));
            let item = (
                job.hwnd,
                job.id,
                job.retry,
                job.cancelled.load(Ordering::Acquire),
                event,
            );
            if terminal {
                jobs.swap_remove(index);
            }
            return Some(item);
        }
        None
    }) {
        if cancelled {
            continue;
        }
        let mut failure = None;
        let mut applied = false;
        update(hwnd, |c| {
            let view = &mut c.editor.recognition;
            if !c.pinned || c.editor.pin.id != id || (!view.translating && retry.is_none()) {
                return;
            }
            match event {
                Event::Begin(initial) => {
                    *view.layout.get_mut() = overlay::Layout::default();
                    view.progress = Some((0, initial.paragraphs.len()));
                    view.translated = Some(initial);
                }
                Event::Blocks(done, changes) => {
                    let Some(t) = &mut view.translated else {
                        return;
                    };
                    t.apply(changes);
                    view.progress = Some((done, t.paragraphs.len()));
                }
                Event::Finish(result) => {
                    view.translating = false;
                    view.progress = None;
                    failure = result.err();
                    if let Some(t) = &view.translated {
                        if t.failed == t.paragraphs.len() {
                            failure = Some(failure.unwrap_or(FAILED));
                        } else if t.failed != 0 {
                            failure = Some("部分段落未能翻译，已保留原文");
                        }
                    } else {
                        view.show_translation = false;
                    }
                }
                Event::Retry(result) => {
                    let Some(index) = retry else { return };
                    let Some(t) = &mut view.translated else {
                        return;
                    };
                    let Some(p) = t.paragraphs.get_mut(index).filter(|p| p.busy) else {
                        return;
                    };
                    p.busy = false;
                    match result {
                        Ok(text) => {
                            if !t.revise(index, &text, false) {
                                failure = Some("译文过长，已保留原内容");
                            }
                        }
                        Err(message) => failure = Some(message),
                    }
                }
            }
            applied = true;
        });
        if applied {
            refresh_text(hwnd);
            if retry.is_some() {
                review::notify(hwnd, retry, failure, false);
            }
            if let Some(reason) = failure {
                notice(hwnd, reason);
            }
        }
    }
}
