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
    Retry(Result<Vec<(usize, String)>, Fault>),
}
#[derive(Clone)]
enum Retry {
    One(usize),
    Missing(Vec<usize>),
}
struct Pending {
    hwnd: HWND,
    id: u64,
    cancelled: Arc<AtomicBool>,
    reply: Receiver<Event>,
    retry: Option<Retry>,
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
    } else {
        FAILED
    }
}

fn translate(
    source: Vec<(Area, Vec<u16>)>,
    supplements: usize,
    cancelled: &AtomicBool,
    emit: &impl Fn(Event),
) -> Result<(), Fault> {
    if cancelled.load(Ordering::Acquire) {
        return Err(FAILED);
    }
    let (plan, initial) = paragraphs::Plan::new(source, supplements);
    emit(Event::Begin(initial));
    if plan.segments.is_empty() {
        return Err(FAILED);
    }
    let mut next = 0;
    crate::ai::translate_ocr(&plan.segments, cancelled, |through, parts| {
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
    retry: Option<Retry>,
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
    let is_retry = retry.is_some();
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
                        if is_retry {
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
    let Some((source, supplements)) = CANVASES.with_borrow(|all| {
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
        Some((view.result.as_ref()?.lines.clone(), view.supplements))
    }) else {
        return;
    };
    if let Err(message) = submit(hwnd, id, None, move |cancelled, emit| {
        Event::Finish(translate(source, supplements, cancelled, &emit))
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
    start_retry(hwnd, id, Some(index))
}

pub(super) fn retry_missing(hwnd: HWND, id: u64) -> Result<(), Fault> {
    start_retry(hwnd, id, None)
}

fn candidates(t: &paragraphs::Translation, requested: Option<usize>) -> Vec<usize> {
    t.paragraphs
        .iter()
        .enumerate()
        .filter(|(i, p)| !p.busy && requested.map_or(p.translated.is_empty(), |n| n == *i))
        .map(|(i, _)| i)
        .take(paragraphs::MAX_PARAGRAPHS)
        .collect()
}

fn start_retry(hwnd: HWND, id: u64, requested: Option<usize>) -> Result<(), Fault> {
    allowed(true)?;
    // A single explicit retry may replace a successful translation. A bulk
    // retry sends only missing text; never include old edits as context.
    let (indices, segments, ranges) = CANVASES
        .with_borrow(|all| {
            let c = all.get(&hwnd)?;
            let view = &c.editor.recognition;
            if !c.pinned || c.editor.pin.id != id || !view.visible || view.translating {
                return None;
            }
            let t = view.translated.as_ref()?;
            let indices = candidates(t, requested);
            let mut segments = Vec::new();
            let ranges = indices
                .iter()
                .map(|&index| {
                    (
                        index,
                        paragraphs::segment(&t.paragraphs[index].source, &mut segments),
                    )
                })
                .collect::<Vec<_>>();
            Some((indices, segments, ranges))
        })
        .ok_or("无法翻译此段")?;
    if indices.is_empty() {
        return Err(if requested.is_some() {
            "无法翻译此段"
        } else {
            "没有待翻译的段落"
        });
    }
    if segments.is_empty() {
        return Err("段落过长，请手动编辑译文");
    }
    let retry = requested
        .map(Retry::One)
        .unwrap_or_else(|| Retry::Missing(indices.clone()));
    submit(hwnd, id, Some(retry), move |cancelled, _| {
        let outcome = crate::ai::translate_ocr(&segments, cancelled, |_, _| {})
            .map_err(reason)
            .map(|parts| {
                ranges
                    .into_iter()
                    .filter_map(|(i, range)| {
                        let text = paragraphs::joined(parts.get(range)?)?;
                        Some((i, text))
                    })
                    .collect()
            });
        Event::Retry(outcome)
    })?;
    update(hwnd, |c| {
        if let Some(t) = c.editor.recognition.translated.as_mut() {
            for index in indices {
                t.paragraphs[index].busy = true;
            }
        }
    });
    if requested.is_none() {
        review::refresh(hwnd, None);
    }
    Ok(())
}

fn finish_retry(
    t: &mut paragraphs::Translation,
    retry: &Retry,
    result: Result<Vec<(usize, String)>, Fault>,
) -> Option<Fault> {
    match retry {
        Retry::One(index) => {
            let index = *index;
            let p = t.paragraphs.get_mut(index).filter(|p| p.busy)?;
            p.busy = false;
            let failed = if p.translated.is_empty() {
                FAILED
            } else {
                "重译失败，已保留原内容"
            };
            let mut values = match result {
                Ok(values) => values,
                Err(reason) => return Some(if reason == FAILED { failed } else { reason }),
            };
            let Some((i, text)) = values.pop().filter(|(i, _)| *i == index) else {
                return Some(failed);
            };
            (!t.revise(i, &text, false)).then_some("译文过长，已保留原内容")
        }
        Retry::Missing(indices) => {
            for &i in indices {
                if let Some(p) = t.paragraphs.get_mut(i) {
                    p.busy = false;
                }
            }
            match result {
                Ok(changes) => t.apply(changes),
                Err(reason) => return Some(reason),
            }
            (t.failed != 0).then_some("部分段落未能翻译，已保留原文")
        }
    }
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
                job.retry.clone(),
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
        let initial_finished = matches!(event, Event::Finish(_));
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
                    let Some(retry) = &retry else {
                        return;
                    };
                    let Some(t) = &mut view.translated else {
                        return;
                    };
                    failure = finish_retry(t, retry, result);
                }
            }
            applied = true;
        });
        if applied {
            refresh_text(hwnd);
            match retry {
                Some(Retry::One(index)) => review::notify(hwnd, Some(index), failure, false),
                Some(Retry::Missing(_)) => review::refresh(hwnd, failure),
                None if initial_finished => super::translation_ready(hwnd),
                None => {}
            }
            if let Some(reason) = failure {
                notice(hwnd, reason);
            }
        }
    }
}

#[cfg(test)]
mod tests;
