//! A translation receives only OCR lines. Geometry comes exclusively from the
//! pin's immutable recognition result, never from the provider.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const FAILED: &str = "翻译失败，已保留原文";
const UNCONFIGURED: &str = "请先配置翻译模型，已保留原文";
const PARTIAL: &str = "部分段落未能翻译，已保留原文";
const MAX_JOBS: usize = 2;
type Fault = &'static str;
enum Event {
    Begin(paragraphs::Translation),
    Blocks(usize, Vec<(usize, String)>, Option<Fault>),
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
    allowed(true).err().unwrap_or_else(|| describe(&message))
}

// Only locally generated messages may cross the review pipe. Never surface
// a response body, the supplied text, a URL or a provider's custom headers.
fn describe(message: &str) -> Fault {
    if message.contains("配置") || message.contains("禁用") {
        return UNCONFIGURED;
    }
    if message.starts_with("模型服务返回 HTTP 504") {
        return "翻译网关超时（HTTP 504），请稍后补译";
    }
    if message.starts_with("模型服务返回 HTTP ") {
        return "翻译服务请求失败，请检查模型和接口设置";
    }
    if message.starts_with("无法连接模型服务") || message == "连接中断" {
        return "无法连接翻译服务，请检查网络或代理";
    }
    const KNOWN: &[Fault] = &[
        crate::ai::DESTINATION_CHANGED,
        "模型服务拒绝访问，请检查 API 密钥和模型权限",
        "模型服务额度不足或请求频繁，请稍后重试",
        "未找到模型或接口，请检查 API 地址、协议和模型 ID",
        "供应商地址发生重定向，请填写最终 API 地址",
        "无法解析供应商地址",
        "供应商连接的安全证书无效",
        "连接超时，请稍后重试",
        "模型服务响应超时",
        "翻译超时，已保留原文",
        "翻译结果过大，已保留原文",
        "译文被截断，已保留原文",
        "译文无法与识别文字对应，已保留原文",
        "识别内容过长，已保留原文",
    ];
    KNOWN
        .iter()
        .copied()
        .find(|&s| s == message)
        .unwrap_or(FAILED)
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
    let (plan, mut initial) = paragraphs::Plan::new(source, supplements);
    let ranges = plan.ranges.into_iter().enumerate().collect::<Vec<_>>();
    remember_inputs(&mut initial, &ranges);
    emit(Event::Begin(initial));
    run(
        &plan.segments,
        &ranges,
        None,
        cancelled,
        |done, changes, hint| {
            emit(Event::Blocks(done, changes, hint));
        },
    )
}

type Span = (usize, std::ops::Range<usize>);

fn remember_inputs(t: &mut paragraphs::Translation, ranges: &[Span]) {
    for (index, range) in ranges {
        if !range.is_empty() {
            t.audit_sent(*index);
        }
    }
}

// A stable paragraph index may own multiple fragments spanning batches.
// Publish each whole paragraph once, even if a later request fails.
fn settled(
    ranges: &[Span],
    next: &mut usize,
    through: usize,
    parts: &[String],
) -> Vec<(usize, String)> {
    let mut changes = Vec::new();
    while let Some((i, range)) = ranges.get(*next).filter(|(_, r)| r.end <= through) {
        if let Some(text) = parts.get(range.clone()).and_then(paragraphs::joined) {
            changes.push((*i, text));
        }
        *next += 1;
    }
    changes
}

fn run(
    segments: &[String],
    ranges: &[Span],
    expected: Option<&crate::ai::vision::Destination>,
    cancelled: &AtomicBool,
    mut publish: impl FnMut(usize, Vec<(usize, String)>, Option<Fault>),
) -> Result<(), Fault> {
    if segments.is_empty() {
        return Err(FAILED);
    }
    let mut next = 0;
    crate::ai::translate_ocr(segments, expected, cancelled, |through, parts, hint| {
        let start = next;
        let changes = settled(ranges, &mut next, through, parts);
        if (next > start || hint.is_some()) && !cancelled.load(Ordering::Acquire) {
            publish(next, changes, hint);
        }
    })
    .map_err(reason)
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
                    .unwrap_or(if is_retry {
                        Event::Retry(Err(FAILED))
                    } else {
                        Event::Finish(Err(FAILED))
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
    if protect_proof(hwnd) {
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
        view.translation_issue = None;
        c.editor.status = None;
    });
    unsafe { InvalidateRect(hwnd, null_mut(), 0) };
}

pub(super) fn start_selected(
    hwnd: HWND,
    id: u64,
    mut t: paragraphs::Translation,
) -> Result<(), Fault> {
    allowed(true)?;
    let target = t.destination().cloned().ok_or(FAILED)?;
    let indices = confirmed(&t);
    let (segments, ranges) = retry_input(&t, &indices);
    if indices.is_empty()
        || indices.len() != t.eligible()
        || ranges.iter().any(|(_, r)| r.is_empty())
        || segments.len() > 2048
    {
        return Err("识别内容过长，已保留原文");
    }
    remember_inputs(&mut t, &ranges);
    submit(hwnd, id, None, move |cancelled, emit| {
        Event::Finish(run(
            &segments,
            &ranges,
            Some(&target),
            cancelled,
            |done, changes, hint| {
                emit(Event::Blocks(done, changes, hint));
            },
        ))
    })?;
    update(hwnd, |c| {
        let view = &mut c.editor.recognition;
        *view.layout.get_mut() = overlay::Layout::default();
        view.progress = Some((0, indices.len()));
        view.translated = Some(t);
        view.translating = true;
        view.show_translation = true;
        view.mode = DisplayMode::Overlay;
        view.translation_issue = None;
        c.editor.status = None;
    });
    unsafe { InvalidateRect(hwnd, null_mut(), 0) };
    Ok(())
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
        .filter(|(i, p)| {
            !p.busy
                && !p.skipped
                && t.permitted_text(*i).is_some()
                && requested.map_or(p.missing(), |n| n == *i)
        })
        .map(|(i, _)| i)
        .take(paragraphs::MAX_PARAGRAPHS)
        .collect()
}

fn confirmed(t: &paragraphs::Translation) -> Vec<usize> {
    t.paragraphs
        .iter()
        .enumerate()
        .filter_map(|(i, p)| (!p.busy && !p.skipped && t.permitted_text(i).is_some()).then_some(i))
        .take(paragraphs::MAX_PARAGRAPHS)
        .collect()
}

// Construct context only from eligible paragraphs. Filtering the full plan
// after segmentation would still expose adjacent skipped text to the model.
fn retry_input(t: &paragraphs::Translation, indices: &[usize]) -> (Vec<String>, Vec<Span>) {
    let mut segments = Vec::new();
    let ranges = indices
        .iter()
        .filter_map(|&index| {
            if t.paragraphs.get(index)?.skipped {
                return None;
            }
            Some((
                index,
                paragraphs::segment(t.permitted_text(index)?, &mut segments),
            ))
        })
        .collect();
    (segments, ranges)
}

fn start_retry(hwnd: HWND, id: u64, requested: Option<usize>) -> Result<(), Fault> {
    allowed(true)?;
    if PENDING.with_borrow(|jobs| {
        jobs.iter()
            .any(|job| job.hwnd == hwnd && job.id == id && !job.cancelled.load(Ordering::Acquire))
    }) {
        return Err("正在翻译，请稍后再试");
    }
    // A single explicit retry may replace a successful translation. A bulk
    // retry sends only missing text; never include old edits as context.
    let (indices, segments, ranges, target, outside) = CANVASES
        .with_borrow(|all| {
            let c = all.get(&hwnd)?;
            let view = &c.editor.recognition;
            if !c.pinned || c.editor.pin.id != id || !view.visible || view.translating {
                return None;
            }
            let t = view.translated.as_ref()?;
            let indices = candidates(t, requested);
            let (segments, ranges) = retry_input(t, &indices);
            let outside = requested.is_some_and(|i| t.permitted_text(i).is_none());
            Some((indices, segments, ranges, t.destination().cloned(), outside))
        })
        .ok_or("无法翻译此段")?;
    if outside {
        return Err(platform_win::locale::pick(
            "此段不在本次选文中，请回到贴图重新选段",
            "This passage was not selected. Return to the pin and choose Reselect.",
            "此段不在本次選文中，請回到貼圖重新選段",
        ));
    }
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
    let sent = ranges.clone();
    submit(hwnd, id, Some(retry), move |cancelled, emit| {
        let mut replacement = Vec::new();
        let outcome = run(
            &segments,
            &ranges,
            target.as_ref(),
            cancelled,
            |done, changes, hint| {
                if requested.is_none() {
                    emit(Event::Blocks(done, changes, hint));
                } else {
                    // A retranslation only replaces a previous edit on success.
                    replacement.extend(changes);
                    if hint.is_some() {
                        emit(Event::Blocks(0, Vec::new(), hint));
                    }
                }
            },
        );
        Event::Retry(outcome.map(|()| replacement))
    })?;
    update(hwnd, |c| {
        c.editor.recognition.translation_issue = None;
        if let Some(t) = c.editor.recognition.translated.as_mut() {
            remember_inputs(t, &sent);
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

fn apply_progress(
    t: &mut paragraphs::Translation,
    retry: Option<&Retry>,
    done: usize,
    changes: Vec<(usize, String)>,
) {
    if let Some(Retry::Missing(indices)) = retry {
        for &i in indices.iter().take(done) {
            t.paragraphs[i].busy = false;
        }
    }
    if !changes.is_empty() && retry.is_none() {
        t.apply_confirmed(changes);
    } else if !changes.is_empty() {
        t.apply(changes);
    }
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
                Ok(changes) if !changes.is_empty() => t.apply(changes),
                Ok(_) => {}
                Err(reason) => return Some(reason),
            }
            (t.failed != 0).then_some(PARTIAL)
        }
    }
}

pub(super) fn cancel(hwnd: HWND) {
    PENDING.with_borrow(|jobs| {
        for job in jobs.iter().filter(|job| job.hwnd == hwnd) {
            job.cancelled.store(true, Ordering::Release);
        }
    });
    update(hwnd, |c| clear_pending(&mut c.editor.recognition));
}

fn clear_pending(view: &mut View) {
    view.translation_issue = None;
    if view.translating {
        // The selected text and destination remain the upper bound on all
        // retries, even if the user closes the overlay before the first batch.
        if view
            .translated
            .as_ref()
            .is_none_or(|t| t.destination().is_none())
        {
            view.translated = None;
        }
        view.show_translation = false;
    }
    if let Some(t) = &mut view.translated {
        t.discard_pending_audits();
        for p in &mut t.paragraphs {
            p.busy = false;
        }
    }
    view.translating = false;
    view.progress = None;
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
                Event::Blocks(done, changes, hint) => {
                    let Some(t) = &mut view.translated else {
                        return;
                    };
                    if retry.is_none() {
                        view.progress = Some((done, t.eligible()));
                    }
                    apply_progress(t, retry.as_ref(), done, changes);
                    failure = hint;
                }
                Event::Finish(result) => {
                    view.translating = false;
                    view.progress = None;
                    failure = result.err();
                    if let Some(t) = &mut view.translated {
                        t.discard_pending_audits();
                        if t.failed == t.eligible() {
                            failure = Some(failure.unwrap_or(FAILED));
                        } else if t.failed != 0 {
                            failure = Some(failure.unwrap_or(PARTIAL));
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
                    t.discard_pending_audits();
                }
            }
            view.translation_issue = failure;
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
