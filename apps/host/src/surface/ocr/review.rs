//! A reviewer belongs to the OCR view that spawned it. Replacing that
//! view tears down both pipe endpoints and the child job in one step.
use super::*;
use crate::{
    comparison::{ReadingPosition, Request, Row, Update},
    ui_process::UiChild,
};
use std::io::Write;
mod outbox;

pub(super) struct Session {
    child: UiChild,
    send: outbox::Sender,
    inbox: Receiver<Request>,
    // Set only once the reader has painted and this session has hidden the
    // original. A failed start must never reveal a pin hidden by another tool.
    presented: Option<HWND>,
}

pub(in crate::surface) fn reader(c: &Canvas) -> Option<u32> {
    if let Some(proof) = &c.editor.recognition.proof {
        return proof.pid();
    }
    let review = c.editor.recognition.review.as_ref()?;
    (!review.child.exited()).then(|| review.child.id())
}

pub(super) fn at_limit() -> bool {
    CANVASES.with_borrow(|all| all.values().filter_map(reader).take(3).count() == 3)
}

pub(super) fn limit_message() -> &'static str {
    platform_win::locale::pick(
        "请先关闭其他对照或校对窗口",
        "Close another comparison or passage review first.",
        "請先關閉其他對照或校對視窗",
    )
}

fn row(c: &Canvas, p: &paragraphs::Paragraph) -> Row {
    // Bound colour reads on long, mostly off-screen documents. Unclassified
    // entries still retain all source text and their original structural role.
    let link = p.lines[0] < paragraphs::MAX_PARAGRAPHS
        && matches!(p.role(), "list" | "body")
        && c.editor.recognition.layout.borrow_mut().is_link(c.dc, p);
    Row {
        id: p.lines[0],
        bounds: [p.bounds.x, p.bounds.y, p.bounds.w, p.bounds.h],
        kind: match (link, p.role()) {
            (true, "list") => "list-link",
            (true, _) => "link",
            (_, role) => role,
        }
        .into(),
        source: p.source.clone(),
        translation: if p.skipped {
            String::new()
        } else {
            String::from_utf16_lossy(&p.translated)
        },
        skipped: p.skipped,
        edited: !p.skipped && p.edited,
        busy: p.busy,
        restorable: !p.skipped && p.manual.is_some() && !p.edited,
        audit: if p.busy || p.skipped || p.missing() {
            None
        } else {
            p.audit.clone()
        },
    }
}

impl Session {
    fn spawn(
        host: HWND,
        open: impl FnOnce(&UiChild) -> std::io::Result<Update>,
    ) -> std::io::Result<Self> {
        let program = std::env::current_exe()?.with_file_name("highlighter-native.exe");
        let mut child = UiChild::spawn(&program, &["--paragraph-review"], true)?;
        let start = open(&child)?;
        let mut output = child.stdin.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
        let mut input = child.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
        let dest = host as usize;
        if matches!(&start, Update::Open { activate: true, .. }) {
            unsafe {
                AllowSetForegroundWindow(child.id());
            }
        }
        let (send, outgoing) = outbox::channel();
        let (commands, inbox) = mpsc::sync_channel::<Request>(8);
        std::thread::Builder::new()
            .name("paragraph-display".into())
            .spawn(move || {
                if output
                    .write_all(platform_win::session::PARAGRAPH_PROTOCOL)
                    .is_err()
                    || start.send(&mut output).is_err()
                {
                    return;
                }
                let _ = outgoing.write_to(&mut output);
            })?;
        std::thread::Builder::new()
            .name("paragraph-edits".into())
            .spawn(move || {
                while let Ok(action) = Request::receive(&mut input) {
                    if commands.send(action).is_err() {
                        break;
                    }
                    unsafe {
                        PostMessageW(dest as HWND, READY, 0, 0);
                    }
                }
                drop(commands);
                unsafe {
                    PostMessageW(dest as HWND, READY, 0, 0);
                }
            })?;
        Ok(Self {
            child,
            send,
            inbox,
            presented: None,
        })
    }
}

pub(super) fn open(hwnd: HWND, paragraph: Option<usize>) {
    // The source pin remains interactive during the first frame handoff.
    if let Some(i) = paragraph
        && CANVASES.with_borrow(|all| {
            all.get(&hwnd).is_some_and(|c| {
                let v = &c.editor.recognition;
                v.mode == DisplayMode::Compare
                    && v.review.as_ref().is_some_and(|s| !s.child.exited())
            })
        })
    {
        scroll(hwnd, i);
        return;
    }
    show(hwnd, paragraph, true);
}
pub(super) fn automatic(hwnd: HWND) {
    show(hwnd, Some(0), false);
}

fn show(hwnd: HWND, paragraph: Option<usize>, activate: bool) {
    if protect_proof(hwnd) {
        return;
    }
    let Some(id) = pin::interactive_id(hwnd) else {
        return;
    };
    let Some((active, key, existing)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let v = &c.editor.recognition;
        if !v.visible || v.translating || !v.plain.is_null() || v.marks.active() {
            return None;
        }
        let t = v.translated.as_ref()?;
        let i = paragraph
            .or(t.active)
            .or(v.layout.borrow().overflow)
            .or_else(|| t.paragraphs.iter().position(|p| p.missing()))
            .unwrap_or(0);
        let existing = v
            .review
            .as_ref()
            .filter(|s| !s.child.exited())
            .map(|s| (s.child.id(), s.send.clone(), v.position));
        Some((i, t.paragraphs.get(i)?.lines[0], existing))
    }) else {
        return;
    };
    if existing.is_none() && at_limit() {
        return notice(hwnd, limit_message());
    }
    let Some(rect) = reading::window(hwnd) else {
        return notice(hwnd, "无法打开双语对照窗口");
    };
    if let Some((pid, send, position)) = existing {
        if activate {
            unsafe {
                AllowSetForegroundWindow(pid);
            }
        }
        if send.try_send(Update::Place(rect)).is_err()
            || send.try_send(Update::Focus(key, position)).is_err()
        {
            return notice(hwnd, "双语对照窗口暂时忙碌");
        }
    } else {
        let Some((resume, items, error)) = CANVASES.with_borrow(|all| {
            let c = all.get(&hwnd)?;
            let t = c.editor.recognition.translated.as_ref()?;
            Some((
                reading::resume_position(c, key, paragraph.is_some()),
                t.paragraphs.iter().map(|p| row(c, p)).collect(),
                c.editor.recognition.translation_issue.map(str::to_owned),
            ))
        }) else {
            return;
        };
        let Ok(snapshot) = snapshot::capture(hwnd) else {
            return notice(hwnd, "原图显示失败");
        };
        let Ok(session) = Session::spawn(unsafe { GetWindow(hwnd, GW_OWNER) }, |child| {
            Ok(Update::Open {
                owner: hwnd as usize,
                image: snapshot.share(child)?,
                activate,
                resume,
                rect,
                active: key,
                items,
                error,
            })
        }) else {
            return notice(hwnd, "无法打开双语对照窗口");
        };
        update(hwnd, |c| {
            if c.editor.pin.id == id {
                c.editor.recognition.review = Some(session)
            }
        });
    }
    update(hwnd, |c| {
        let v = &mut c.editor.recognition;
        v.show_translation = true;
        v.manual_mode |= activate;
        v.mode = DisplayMode::Compare;
    });
    focus(hwnd, active);
}

fn focus(hwnd: HWND, active: usize) {
    update(hwnd, |c| {
        let v = &mut c.editor.recognition;
        if v.mode != DisplayMode::Compare {
            return;
        }
        if let Some(t) = &mut v.translated
            && active < t.paragraphs.len()
        {
            t.active = Some(active);
        }
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn scroll(hwnd: HWND, index: usize) {
    let sent = CANVASES.with_borrow(|all| {
        let v = &all.get(&hwnd)?.editor.recognition;
        let key = v.translated.as_ref()?.paragraphs.get(index)?.lines[0];
        v.review.as_ref()?.send.try_send(Update::Scroll(key)).ok()
    });
    if sent.is_some() {
        focus(hwnd, index)
    }
}

fn belongs_to_child(window: HWND, child: &UiChild) -> bool {
    let mut pid = 0;
    unsafe {
        !window.is_null()
            && !child.exited()
            && GetWindowThreadProcessId(window, &mut pid) != 0
            && pid == child.id()
            && GetAncestor(window, GA_ROOT) == window
    }
}

impl View {
    pub(in crate::surface) fn review_window(&self) -> Option<HWND> {
        let s = self.review.as_ref()?;
        let hwnd = s.presented?;
        (self.mode == DisplayMode::Compare && belongs_to_child(hwnd, &s.child)).then_some(hwnd)
    }
}

fn batch_hidden(hwnd: HWND) -> bool {
    CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.editor.pin.batch_hidden))
}

fn ready(hwnd: HWND, window: HWND) {
    let pending = CANVASES.with_borrow(|all| {
        let v = &all.get(&hwnd)?.editor.recognition;
        let s = v.review.as_ref()?;
        (v.mode == DisplayMode::Compare && s.presented.is_none())
            .then_some(v.visible && belongs_to_child(window, &s.child))
    });
    let Some(valid) = pending else { return };
    let hidden = batch_hidden(hwnd);
    if !valid
        || session::hidden(hwnd)
        || unsafe { (!hidden && IsWindowVisible(hwnd) == 0) || IsWindowVisible(window) == 0 }
    {
        return close(hwnd);
    }
    // ShowWindow can dispatch nested messages. Do not hold a canvas borrow.
    update(hwnd, |c| {
        if let Some(s) = &mut c.editor.recognition.review {
            s.presented = Some(window);
        }
    });
    unsafe {
        if hidden {
            ShowWindowAsync(window, SW_HIDE);
        } else {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn reveal_pin(hwnd: HWND) {
    if !session::hidden(hwnd) && !batch_hidden(hwnd) && pin::interactive_id(hwnd).is_some() {
        unsafe {
            ShowWindow(hwnd, SW_SHOWNA);
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
}

fn return_to_pin(
    hwnd: HWND,
    original: bool,
    position: ReadingPosition,
    rect: [i32; 4],
    draft: bool,
) {
    let mut window = None;
    let mut keep = None;
    update(hwnd, |c| {
        let v = &mut c.editor.recognition;
        if v.mode != DisplayMode::Compare {
            return;
        }
        let Some(s) = &mut v.review else { return };
        window = s.presented.take();
        v.position = Some(position);
        v.manual_mode = true;
        v.show_translation = true;
        v.mode = if original {
            DisplayMode::Image
        } else {
            DisplayMode::Overlay
        };
        if let Some(t) = &mut v.translated {
            t.active = t
                .paragraphs
                .iter()
                .position(|p| p.lines.first() == Some(&position.active));
        }
        keep = Some(draft && s.send.try_send(Update::Hide).is_ok());
    });
    if let Some(reader) = window {
        let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(reader) };
        reading::resume_pin(hwnd, rect, dpi as i32, position);
        reveal_pin(hwnd);
    }
    if keep == Some(false) {
        close(hwnd)
    }
}

pub(super) fn hide(hwnd: HWND) {
    let mut failed = false;
    let mut reveal = false;
    update(hwnd, |c| {
        let v = &mut c.editor.recognition;
        if v.mode == DisplayMode::Compare {
            v.mode = DisplayMode::Overlay;
            if let Some(s) = &mut v.review {
                reveal = s.presented.take().is_some();
                failed = s.send.try_send(Update::Hide).is_err();
            }
        }
    });
    if failed {
        close(hwnd)
    }
    if reveal {
        reveal_pin(hwnd)
    }
}

pub(super) fn close(hwnd: HWND) {
    release(hwnd, true)
}

pub(super) fn detach(hwnd: HWND) {
    release(hwnd, false)
}

fn release(hwnd: HWND, restore: bool) {
    let mut child = None;
    update(hwnd, |c| {
        let view = &mut c.editor.recognition;
        child = view.review.take();
        if view.mode == DisplayMode::Compare {
            view.mode = DisplayMode::Overlay
        }
    });
    let reveal = restore && child.as_ref().is_some_and(|s| s.presented.is_some());
    drop(child);
    if reveal {
        reveal_pin(hwnd);
    }
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn refresh(hwnd: HWND, error: Option<&str>) {
    let disconnected = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let v = &c.editor.recognition;
        let s = v.review.as_ref()?;
        let items = v
            .translated
            .as_ref()?
            .paragraphs
            .iter()
            .map(|p| row(c, p))
            .collect();
        Some(
            s.send
                .try_send(Update::Rows {
                    items,
                    error: error.map(str::to_owned),
                })
                .is_err(),
        )
    });
    if disconnected == Some(true) {
        close(hwnd);
        notice(hwnd, "双语对照窗口连接已断开");
    }
}

pub(super) fn notify(hwnd: HWND, index: Option<usize>, error: Option<&str>, saved: bool) {
    let Some(index) = index else { return };
    let disconnected = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let view = &c.editor.recognition;
        let editor = view.review.as_ref()?;
        let item = row(c, view.translated.as_ref()?.paragraphs.get(index)?);
        Some(
            editor
                .send
                .try_send(Update::Changed {
                    index: item.id,
                    item,
                    error: error.map(str::to_owned),
                    saved,
                })
                .is_err(),
        )
    });
    if disconnected == Some(true) {
        close(hwnd);
        notice(hwnd, "双语对照窗口连接已断开");
    }
}

fn revise(hwnd: HWND, index: usize, text: Option<String>) {
    let mut saved = false;
    update(hwnd, |c| {
        let Some(t) = &mut c.editor.recognition.translated else {
            return;
        };
        if !t
            .paragraphs
            .get(index)
            .is_some_and(|p| !p.busy && !p.skipped)
        {
            return;
        }
        saved = match text {
            Some(value) if value.encode_utf16().count() <= 24_000 => {
                t.revise(index, value.trim(), true)
            }
            Some(_) => false,
            None => t.restore_edit(index),
        };
        if saved {
            c.editor.recognition.translation_issue = None;
        }
    });
    if saved {
        refresh_text(hwnd);
    }
    notify(
        hwnd,
        Some(index),
        (!saved).then_some("无法保存，请检查译文长度或稍后重试"),
        saved,
    );
}

// Resolve every stable OCR id before changing anything. A supplementary
// scan can reorder the list between checking a row and submitting the set.
fn set_skipped(
    t: &mut paragraphs::Translation,
    ids: &[usize],
    skipped: bool,
) -> Result<(), &'static str> {
    const STALE: &str = "段落已变化，请重新选择";
    if ids.is_empty() || ids.len() > t.paragraphs.len() {
        return Err(STALE);
    }
    if t.paragraphs.iter().any(|p| p.busy) {
        return Err("正在翻译，请稍后再试");
    }
    let mut keys: std::collections::HashSet<_> = ids.iter().copied().collect();
    let indices: Vec<_> = t
        .paragraphs
        .iter()
        .enumerate()
        .filter_map(|(i, p)| keys.remove(&p.lines[0]).then_some(i))
        .collect();
    if !keys.is_empty() || indices.len() != ids.len() {
        return Err(STALE);
    }
    if !skipped && indices.iter().any(|&i| !t.can_display(i)) {
        return Err(platform_win::locale::pick(
            "该段不在已确认的选段中，未发送",
            "This passage was outside the approved selection. Nothing was sent.",
            "此段不在已確認的選段中，未傳送",
        ));
    }
    t.set_skipped(&indices, skipped);
    Ok(())
}

pub(super) fn poll() {
    // Pipe close and a final command can arrive together. Drain in order
    // so closing immediately after saving cannot discard the last edit.
    while let Some((hwnd, id, request)) = CANVASES.with_borrow(|all| {
        all.iter().find_map(|(&hwnd, c)| {
            let session = c.editor.recognition.review.as_ref()?;
            let action = match session.inbox.try_recv() {
                Ok(action) => Some(action),
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            Some((hwnd, c.editor.pin.id, action))
        })
    }) {
        let Some(request) = request else {
            close(hwnd);
            continue;
        };
        if pin::interactive_id(hwnd) != Some(id) && !matches!(request, Request::Hidden(_)) {
            // A click-through pin cannot accept new commands. Its parked
            // reader still owns the draft until the pin is interactive.
            hide(hwnd);
            continue;
        }
        let key = match &request {
            Request::Ready(window) => {
                ready(hwnd, *window as HWND);
                continue;
            }
            Request::Return {
                original,
                position,
                rect,
                draft,
            } => {
                return_to_pin(hwnd, *original, *position, *rect, *draft);
                continue;
            }
            Request::Hidden(position) => {
                let mut hidden = false;
                update(hwnd, |c| {
                    let v = &mut c.editor.recognition;
                    hidden = v.mode != DisplayMode::Compare;
                    if hidden {
                        v.position = Some(*position);
                    }
                });
                if hidden {
                    close(hwnd)
                }
                continue;
            }
            Request::RetryMissing => {
                if let Err(reason) = translate::retry_missing(hwnd, id) {
                    refresh(hwnd, Some(reason));
                }
                continue;
            }
            Request::SetSkipped { ids, skipped } => {
                let mut outcome = Err("段落已变化，请重新选择");
                update(hwnd, |c| {
                    let view = &mut c.editor.recognition;
                    if !view.translating
                        && let Some(t) = &mut view.translated
                    {
                        outcome = set_skipped(t, ids, *skipped);
                        if outcome.is_ok() {
                            view.translation_issue = None;
                        }
                    }
                });
                if outcome.is_ok() {
                    refresh_text(hwnd);
                }
                refresh(hwnd, outcome.err());
                continue;
            }
            Request::Restore(i) | Request::Edit(i, _) | Request::Retry(i) => *i,
        };
        // Requests may be queued across a supplemental scan. Resolve by the
        // immutable first OCR line, never by a stale visual row number.
        let Some(index) = CANVASES.with_borrow(|all| {
            all.get(&hwnd)?
                .editor
                .recognition
                .translated
                .as_ref()?
                .paragraphs
                .iter()
                .position(|p| p.lines.first() == Some(&key))
        }) else {
            refresh(hwnd, Some("段落已变化，请重新选择"));
            continue;
        };
        match request {
            Request::Hidden(_)
            | Request::Ready(_)
            | Request::Return { .. }
            | Request::SetSkipped { .. }
            | Request::RetryMissing => unreachable!(),
            Request::Edit(_, value) => revise(hwnd, index, Some(value)),
            Request::Restore(_) => revise(hwnd, index, None),
            Request::Retry(_) => {
                let error = translate::retry(hwnd, id, index).err();
                notify(hwnd, Some(index), error, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip_by_line_id_is_atomic_and_survives_visual_reordering() {
        let source = (0..5)
            .map(|i| {
                (
                    Area {
                        x: 5,
                        y: i * 70,
                        w: 100,
                        h: 18,
                    },
                    format!("Label {i}").encode_utf16().collect(),
                )
            })
            .collect();
        let (_, mut t) = paragraphs::Plan::new(source, 0);
        t.paragraphs.swap(1, 4);
        assert!(set_skipped(&mut t, &[1, 1], true).is_err());
        assert!(set_skipped(&mut t, &[1, 99], true).is_err());
        assert!(set_skipped(&mut t, &[], true).is_err());
        t.paragraphs[3].busy = true;
        assert!(set_skipped(&mut t, &[1, 3], true).is_err());
        assert!(t.paragraphs.iter().all(|p| !p.skipped));
        t.paragraphs[3].busy = false;
        set_skipped(&mut t, &[1, 3], true).unwrap();
        assert!(t.paragraphs[4].skipped && t.paragraphs[3].skipped);
        assert!(!t.paragraphs[1].skipped);
        assert_eq!(t.failed, 3);
        set_skipped(&mut t, &[1], false).unwrap();
        assert!(t.paragraphs[4].missing());
        assert_eq!(t.failed, 4);
    }
}
